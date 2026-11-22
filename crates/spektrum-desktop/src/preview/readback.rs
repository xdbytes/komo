//! 读回：`copy_texture_to_buffer` 把 8 位 BGRA 纹理拷进可映射的缓冲，`map_async` 等完成后
//! 再拷进 RenderImage 自己持有的内存。
//!
//! 两块缓冲轮换：GPU 往一块里写下一帧时，CPU 从另一块里读上一帧。

use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result, bail};

/// 每块缓冲的状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Free,
    /// 拷贝已提交、映射已请求，等渲染线程来读。
    InFlight,
}

struct Slot {
    buffer: Option<wgpu::Buffer>,
    size: (u32, u32),
    bytes_per_row: u32,
    state: SlotState,
}

/// `map_async` 的结果，由 wgpu 在 `Device::poll` 里回调写入。
pub type MapResult = Arc<Mutex<Option<Result<(), wgpu::BufferAsyncError>>>>;

pub struct StagingRing {
    slots: [Slot; 2],
    next: usize,
}

impl StagingRing {
    pub fn new() -> Self {
        let empty = || Slot {
            buffer: None,
            size: (0, 0),
            bytes_per_row: 0,
            state: SlotState::Free,
        };
        Self {
            slots: [empty(), empty()],
            next: 0,
        }
    }

    /// 取一块空闲缓冲，尺寸不对就重建。两块都在用时说明调用方的流水线超过了两帧，属于逻辑错误。
    pub fn acquire(&mut self, device: &wgpu::Device, size: (u32, u32)) -> usize {
        let index = if self.slots[self.next].state == SlotState::Free {
            self.next
        } else {
            1 - self.next
        };
        assert_eq!(
            self.slots[index].state,
            SlotState::Free,
            "读回流水线最多两帧在途"
        );
        self.next = 1 - index;

        let slot = &mut self.slots[index];
        if slot.buffer.is_none() || slot.size != size {
            let bytes_per_row = padded_bytes_per_row(size.0);
            slot.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("preview-readback"),
                size: u64::from(bytes_per_row) * u64::from(size.1),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            slot.size = size;
            slot.bytes_per_row = bytes_per_row;
        }
        slot.state = SlotState::InFlight;
        index
    }

    /// 录制把 `texture`（8 位、4 字节一像素）整张拷进第 `index` 块缓冲的命令。
    pub fn encode_copy(
        &self,
        index: usize,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) {
        let slot = &self.slots[index];
        let buffer = slot.buffer.as_ref().expect("acquire 已创建缓冲");
        debug_assert_eq!((texture.width(), texture.height()), slot.size);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(slot.bytes_per_row),
                    rows_per_image: Some(slot.size.1),
                },
            },
            wgpu::Extent3d {
                width: slot.size.0,
                height: slot.size.1,
                depth_or_array_layers: 1,
            },
        );
    }

    /// 在拷贝提交之后调用：请求映射，结果在下一次 `Device::poll` 时写进返回值。
    pub fn map(&self, index: usize) -> MapResult {
        let result: MapResult = Arc::new(Mutex::new(None));
        let sink = result.clone();
        let buffer = self.slots[index]
            .buffer
            .as_ref()
            .expect("acquire 已创建缓冲");
        buffer.map_async(wgpu::MapMode::Read, .., move |status| {
            *sink.lock().expect("map 结果锁中毒") = Some(status);
        });
        result
    }

    /// 映射完成、但这一帧不要了（过时）时调用：解除映射、归还缓冲，不拷像素。
    pub fn release(&mut self, index: usize, map_result: &MapResult) {
        let slot = &mut self.slots[index];
        slot.state = SlotState::Free;
        let mapped = matches!(
            map_result.lock().expect("map 结果锁中毒").take(),
            Some(Ok(()))
        );
        if mapped {
            slot.buffer.as_ref().expect("acquire 已创建缓冲").unmap();
        }
    }

    /// 映射完成后调用：去掉每行的对齐填充，拷成紧凑的 BGRA 字节，然后解除映射、归还缓冲。
    /// 无论成功与否，这块缓冲都会回到空闲状态。
    pub fn take_pixels(&mut self, index: usize, map_result: &MapResult) -> Result<Vec<u8>> {
        let slot = &mut self.slots[index];
        slot.state = SlotState::Free;
        let buffer = slot.buffer.as_ref().expect("acquire 已创建缓冲");

        match map_result.lock().expect("map 结果锁中毒").take() {
            Some(Ok(())) => {}
            Some(Err(error)) => bail!("读回缓冲映射失败: {error}"),
            None => bail!("等到了提交完成，但映射回调没有触发"),
        }

        let (width, height) = slot.size;
        let tight_row = width as usize * 4;
        let padded_row = slot.bytes_per_row as usize;
        let mut pixels = Vec::with_capacity(tight_row * height as usize);
        {
            let mapped = buffer
                .slice(..)
                .get_mapped_range()
                .context("读取映射内存失败")?;
            if padded_row == tight_row {
                pixels.extend_from_slice(&mapped[..tight_row * height as usize]);
            } else {
                for row in mapped.chunks_exact(padded_row).take(height as usize) {
                    pixels.extend_from_slice(&row[..tight_row]);
                }
            }
        }
        buffer.unmap();
        Ok(pixels)
    }
}

/// wgpu 要求缓冲里每行字节数是 256 的倍数。
fn padded_bytes_per_row(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

#[cfg(test)]
mod tests {
    use super::padded_bytes_per_row;

    #[test]
    fn rows_are_padded_to_256_bytes() {
        assert_eq!(padded_bytes_per_row(2560), 10240);
        assert_eq!(padded_bytes_per_row(1), 256);
        assert_eq!(padded_bytes_per_row(65), 512);
        assert_eq!(padded_bytes_per_row(1728), 6912);
    }
}
