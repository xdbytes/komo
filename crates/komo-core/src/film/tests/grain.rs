//! 成片域双尺度结构颗粒（D-50，规格 `docs/specs/film-model.md` 第 19.4 节）验证。

use super::gpu::{LinearImage, library};
use crate::display_encode::reference::srgb_encode;
use crate::edit::{EditState, Grain, GrainRoughness, GrainSize};
use crate::film::gpu::GRAIN_SHADER_SOURCE;
use crate::film::grain::{
    self, GRAIN_PARAMS_SIZE, GrainConfig, GrainGpuKernels, apply_grain, coarse_bspline_field1,
    grain_params_bytes, hash_sum1, hash_sums4, hash_z4, luma_to_t, rec2020_luma,
};
use crate::film::{FilmParams, NEGATIVE_FORMAT, NegativeStage, PrintStage};
use crate::pipeline::{Gpu, RenderGeometry, RenderParams, Size};
use crate::testing::gpu::{self as test_gpu, TestGpu, f32_bytes};

macro_rules! gpu_or_skip {
    () => {
        match test_gpu::gpu() {
            Some(gpu) => gpu,
            None => return,
        }
    };
}

fn mean_std(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let var = values.iter().map(|&v| (v - mean) * (v - mean)).sum::<f64>() / n;
    (mean, var.sqrt())
}

fn corr(a: &[f64], b: &[f64]) -> f64 {
    let (ma, sa) = mean_std(a);
    let (mb, sb) = mean_std(b);
    let cov = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| (x - ma) * (y - mb))
        .sum::<f64>()
        / a.len() as f64;
    cov / (sa * sb)
}

fn grain_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("test-grain"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: NEGATIVE_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

fn probe_grain_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("test-grain-probe"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: NEGATIVE_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

#[allow(clippy::too_many_arguments)]
fn dispatch_grain_gpu(
    gpu: &TestGpu,
    full_size: Size,
    tile_origin: [u32; 2],
    size: Size,
    grain: Grain,
    mono: bool,
    frame_seed: u32,
    pixels: &[[f32; 3]],
) -> Vec<[f32; 4]> {
    let cfg = GrainConfig::default();
    let kernels = GrainGpuKernels::build(full_size, grain.size, &cfg);
    let entry = if kernels.is_bspline() {
        "grain_bspline"
    } else {
        "grain_direct"
    };
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test-grain-shader"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(GRAIN_SHADER_SOURCE)),
        });
    let layout = grain_bind_group_layout(&gpu.device);
    let pl = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pl),
            module: &module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
    let src_tex = LinearImage::from_f32(size, pixels.to_vec()).upload(gpu);
    let dst_tex = NegativeStage::create_output(&gpu.device, size);
    let params_bytes = grain_params_bytes(tile_origin, grain, mono, frame_seed, &cfg, &kernels);
    let params_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test-grain-params"),
        size: GRAIN_PARAMS_SIZE,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&params_buf, 0, &params_bytes);
    let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("test-grain-bg"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &src_tex.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(
                    &dst_tex.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: params_buf.as_entire_binding(),
            },
        ],
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(size.width.div_ceil(16), size.height.div_ceil(16), 1);
    }
    gpu.submit_and_wait(encoder);
    gpu.read_rgba32f(&dst_tex)
}

fn read_storage_bytes(gpu: &TestGpu, buffer: &wgpu::Buffer, size: u64) -> Vec<u8> {
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test-grain-readback"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, size);
    gpu.submit_and_wait(encoder);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let data = slice.get_mapped_range().unwrap().to_vec();
    readback.unmap();
    data
}

fn code10_diff(a: f64, b: f64) -> f64 {
    (srgb_encode(a.clamp(0.0, 1.0)) - srgb_encode(b.clamp(0.0, 1.0))).abs() * 1023.0
}

