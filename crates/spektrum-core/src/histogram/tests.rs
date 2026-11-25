//! 实时直方图验证：CPU 参考属性测试 + GPU 与 CPU 参考逐位一致对比。

use super::GpuHistogram;
use super::reference::{self, HISTOGRAM_BINS, HistogramRaw};
use crate::display_encode::ChannelOrder;
use crate::display_encode::reference::lowbias32;
use crate::pipeline::Gpu;
use crate::testing::gpu as test_gpu;

fn pseudo_random_rgba8(width: u32, height: u32, salt: u32) -> Vec<[u8; 4]> {
    (0..(width as usize * height as usize))
        .map(|i| {
            let h = lowbias32((i as u32) ^ salt);
            [h as u8, (h >> 8) as u8, (h >> 16) as u8, 255]
        })
        .collect()
}

#[test]
fn cpu_normalization_and_clip_thresholds() {
    // 1000 个采样中仅 1 个纯黑像素（0.1%）即触发暗部溢出，无高光溢出。
    let mut pixels = vec![[128u8, 128, 128, 255]; 1000];
    pixels[0] = [0, 128, 128, 255];
    let raw = reference::compute_raw(&pixels, 100, 10, ChannelOrder::Rgba);
    assert_eq!(raw.samples, 1000);
    assert_eq!(raw.shadow_hits, 1);
    assert_eq!(raw.highlight_hits, 0);
    let data = raw.normalize();
    assert!(data.shadow_clip);
    assert!(!data.highlight_clip);
    assert!((data.r[32] - 0.999).abs() < 1e-6);
    assert!((data.g[32] - 1.0).abs() < 1e-6);

    // 全黑图像：中间箱全 0 时退回全箱峰值归一化，不产生 NaN。
    let black = vec![[0u8, 0, 0, 255]; 64];
    let black_data = reference::compute_raw(&black, 8, 8, ChannelOrder::Rgba).normalize();
    assert!(black_data.shadow_clip);
    assert!(!black_data.highlight_clip);
    assert_eq!(black_data.r[0], 1.0);
    assert!(black_data.r[1..HISTOGRAM_BINS].iter().all(|&v| v == 0.0));
}

#[test]
fn gpu_matches_cpu_reference_bit_exact() {
    let Some(gpu) = test_gpu::gpu() else {
        return;
    };
    let histogram = GpuHistogram::new(&gpu.device);

    struct HistogramCase {
        label: &'static str,
        width: u32,
        height: u32,
        pixels: Vec<[u8; 4]>,
        order: ChannelOrder,
    }

    // 覆盖：全部 256 码值精确往返（16×16）、小于 128 尺寸、非 16 倍数大图、RGBA 与 BGRA。
    let all_256: Vec<[u8; 4]> = (0..=u8::MAX)
        .map(|v| [v, v.wrapping_mul(37), v.wrapping_mul(113), 255])
        .collect();
    let cases = vec![
        HistogramCase {
            label: "全部 256 码值 RGBA",
            width: 16,
            height: 16,
            pixels: all_256.clone(),
            order: ChannelOrder::Rgba,
        },
        HistogramCase {
            label: "全部 256 码值 BGRA",
            width: 16,
            height: 16,
            pixels: all_256,
            order: ChannelOrder::Bgra,
        },
        HistogramCase {
            label: "小图 73×59 RGBA",
            width: 73,
            height: 59,
            pixels: pseudo_random_rgba8(73, 59, 0x1122_3344),
            order: ChannelOrder::Rgba,
        },
        HistogramCase {
            label: "大图 1027×731 RGBA",
            width: 1027,
            height: 731,
            pixels: pseudo_random_rgba8(1027, 731, 0x5566_7788),
            order: ChannelOrder::Rgba,
        },
        HistogramCase {
            label: "大图 1027×731 BGRA",
            width: 1027,
            height: 731,
            pixels: pseudo_random_rgba8(1027, 731, 0x99aa_bbcc),
            order: ChannelOrder::Bgra,
        },
    ];

    for HistogramCase {
        label,
        width,
        height,
        pixels,
        order,
    } in cases
    {
        let bytes: Vec<u8> = pixels.iter().flatten().copied().collect();
        let texture = gpu.upload_texture(wgpu::TextureFormat::Rgba8Unorm, width, height, &bytes);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        histogram.record(
            Gpu {
                device: &gpu.device,
                queue: &gpu.queue,
            },
            &mut encoder,
            &texture,
            order,
        );
        gpu.submit_and_wait(encoder);

        let words = gpu.read_vec4_u32(histogram.output_buffer());
        let raw_bytes: Vec<u8> = words
            .iter()
            .flatten()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let actual = HistogramRaw::from_bytes(&raw_bytes);
        let expected = reference::compute_raw(&pixels, width, height, order);
        eprintln!(
            "直方图（{label}，{}）：采样 {}，暗部溢出 {}，高光溢出 {}，要求逐位相同",
            gpu.info.name, actual.samples, actual.shadow_hits, actual.highlight_hits
        );
        assert_eq!(actual, expected, "{label}：GPU 与 CPU 直方图计数不一致");
        assert_eq!(actual.normalize(), expected.normalize());
    }
}
