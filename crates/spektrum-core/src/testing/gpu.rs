//! 测试用的 GPU 设备、上传和读回。
//!
//! 适配器按 wgpu 的环境变量挑：`WGPU_BACKEND`（vulkan、dx12、metal……）限定后端，
//! `WGPU_ADAPTER_NAME` 按名字挑（例如 `llvmpipe` 就是 Linux 的 lavapipe），
//! 都不设时取默认适配器。CI 在 Linux 用 lavapipe、Windows 用 WARP、macOS 用 Metal。
//!
//! 找不到适配器时：设了 `SPEKTRUM_REQUIRE_GPU=1`（CI 里都设）就让测试失败；
//! 否则 GPU 测试打印一行提示后跳过，CPU 测试照常跑。

use std::sync::{OnceLock, mpsc};

pub struct TestGpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
}

static GPU: OnceLock<Result<TestGpu, String>> = OnceLock::new();

/// 取全体测试共用的 GPU；没有时返回 `None`（或者在要求有 GPU 时 panic）。
pub fn gpu() -> Option<&'static TestGpu> {
    match GPU.get_or_init(init) {
        Ok(gpu) => Some(gpu),
        Err(error) if gpu_required() => {
            panic!("SPEKTRUM_REQUIRE_GPU=1，但拿不到 GPU：{error}")
        }
        Err(error) => {
            eprintln!("跳过 GPU 测试：{error}（设 SPEKTRUM_REQUIRE_GPU=1 可改为失败）");
            None
        }
    }
}

fn gpu_required() -> bool {
    std::env::var_os("SPEKTRUM_REQUIRE_GPU").is_some_and(|value| value == "1")
}

fn init() -> Result<TestGpu, String> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(wgpu::util::initialize_adapter_from_env_or_default(
        &instance, None,
    ))
    .map_err(|error| format!("没有可用的 GPU 适配器：{error}"))?;
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("spektrum-test"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::default(),
        ..Default::default()
    }))
    .map_err(|error| format!("在 {} 上创建设备失败：{error}", info.name))?;
    eprintln!(
        "测试 GPU：{}（{:?}，{:?}，驱动 {} {}）",
        info.name, info.backend, info.device_type, info.driver, info.driver_info
    );
    Ok(TestGpu {
        device,
        queue,
        info,
    })
}