fn sample_test_pixels(size: Size) -> Vec<[f32; 3]> {
    let palette: [[f32; 3]; 10] = [
        [0.0, 0.0, 0.0],
        [-0.05, 0.0, 0.0],
        [0.008, 0.008, 0.008],
        [0.03, 0.03, 0.03],
        [0.18, 0.18, 0.18],
        [0.52, 0.44, 0.36],
        [0.75, 0.75, 0.75],
        [0.98, 0.98, 0.98],
        [1.4, 1.2, 1.1],
        [0.35, 0.002, 0.001],
    ];
    (0..size.pixels() as usize)
        .map(|i| palette[(i * 7 + i / size.width as usize * 3) % palette.len()])
        .collect()
}

fn box_downsample_2d(src: &[f64], w: usize, h: usize, factor: usize) -> (Vec<f64>, usize, usize) {
    let ow = w / factor;
    let oh = h / factor;
    let mut out = vec![0.0; ow * oh];
    let inv = 1.0 / (factor * factor) as f64;
    for oy in 0..oh {
        for ox in 0..ow {
            let mut sum = 0.0;
            for dy in 0..factor {
                for dx in 0..factor {
                    sum += src[(oy * factor + dy) * w + (ox * factor + dx)];
                }
            }
            out[oy * ow + ox] = sum * inv;
        }
    }
    (out, ow, oh)
}

#[test]
fn grain_hash_statistics() {
    let side = 512u32;
    let n = (side * side) as usize;
    let mut fine = vec![[0.0f64; 4]; n];
    let mut coarse0 = vec![0.0f64; n];
    for y in 0..side {
        for x in 0..side {
            let i = (y * side + x) as usize;
            fine[i] = hash_z4(x, y, 0, 0);
            coarse0[i] = grain::hash_z1(x, y, 1, 0);
            assert_eq!(grain::hash_sum1(x, y, 0, 0), hash_sums4(x, y, 0, 0)[0]);
        }
    }
    for k in 0..4 {
        let col: Vec<f64> = fine.iter().map(|v| v[k]).collect();
        let (m, s) = mean_std(&col);
        let kurt = col.iter().map(|&v| ((v - m) / s).powi(4)).sum::<f64>() / n as f64 - 3.0;
        assert!(m.abs() < 0.01, "通道 {k} 均值偏移：{m}");
        assert!((s - 1.0).abs() < 0.01, "通道 {k} 标准差偏移：{s}");
        assert!(kurt.abs() <= 0.35, "通道 {k} 超峰度超限：{kurt}");
    }
    let ch0: Vec<f64> = fine.iter().map(|v| v[0]).collect();
    let ch1: Vec<f64> = fine.iter().map(|v| v[1]).collect();
    let ch0_right: Vec<f64> = ch0[..n - 1].to_vec();
    let ch0_shift: Vec<f64> = ch0[1..].to_vec();
    assert!(corr(&ch0, &ch1).abs() <= 0.01, "通道相关性过高");
    assert!(corr(&ch0, &coarse0).abs() <= 0.01, "细粗层相关性过高");
    assert!(
        corr(&ch0_right, &ch0_shift).abs() <= 0.01,
        "邻像素相关性过高"
    );
}

