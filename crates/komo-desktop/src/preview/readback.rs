//! 读回：`copy_texture_to_buffer` 把 8 位 BGRA 纹理拷进可映射的缓冲，`map_async` 等完成后
//! 再拷进 RenderImage 自己持有的内存。
//!
//! 两块缓冲轮换：GPU 往一块里写下一帧时，CPU 从另一块里读上一帧。
//!
//! 并发注意：`PreviewRenderer`、`ThumbnailRenderer`、`compute_auto_exposure` 与分块导出共享
//! 同一个 `wgpu::Device`。在 `wgpu-core` 下，任一线程调用 `queue.submit()` 或 `device.poll()`
//! 都可能把其他线程已完成的 `map_async` 回调统一抽走并在释放内部锁后执行，因此必须用阻塞通道
//! 等回调落地并保证成对 `unmap()`，绝不能在 `device.poll()` 返回后非阻塞窥视结果。

use std::sync::mpsc;
use std::time::Duration;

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

/// `map_async` 的结果接收端，由 wgpu 在 `Device::poll` / `Queue::submit` 回调里送达。
pub type MapResult = mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>;

/// 等待 `map_async` 回调完成。
///
/// 无竞争时前面的定向 `device.poll(Wait)` 已经触发回调，`try_recv()` 零开销命中；
/// 若其他共享同一 `Device` 的线程刚把回调从内部队列抽走尚未执行，或 `map_async` 注册晚于
/// 提交完成，则补轮询并等待通道送达，避免漏掉 `unmap()` 把槽位永久卡在 Mapped 状态。
pub(crate) fn wait_map_result(device: &wgpu::Device, rx: MapResult) -> Result<()> {
    match rx.try_recv() {
        Ok(status) => return status.context("读回缓冲映射失败"),
        Err(mpsc::TryRecvError::Disconnected) => bail!("读回缓冲映射通道意外关闭"),
        Err(mpsc::TryRecvError::Empty) => {}
    }

    // 情况 1：map_async 注册时提交已在 GPU 完成，需要一次非阻塞 poll 刷出就绪回调。
    let _ = device.poll(wgpu::PollType::Poll);
    match rx.try_recv() {
        Ok(status) => return status.context("读回缓冲映射失败"),
        Err(mpsc::TryRecvError::Disconnected) => bail!("读回缓冲映射通道意外关闭"),
        Err(mpsc::TryRecvError::Empty) => {}
    }

    // 情况 2：并发线程（如缩略图线程）刚把回调抽到局部列表准备执行，微秒级即可送达。
    match rx.recv_timeout(Duration::from_millis(20)) {
        Ok(status) => return status.context("读回缓冲映射失败"),
        Err(mpsc::RecvTimeoutError::Disconnected) => bail!("读回缓冲映射通道意外关闭"),
        Err(mpsc::RecvTimeoutError::Timeout) => {}
    }

    // 情况 3：兜底——前置定向 Wait 异常或 GPU 仍在执行时，等设备完成并收回调。
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(status) => status.context("读回缓冲映射失败"),
        Err(mpsc::RecvTimeoutError::Disconnected) => bail!("读回缓冲映射通道意外关闭"),
        Err(mpsc::RecvTimeoutError::Timeout) => bail!("等待读回缓冲映射回调超时"),
    }
}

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
            if let Some(old) = slot.buffer.take() {
                old.destroy();
            }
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

    /// 在拷贝提交之后调用：请求映射，结果通过返回的通道送达。
    pub fn map(&self, index: usize) -> MapResult {
        let (tx, rx) = mpsc::channel();
        let buffer = self.slots[index]
            .buffer
            .as_ref()
            .expect("acquire 已创建缓冲");
        buffer.map_async(wgpu::MapMode::Read, .., move |status| {
            let _ = tx.send(status);
        });
        rx
    }

    /// 这一帧不要了（过时或取消）时调用：等映射回调落地并解除映射、归还缓冲，不拷像素。
    /// 若映射异常则直接销毁该槽位缓冲，下次 `acquire` 自动重建，杜绝槽位永久卡死。
    pub fn release(&mut self, device: &wgpu::Device, index: usize, map_result: MapResult) {
        let slot = &mut self.slots[index];
        slot.state = SlotState::Free;
        if wait_map_result(device, map_result).is_ok() {
            if let Some(buffer) = slot.buffer.as_ref() {
                buffer.unmap();
            }
        } else if let Some(buffer) = slot.buffer.take() {
            buffer.destroy();
        }
    }

    /// 映射完成后调用：去掉每行的对齐填充，拷成紧凑的 BGRA 字节，然后解除映射、归还缓冲。
    /// 无论成功与否，这块缓冲都会回到可用的空闲状态（异常时销毁槽位缓冲以便下次重建）。
    pub fn take_pixels(
        &mut self,
        device: &wgpu::Device,
        index: usize,
        map_result: MapResult,
    ) -> Result<Vec<u8>> {
        let slot = &mut self.slots[index];
        slot.state = SlotState::Free;

        if let Err(error) = wait_map_result(device, map_result) {
            if let Some(buffer) = slot.buffer.take() {
                buffer.destroy();
            }
            return Err(error);
        }

        let (width, height) = slot.size;
        let tight_row = width as usize * 4;
        let padded_row = slot.bytes_per_row as usize;
        let mut pixels = Vec::with_capacity(tight_row * height as usize);
        let read_result = {
            let buffer = slot.buffer.as_ref().expect("acquire 已创建缓冲");
            match buffer
                .slice(..)
                .get_mapped_range()
                .context("读取映射内存失败")
            {
                Ok(mapped) => {
                    if padded_row == tight_row {
                        pixels.extend_from_slice(&mapped[..tight_row * height as usize]);
                    } else {
                        for row in mapped.chunks_exact(padded_row).take(height as usize) {
                            pixels.extend_from_slice(&row[..tight_row]);
                        }
                    }
                    Ok(())
                }
                Err(error) => Err(error),
            }
        };

        match read_result {
            Ok(()) => {
                slot.buffer.as_ref().expect("acquire 已创建缓冲").unmap();
                Ok(pixels)
            }
            Err(error) => {
                if let Some(buffer) = slot.buffer.take() {
                    buffer.destroy();
                }
                Err(error)
            }
        }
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