impl TestGpu {
    /// 新建一张可采样的 2D 纹理并写入 `bytes`（紧凑排列，每行 `width × 每像素字节数`）。
    pub fn upload_texture(
        &self,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        bytes: &[u8],
    ) -> wgpu::Texture {
        let bytes_per_pixel = format
            .block_copy_size(None)
            .expect("只支持非压缩的颜色格式");
        assert_eq!(
            bytes.len(),
            (width * height * bytes_per_pixel) as usize,
            "上传的字节数和尺寸不符"
        );
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-input"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * bytes_per_pixel),
                rows_per_image: Some(height),
            },
            size,
        );
        texture
    }

    /// 提交命令并等 GPU 做完。
    pub fn submit_and_wait(&self, encoder: wgpu::CommandEncoder) {
        let index = self.queue.submit([encoder.finish()]);
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(index),
                timeout: None,
            })
            .expect("等待 GPU 完成失败");
    }

    /// 读回一张 rgba8unorm 纹理，每像素 4 字节，按行优先。
    pub fn read_rgba8(&self, texture: &wgpu::Texture) -> Vec<[u8; 4]> {
        assert_eq!(texture.format(), wgpu::TextureFormat::Rgba8Unorm);
        self.read_texture_bytes(texture, 4)
            .as_chunks::<4>()
            .0
            .to_vec()
    }

    /// 读回一张 rgba16uint 纹理，每像素 4 个 u16，按行优先。
    pub fn read_rgba16u(&self, texture: &wgpu::Texture) -> Vec<[u16; 4]> {
        assert_eq!(texture.format(), wgpu::TextureFormat::Rgba16Uint);
        self.read_texture_bytes(texture, 8)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&word| u16::from_le_bytes(word))
            .collect::<Vec<_>>()
            .as_chunks::<4>()
            .0
            .to_vec()
    }

    /// 读回一张 rgba32float 纹理，每像素 4 个 f32，按行优先。
    pub fn read_rgba32f(&self, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
        assert_eq!(texture.format(), wgpu::TextureFormat::Rgba32Float);
        self.read_texture_bytes(texture, 16)
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&word| f32::from_le_bytes(word))
            .collect::<Vec<_>>()
            .as_chunks::<4>()
            .0
            .to_vec()
    }

    /// 读回一张 rgba16float 纹理，每像素 4 个 f64（精确解码 IEEE 754 半精度），按行优先。
    #[allow(dead_code)]
    pub fn read_rgba16f(&self, texture: &wgpu::Texture) -> Vec<[f64; 4]> {
        assert_eq!(texture.format(), wgpu::TextureFormat::Rgba16Float);
        self.read_texture_bytes(texture, 8)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&word| f16_to_f64(u16::from_le_bytes(word)))
            .collect::<Vec<_>>()
            .as_chunks::<4>()
            .0
            .to_vec()
    }

    /// 读回一张纹理的原始字节，去掉每行的对齐填充，按行优先紧凑排列。
    fn read_texture_bytes(&self, texture: &wgpu::Texture, bytes_per_pixel: u32) -> Vec<u8> {
        let (width, height) = (texture.width(), texture.height());
        let tight_row = (width * bytes_per_pixel) as usize;
        let padded_row =
            (width * bytes_per_pixel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test-readback"),
            size: u64::from(padded_row) * u64::from(height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(height),
                },
            },
            texture.size(),
        );
        self.submit_and_wait(encoder);
        let bytes = self.map_and_copy(&buffer);
        bytes
            .chunks_exact(padded_row as usize)
            .flat_map(|row| row[..tight_row].iter().copied())
            .collect()
    }

    /// 读回一块存 `array<vec4<f32>>` 的存储缓冲（要有 COPY_SRC 用途）。
    pub fn read_vec4_f32(&self, source: &wgpu::Buffer) -> Vec<[f32; 4]> {
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test-readback"),
            size: source.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(source, 0, &staging, 0, source.size());
        self.submit_and_wait(encoder);
        let bytes = self.map_and_copy(&staging);
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&word| f32::from_le_bytes(word))
            .collect::<Vec<_>>()
            .as_chunks::<4>()
            .0
            .to_vec()
    }

    /// 读回一块存 `array<i32>` 的存储缓冲（要有 COPY_SRC 用途）。
    pub fn read_i32(&self, source: &wgpu::Buffer) -> Vec<i32> {
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test-readback"),
            size: source.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(source, 0, &staging, 0, source.size());
        self.submit_and_wait(encoder);
        let bytes = self.map_and_copy(&staging);
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&word| i32::from_le_bytes(word))
            .collect()
    }

    /// 读回一块存 `array<vec4<u32>>` 的存储缓冲（要有 COPY_SRC 用途）。
    pub fn read_vec4_u32(&self, source: &wgpu::Buffer) -> Vec<[u32; 4]> {
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test-readback"),
            size: source.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(source, 0, &staging, 0, source.size());
        self.submit_and_wait(encoder);
        let bytes = self.map_and_copy(&staging);
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&word| u32::from_le_bytes(word))
            .collect::<Vec<_>>()
            .as_chunks::<4>()
            .0
            .to_vec()
    }

    fn map_and_copy(&self, buffer: &wgpu::Buffer) -> Vec<u8> {
        let (sender, receiver) = mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("等待映射失败");
        receiver
            .recv()
            .expect("映射回调没有触发")
            .expect("读回缓冲映射失败");
        let bytes = buffer
            .slice(..)
            .get_mapped_range()
            .expect("读取映射内存失败")
            .to_vec();
        buffer.unmap();
        bytes
    }
}

/// 把 f32 像素数组转成上传用的小端字节。
pub fn f32_bytes(pixels: &[[f32; 4]]) -> Vec<u8> {
    pixels
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// 把 f16 位模式的像素数组转成上传用的小端字节。
pub fn f16_bytes(pixels: &[[u16; 4]]) -> Vec<u8> {
    pixels
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// IEEE 754 半精度位模式 → f64（精确）。只处理有限值。
pub fn f16_to_f64(bits: u16) -> f64 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f64::from(bits & 0x3ff);
    assert!(exponent != 0x1f, "不是有限值：{bits:#06x}");
    let magnitude = if exponent == 0 {
        fraction * 2f64.powi(-24)
    } else {
        (1.0 + fraction / 1024.0) * 2f64.powi(exponent - 15)
    };
    sign * magnitude
}

#[cfg(test)]
mod tests {
    use super::f16_to_f64;

    #[test]
    fn f16_decoding() {
        assert_eq!(f16_to_f64(0x0000), 0.0);
        assert_eq!(f16_to_f64(0x3c00), 1.0);
        assert_eq!(f16_to_f64(0x3800), 0.5);
        assert_eq!(f16_to_f64(0xc000), -2.0);
        assert_eq!(f16_to_f64(0x7bff), 65504.0);
        assert_eq!(f16_to_f64(0x0001), 2f64.powi(-24));
        assert_eq!(f16_to_f64(0x03ff), 1023.0 * 2f64.powi(-24));
        assert_eq!(f16_to_f64(0x0400), 2f64.powi(-14));
    }
}