#[test]
fn grain_hash_gpu_matches_cpu_bitwise() {
    let gpu = gpu_or_skip!();
    let size = Size::new(96, 64);
    let source = format!(
        "{GRAIN_SHADER_SOURCE}\n{}",
        include_str!("../probe_grain.wgsl")
    );
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test-grain-probe"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Owned(source)),
        });
    let layout = probe_grain_bind_group_layout(&gpu.device);
    let pl = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
    let make_pipe = |entry: &'static str| {
        gpu.device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
    };
    let pipe4 = make_pipe("probe_grain_sums4");
    let pipe1 = make_pipe("probe_grain_sum1");
    let dummy_src = gpu.upload_texture(
        NEGATIVE_FORMAT,
        size.width,
        size.height,
        &f32_bytes(&vec![[0.0f32; 4]; size.pixels() as usize]),
    );
    let dummy_dst = NegativeStage::create_output(&gpu.device, size);
    let buf_bytes = size.pixels() * 16;
    let u32_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe-u32"),
        size: buf_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let f32_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe-f32"),
        size: buf_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let cfg = GrainConfig::default();
    let kernels = GrainGpuKernels::build(Size::new(8256, 5504), GrainSize::Large, &cfg);
    let params_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe-params"),
        size: GRAIN_PARAMS_SIZE,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("probe-bg"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &dummy_src.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(
                    &dummy_dst.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: params_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: u32_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: f32_buf.as_entire_binding(),
            },
        ],
    });
    for (origin, seed) in [([0, 0], 0u32), ([17, 9], 0x1234_5678u32)] {
        let bytes = grain_params_bytes(origin, Grain::default(), false, seed, &cfg, &kernels);
        gpu.queue.write_buffer(&params_buf, 0, &bytes);
        for (pipe, is_four) in [(&pipe4, true), (&pipe1, false)] {
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, &bg, &[]);
                pass.dispatch_workgroups(size.width.div_ceil(8), size.height.div_ceil(8), 1);
            }
            gpu.submit_and_wait(encoder);
            let raw = read_storage_bytes(gpu, &u32_buf, buf_bytes);
            for y in 0..size.height {
                for x in 0..size.width {
                    let i = (y * size.width + x) as usize;
                    let off = i * 16;
                    let gpu_v = [
                        u32::from_le_bytes(raw[off..off + 4].try_into().unwrap()),
                        u32::from_le_bytes(raw[off + 4..off + 8].try_into().unwrap()),
                        u32::from_le_bytes(raw[off + 8..off + 12].try_into().unwrap()),
                        u32::from_le_bytes(raw[off + 12..off + 16].try_into().unwrap()),
                    ];
                    if is_four {
                        let cpu_v = hash_sums4(origin[0] + x, origin[1] + y, 0, seed);
                        assert_eq!(gpu_v, cpu_v, "sums4 不一致 @ ({x},{y}) seed={seed:#x}");
                    } else {
                        let cpu_v = hash_sum1(origin[0] + x, origin[1] + y, 1, seed);
                        assert_eq!(gpu_v[0], cpu_v, "sum1 不一致 @ ({x},{y}) seed={seed:#x}");
                    }
                }
            }
        }
    }
}

#[test]
fn grain_bspline_gpu_matches_cpu() {
    let gpu = gpu_or_skip!();
    let full_size = Size::new(8256, 5504);
    let size = Size::new(64, 48);
    let cfg = GrainConfig::default();
    let kernels = GrainGpuKernels::build(full_size, GrainSize::Large, &cfg);
    assert!(kernels.is_bspline());
    let p_eff = cfg.effective_pixel_um(full_size, GrainSize::Large);

    let source = format!(
        "{GRAIN_SHADER_SOURCE}\n{}",
        include_str!("../probe_grain.wgsl")
    );
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test-grain-bspline-probe"),
            source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Owned(source)),
        });
    let layout = probe_grain_bind_group_layout(&gpu.device);
    let pl = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
    let pipe = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("probe_grain_bspline_field"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("probe_grain_bspline_field"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
    let dummy_src = gpu.upload_texture(
        NEGATIVE_FORMAT,
        size.width,
        size.height,
        &f32_bytes(&vec![[0.0f32; 4]; size.pixels() as usize]),
    );
    let dummy_dst = NegativeStage::create_output(&gpu.device, size);
    let buf_bytes = size.pixels() * 16;
    let u32_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe-u32"),
        size: buf_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let f32_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe-f32"),
        size: buf_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let params_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("probe-params"),
        size: GRAIN_PARAMS_SIZE,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("probe-bg"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &dummy_src.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(
                    &dummy_dst.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: params_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: u32_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: f32_buf.as_entire_binding(),
            },
        ],
    });
    for origin in [[0, 0], [17, 9]] {
        let bytes = grain_params_bytes(
            origin,
            Grain {
                roughness: GrainRoughness::Medium,
                size: GrainSize::Large,
            },
            false,
            0,
            &cfg,
            &kernels,
        );
        gpu.queue.write_buffer(&params_buf, 0, &bytes);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(size.width.div_ceil(16), size.height.div_ceil(16), 1);
        }
        gpu.submit_and_wait(encoder);
        let raw = read_storage_bytes(gpu, &f32_buf, buf_bytes);
        let cpu = coarse_bspline_field1(origin, size, p_eff, &cfg, 1, 0);
        let mut max_err = 0.0f64;
        for (i, &cpu_v) in cpu.iter().enumerate() {
            let off = i * 16;
            let gpu_v = f64::from(f32::from_le_bytes(raw[off..off + 4].try_into().unwrap()));
            max_err = max_err.max((gpu_v - cpu_v).abs());
        }
        println!("B 样条粗场误差 (origin={origin:?}): {max_err:.3e}（阈值 2.0e-5）");
        assert!(max_err <= 2e-5, "B 样条粗场误差超限：{max_err}");
    }
}

#[test]
fn grain_calibration_and_direct_kernel_limits() {
    let cfg = GrainConfig::default();
    assert_eq!(cfg.roughness_scales, [0.0, 1.0, 1.20, 1.44]);
    assert_eq!(cfg.size_scales, [1.25, 2.20, 2.75]);
    assert_eq!((cfg.fine_diameter_um, cfg.coarse_diameter_um), (13.0, 19.5));

    // 细核越过半宽 2 和粗核切换 B 样条的两个边界，包含最后一档直接核。
    for (size, last_r2, last_direct) in [
        (GrainSize::Small, 7200, 9600),
        (GrainSize::Medium, 4090, 5454),
        (GrainSize::Large, 3272, 4363),
    ] {
        let build = |w| GrainGpuKernels::build(Size::new(w, 1024), size, &cfg);
        assert_eq!(build(last_r2).fine.radius, 2);
        assert_eq!(build(last_r2 + 1).fine.radius, 3);
        let k = build(last_direct);
        assert_eq!(k.fine.radius, grain::DIRECT_FINE_MAX_RADIUS);
        assert_eq!(
            k.coarse_direct.unwrap().radius,
            grain::DIRECT_COARSE_MAX_RADIUS
        );
        assert!(build(last_direct + 1).is_bspline());
    }
}

#[test]
fn grain_gpu_matches_f64_reference() {
    let gpu = gpu_or_skip!();
    let cfg = GrainConfig::default();
    let size = Size::new(96, 64);
    let src_f32 = sample_test_pixels(size);
    let src_f64: Vec<[f64; 3]> = src_f32.iter().map(|p| p.map(f64::from)).collect();

    let cases = [
        (
            "direct-color",
            Size::new(2560, 1707),
            [0, 0],
            Grain {
                roughness: GrainRoughness::Strong,
                size: GrainSize::Small,
            },
            false,
            0u32,
        ),
        (
            "direct-mono",
            Size::new(2560, 1707),
            [17, 9],
            Grain {
                roughness: GrainRoughness::Medium,
                size: GrainSize::Small,
            },
            true,
            7u32,
        ),
        (
            "direct-N",
            Size::new(4032, 3024),
            [23, 11],
            Grain {
                roughness: GrainRoughness::Medium,
                size: GrainSize::Medium,
            },
            false,
            3u32,
        ),
        (
            "direct-radius-3",
            Size::new(4096, 3072),
            [17, 9],
            Grain {
                roughness: GrainRoughness::Medium,
                size: GrainSize::Medium,
            },
            false,
            0u32,
        ),
        (
            "direct-radius-4",
            Size::new(4032, 3024),
            [17, 9],
            Grain {
                roughness: GrainRoughness::Strong,
                size: GrainSize::Large,
            },
            false,
            0u32,
        ),
        (
            "bspline-boundary",
            Size::new(4364, 3273),
            [31, 5],
            Grain {
                roughness: GrainRoughness::Strong,
                size: GrainSize::Large,
            },
            false,
            0u32,
        ),
        (
            "bspline-color",
            Size::new(8256, 5504),
            [17, 9],
            Grain {
                roughness: GrainRoughness::Strong,
                size: GrainSize::Large,
            },
            false,
            0u32,
        ),
        (
            "bspline-mono",
            Size::new(8256, 5504),
            [33, 5],
            Grain {
                roughness: GrainRoughness::Weak,
                size: GrainSize::Large,
            },
            true,
            42u32,
        ),
    ];

    for (name, full_size, origin, grain, mono, seed) in cases {
        let kernels = GrainGpuKernels::build(full_size, grain.size, &cfg);
        assert_eq!(kernels.is_bspline(), name.starts_with("bspline"));
        let cpu = apply_grain(&src_f64, full_size, origin, size, grain, mono, &cfg, seed);
        let gpu_out = dispatch_grain_gpu(gpu, full_size, origin, size, grain, mono, seed, &src_f32);
        let mut max_code = 0.0f64;
        let mut max_lin = 0.0f64;
        for (i, (c, g)) in cpu.iter().zip(&gpu_out).enumerate() {
            for k in 0..3 {
                let gv = f64::from(g[k]);
                max_lin = max_lin.max((gv - c[k]).abs());
                max_code = max_code.max(code10_diff(gv, c[k]));
            }
            if mono && src_f32[i][0] == src_f32[i][1] && src_f32[i][1] == src_f32[i][2] {
                assert_eq!(g[0], g[1], "{name} 黑白 R != G @ {i}");
                assert_eq!(g[1], g[2], "{name} 黑白 G != B @ {i}");
            }
        }
        println!("{name}: max_code10={max_code:.4} (阈值 0.1), max_lin={max_lin:.3e}");
        assert!(max_code <= 0.1, "{name} 10 位码值误差超限：{max_code}");
    }
}

#[test]
fn grain_tile_and_viewport_zero_seam() {
    let gpu = gpu_or_skip!();
    let full_size_cases = [
        (
            "direct",
            Size::new(4032, 3024),
            Grain {
                roughness: GrainRoughness::Strong,
                size: GrainSize::Large,
            },
        ),
        (
            "bspline",
            Size::new(8256, 5504),
            Grain {
                roughness: GrainRoughness::Strong,
                size: GrainSize::Large,
            },
        ),
    ];
    let region = Size::new(128, 96);
    let src = sample_test_pixels(region);
    for (name, full_size, grain) in full_size_cases {
        let full_out = dispatch_grain_gpu(gpu, full_size, [0, 0], region, grain, false, 0, &src);
        let origin = [17u32, 9u32];
        let tile_size = Size::new(73, 55);
        let src_ref = &src;
        let tile_src: Vec<[f32; 3]> = (0..tile_size.height)
            .flat_map(|y| {
                (0..tile_size.width).map(move |x| {
                    src_ref[((origin[1] + y) * region.width + origin[0] + x) as usize]
                })
            })
            .collect();
        let tile_out = dispatch_grain_gpu(
            gpu, full_size, origin, tile_size, grain, false, 0, &tile_src,
        );
        for y in 0..tile_size.height {
            for x in 0..tile_size.width {
                let f = full_out[((origin[1] + y) * region.width + origin[0] + x) as usize];
                let t = tile_out[(y * tile_size.width + x) as usize];
                for k in 0..4 {
                    assert_eq!(
                        f[k].to_bits(),
                        t[k].to_bits(),
                        "{name} 切片接缝不一致 @ ({x},{y}) 通道 {k}: full={} tile={}",
                        f[k],
                        t[k]
                    );
                }
            }
        }
    }
}

#[test]
fn grain_mono_strict_gray() {
    let gpu = gpu_or_skip!();
    let cfg = GrainConfig::default();
    let full_size = Size::new(8256, 5504);
    let size = Size::new(48, 32);
    let src_f32 = vec![[0.18f32; 3]; size.pixels() as usize];
    let src_f64 = vec![[0.18f64; 3]; size.pixels() as usize];

    for roughness in GrainRoughness::ALL {
        for grain_size in GrainSize::ALL {
            let grain = Grain {
                roughness,
                size: grain_size,
            };
            let cpu = apply_grain(&src_f64, full_size, [0, 0], size, grain, true, &cfg, 0);
            assert!(
                cpu.iter().all(|p| p[0] == p[1] && p[1] == p[2]),
                "CPU 黑白颗粒非逐位单色：{grain:?}"
            );
            let gpu_out =
                dispatch_grain_gpu(gpu, full_size, [0, 0], size, grain, true, 0, &src_f32);
            assert!(
                gpu_out.iter().all(|p| p[0] == p[1] && p[1] == p[2]),
                "GPU 黑白颗粒非逐位单色：{grain:?}"
            );
        }
    }

    // 真实黑白胶片全链路（NegativeStage + PrintStage）
    let lib = library();
    let mut st = EditState::default();
    st.film.stock = "kodak-tri-x-400".into();
    st.print.paper = "ilford-multigrade-v-rc".into();
    st.grain = Grain {
        roughness: GrainRoughness::Strong,
        size: GrainSize::Large,
    };
    let in_tex = LinearImage::from_f32(size, src_f32).upload(gpu);
    let neg_tex = NegativeStage::create_output(&gpu.device, size);
    let out_tex = PrintStage::create_output(&gpu.device, size);
    let mut neg = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib);
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let g = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };
    neg.apply_region(g, &mut enc, &st, &in_tex, &neg_tex, size, [0, 0], None);
    print.apply_region_for_frame(g, &mut enc, &st, &neg_tex, &out_tex, full_size, [0, 0], 0);
    gpu.submit_and_wait(enc);
    let out = gpu.read_rgba32f(&out_tex);
    assert!(
        out.iter().all(|p| p[0] == p[1] && p[1] == p[2]),
        "黑白全链路含颗粒输出非严格单色"
    );
}

#[test]
fn grain_off_is_identity() {
    let gpu = gpu_or_skip!();
    let lib = library();
    let size = Size::new(64, 48);
    let src = sample_test_pixels(size);
    let cfg = GrainConfig::default();
    let src_f64: Vec<[f64; 3]> = src.iter().map(|p| p.map(f64::from)).collect();
    let cpu = apply_grain(&src_f64, size, [0, 0], size, Grain::off(), false, &cfg, 0);
    assert_eq!(cpu, src_f64, "CPU Off 应原样返回");

    let st = EditState {
        grain: Grain::off(),
        ..Default::default()
    };
    let in_tex = LinearImage::from_f32(size, src).upload(gpu);
    let neg_tex = NegativeStage::create_output(&gpu.device, size);
    let out_off = PrintStage::create_output(&gpu.device, size);
    let mut neg = NegativeStage::new(&gpu.device, lib.clone());
    let mut print = PrintStage::new(&gpu.device, lib.clone());
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let g = Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    };
    neg.apply_region(g, &mut enc, &st, &in_tex, &neg_tex, size, [0, 0], None);
    print.apply_region_for_frame(g, &mut enc, &st, &neg_tex, &out_off, size, [0, 0], 0);
    gpu.submit_and_wait(enc);
    let gpu_off = gpu.read_rgba32f(&out_off);

    let model = lib.model(&lib.resolve_state(&st)).unwrap();
    let fp = FilmParams {
        grain: Grain::off(),
        ..FilmParams::default()
    };
    let ref_out = crate::film::reference::apply_image(&model, &fp, size, &src_f64);
    let max_code = ref_out
        .iter()
        .zip(&gpu_off)
        .flat_map(|(c, g)| (0..3).map(move |k| code10_diff(f64::from(g[k]), c[k])))
        .fold(0.0f64, f64::max);
    assert!(max_code <= 0.1, "Off 档应与无颗粒参考一致：{max_code}");
}

#[test]
fn grain_three_zone_tonal_distribution() {
    let cfg = GrainConfig::default();
    let full_size = Size::new(8256, 5504);
    let tile = Size::new(512, 64);
    let grain = Grain::default(); // Weak + Small

    let patch_stats = |lstar_target: f64| -> (f64, f64, f64) {
        let y = grain::t_to_luma(lstar_target / 100.0);
        let src = vec![[y; 3]; tile.pixels() as usize];
        let out = apply_grain(&src, full_size, [100, 100], tile, grain, false, &cfg, 0);
        let l: Vec<f64> = out
            .iter()
            .map(|&p| luma_to_t(rec2020_luma(p)) * 100.0)
            .collect();
        let (mean, std) = mean_std(&l);
        let mut a = Vec::with_capacity((tile.width as usize - 1) * tile.height as usize);
        let mut b = Vec::with_capacity(a.capacity());
        let w = tile.width as usize;
        for row in 0..tile.height as usize {
            for col in 0..w - 1 {
                a.push(l[row * w + col]);
                b.push(l[row * w + col + 1]);
            }
        }
        (mean, std, if std > 0.0 { corr(&a, &b) } else { 0.0 })
    };

    let (_, s_blk, _) = patch_stats(0.0);
    let (_, s_sh, r1_sh) = patch_stats(20.0);
    let (_, s_mid, r1_mid) = patch_stats(50.0);
    let (_, s_hi, r1_hi) = patch_stats(85.0);
    let (_, s_wht, _) = patch_stats(100.0);
    println!(
        "三区分布 (45 MP Weak+Small): blk={s_blk:.4}, sh={s_sh:.3}(r1={r1_sh:.3}), mid={s_mid:.3}(r1={r1_mid:.3}), hi={s_hi:.3}(r1={r1_hi:.3}), wht={s_wht:.4}"
    );
    assert_eq!(s_blk, 0.0, "纯黑必须严格无颗粒");
    assert_eq!(s_wht, 0.0, "纯白必须严格无颗粒");
    assert!(s_sh > s_mid && s_mid > s_hi * 2.0, "阴影 > 中灰 >> 高光");
    assert!(
        r1_sh > r1_mid && r1_mid > r1_hi,
        "粗团簇衰减令 r1 阴影 > 中灰 > 高光"
    );

    let hdr = vec![[1.4, 1.2, 1.1]; 16];
    let hdr_out = apply_grain(
        &hdr,
        full_size,
        [0, 0],
        Size::new(4, 4),
        grain,
        false,
        &cfg,
        0,
    );
    assert_eq!(hdr_out, hdr, "HDR > 1.0 高光必须原样保留");
}

#[test]
fn grain_ux06_downscale_consistency() {
    let cfg = GrainConfig::default();
    let y = 0.18f64;
    let mut worst_rel = 0.0f64;
    let mut worst_mean = 0.0f64;
    for grain_size in GrainSize::ALL {
        let grain = Grain {
            roughness: GrainRoughness::Medium,
            size: grain_size,
        };
        for full_w in [8192u32, 4032u32] {
            for factor in [2usize, 4usize] {
                let full_tile = Size::new(512, 128);
                let full_size = Size::new(full_w, full_w * 2 / 3);
                let small_tile = Size::new(
                    full_tile.width / factor as u32,
                    full_tile.height / factor as u32,
                );
                let small_full =
                    Size::new(full_w / factor as u32, full_size.height / factor as u32);

                let full_src = vec![[y; 3]; full_tile.pixels() as usize];
                let full_out = apply_grain(
                    &full_src,
                    full_size,
                    [0, 0],
                    full_tile,
                    grain,
                    false,
                    &cfg,
                    0,
                );
                let full_l: Vec<f64> = full_out
                    .iter()
                    .map(|&p| luma_to_t(rec2020_luma(p)) * 100.0)
                    .collect();
                let (down_l, _, _) = box_downsample_2d(
                    &full_l,
                    full_tile.width as usize,
                    full_tile.height as usize,
                    factor,
                );

                let small_src = vec![[y; 3]; small_tile.pixels() as usize];
                let small_out = apply_grain(
                    &small_src,
                    small_full,
                    [0, 0],
                    small_tile,
                    grain,
                    false,
                    &cfg,
                    0,
                );
                let small_l: Vec<f64> = small_out
                    .iter()
                    .map(|&p| luma_to_t(rec2020_luma(p)) * 100.0)
                    .collect();

                let (m_down, s_down) = mean_std(&down_l);
                let (m_dir, s_dir) = mean_std(&small_l);
                let rel = (s_down / s_dir - 1.0).abs();
                let mean_diff = (m_down - m_dir).abs() / 100.0;
                worst_rel = worst_rel.max(rel);
                worst_mean = worst_mean.max(mean_diff);
                assert!(
                    rel <= 0.04,
                    "UX-06 缩放一致超限：{grain_size:?} w={full_w} f={factor} down={s_down:.3} dir={s_dir:.3} rel={rel:.4}"
                );
                assert!(
                    mean_diff <= 0.002,
                    "UX-06 均值差超限：{grain_size:?} w={full_w} f={factor} mean_diff={mean_diff:.5}"
                );
            }
        }
    }
    println!(
        "UX-06 12 组最差：std_rel={:.3}% (≤ 4%), mean_diff={worst_mean:.5} (≤ 0.002)",
        worst_rel * 100.0
    );
}

#[test]
fn grain_change_hits_negative_stage_cache() {
    let gpu = gpu_or_skip!();
    let lib = library();
    let size = Size::new(64, 48);
    let in_tex =
        LinearImage::from_f32(size, vec![[0.18f32; 3]; size.pixels() as usize]).upload(gpu);
    let mut pipeline = crate::chain::pipeline(
        &gpu.device,
        lib,
        crate::display_encode::DisplaySpace::Srgb,
        crate::display_encode::ChannelOrder::Rgba,
    );
    let mut st = EditState::default();
    let run = |pipeline: &mut crate::pipeline::Pipeline, st: &EditState| {
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let rp = RenderParams::new(st, RenderGeometry::unscaled(size));
        let out = pipeline
            .record(
                Gpu {
                    device: &gpu.device,
                    queue: &gpu.queue,
                },
                &rp,
                &mut encoder,
                &in_tex,
            )
            .clone();
        gpu.submit_and_wait(encoder);
        gpu.read_rgba8(&out)
    };
    let key0 = crate::pipeline::StageCacheKey::from_film(&st.film);
    let img0 = run(&mut pipeline, &st);
    let hits_before = pipeline.cache_hits();
    st.grain = Grain {
        roughness: GrainRoughness::Strong,
        size: GrainSize::Large,
    };
    assert_eq!(
        crate::pipeline::StageCacheKey::from_film(&st.film),
        key0,
        "切换颗粒参数不应改变 NegativeStage 缓存键"
    );
    let img1 = run(&mut pipeline, &st);
    assert!(
        pipeline.cache_hits() > hits_before,
        "切换颗粒参数应命中 NegativeStage 缓存"
    );
    assert_ne!(img0, img1, "切换颗粒参数后成片像素应变化");
}
