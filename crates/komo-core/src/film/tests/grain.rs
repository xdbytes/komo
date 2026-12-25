//! 成片域双尺度结构颗粒（D-50、D-56，规格 `docs/specs/film-model.md` 第 19.4 节）验证。

use super::gpu::{LinearImage, library};
use crate::display_encode::reference::srgb_encode;
use crate::edit::{EditState, Grain, GrainRoughness};
use crate::film::gpu::{GRAIN_SHADER_SOURCE, GRAIN_TONE_BUILDS};
use crate::film::grain::{
    self, GRAIN_PARAMS_SIZE, GrainConfig, GrainGpuKernels, GrainTone, apply_grain,
    coarse_bspline_field1, grain_params_bytes, hash_sum1, hash_sums4, hash_z4, luma_to_t,
    rec2020_luma, t_to_luma,
};
use crate::film::{
    FilmLibrary, FilmModel, FilmParams, FilmStock, MIDDLE_GRAY, NEGATIVE_FORMAT, NegativeStage,
    PrintStage, reference,
};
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

/// 仓库里的全部胶片包。
fn full_library() -> FilmLibrary {
    let films = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    FilmLibrary::new(std::fs::read_dir(films).unwrap().filter_map(|entry| {
        let path = entry.unwrap().path();
        (path.extension().is_some_and(|e| e == "toml") && !path.ends_with("stocks.toml"))
            .then(|| FilmStock::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap())
    }))
    .unwrap()
}

/// 胶片 `id` 印在推荐介质上（黑白用默认黑白相纸）。
fn recommended_model(lib: &FilmLibrary, id: &str) -> std::sync::Arc<FilmModel> {
    let mut state = EditState::default();
    state.film.stock = id.into();
    state.print.paper = lib.recommended_paper(id);
    lib.model(&lib.resolve_state(&state)).unwrap()
}

/// 默认的一对（彩色）或 Tri-X（黑白）的影调表。
fn test_tone(mono: bool) -> GrainTone {
    let id = if mono {
        "kodak-tri-x-400"
    } else {
        "kodak-portra-400"
    };
    let model = recommended_model(&library(), id);
    assert_eq!(model.mono, mono);
    GrainTone::build(&model, &FilmParams::default(), &GrainConfig::default())
}

/// 影调表在明度 `t` 处对应的 48 μm 孔径强度（σL*）：σ 乘回两层合成的增益。
fn strength_48(tone: &GrainTone, t: f64) -> f64 {
    let cfg = GrainConfig::default();
    let (alpha, balance) = (cfg.coarse_energy_weight(t), cfg.coarse_point_balance());
    100.0 * tone.sigma_at(t) * (1.0 - alpha + alpha * balance * balance).sqrt()
}

fn lstar(rgb: [f64; 3]) -> f64 {
    100.0 * luma_to_t(rec2020_luma(rgb))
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
    tone: &GrainTone,
    frame_seed: u32,
    pixels: &[[f32; 3]],
) -> Vec<[f32; 4]> {
    let kernels = GrainGpuKernels::build(full_size, grain.roughness, &GrainConfig::default());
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
    let params_bytes = grain_params_bytes(tile_origin, frame_seed, tone, &kernels);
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
    let kernels = GrainGpuKernels::build(Size::new(8256, 5504), GrainRoughness::Strong, &cfg);
    let tone = test_tone(false);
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
        let bytes = grain_params_bytes(origin, seed, &tone, &kernels);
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
    let kernels = GrainGpuKernels::build(full_size, GrainRoughness::Strong, &cfg);
    assert!(kernels.is_bspline());
    let p_eff = cfg.effective_pixel_um(full_size, GrainRoughness::Strong);
    let tone = test_tone(false);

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
        let bytes = grain_params_bytes(origin, 0, &tone, &kernels);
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
fn grain_enlargement_and_direct_kernel_limits() {
    let cfg = GrainConfig::default();
    assert_eq!(
        (cfg.fine_diameter_um, cfg.coarse_diameter_um),
        (16.25, 24.375)
    );
    assert_eq!(
        GrainRoughness::ALL.map(GrainRoughness::enlargement),
        [1.0, 2.0_f64.sqrt(), 2.0, 2.0 * 2.0_f64.sqrt()]
    );

    // 细核越过半宽 2 和粗核切换 B 样条的两个边界，包含最后一档直接核。
    for (roughness, last_r2, last_direct) in [
        (GrainRoughness::Weak, 5091, 6788),
        (GrainRoughness::Medium, 3600, 4800),
        (GrainRoughness::Strong, 2545, 3394),
    ] {
        let build = |w| GrainGpuKernels::build(Size::new(w, 1024), roughness, &cfg);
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

    use GrainRoughness::{Medium, Strong, Weak};
    let tones = [test_tone(false), test_tone(true)];
    // 名称、整图尺寸、位置、档位、黑白、种子。
    let cases = [
        (
            "direct-color",
            Size::new(2560, 1707),
            [0, 0],
            Weak,
            false,
            0u32,
        ),
        (
            "direct-mono",
            Size::new(2560, 1707),
            [17, 9],
            Medium,
            true,
            7,
        ),
        (
            "direct-12mp",
            Size::new(4032, 3024),
            [23, 11],
            Medium,
            false,
            3,
        ),
        (
            "direct-radius-3",
            Size::new(5600, 3733),
            [17, 9],
            Weak,
            false,
            0,
        ),
        (
            "direct-radius-4",
            Size::new(4800, 3200),
            [17, 9],
            Medium,
            false,
            0,
        ),
        (
            "bspline-boundary",
            Size::new(4801, 3200),
            [31, 5],
            Medium,
            false,
            0,
        ),
        (
            "bspline-color",
            Size::new(8256, 5504),
            [17, 9],
            Strong,
            false,
            0,
        ),
        (
            // 一亿像素：细核半宽到上限 8，截断。
            "bspline-mono",
            Size::new(11648, 8736),
            [33, 5],
            Strong,
            true,
            42,
        ),
    ];

    for (name, full_size, origin, roughness, mono, seed) in cases {
        let grain = Grain { roughness };
        let tone = &tones[usize::from(mono)];
        let kernels = GrainGpuKernels::build(full_size, roughness, &cfg);
        assert_eq!(kernels.is_bspline(), name.starts_with("bspline"));
        let cpu = apply_grain(&src_f64, full_size, origin, size, grain, tone, &cfg, seed);
        let gpu_out = dispatch_grain_gpu(gpu, full_size, origin, size, grain, tone, seed, &src_f32);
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
    let grain = Grain {
        roughness: GrainRoughness::Strong,
    };
    let tone = test_tone(false);
    let full_size_cases = [
        ("direct", Size::new(3000, 2000)),
        ("bspline", Size::new(8256, 5504)),
    ];
    let region = Size::new(128, 96);
    let src = sample_test_pixels(region);
    for (name, full_size) in full_size_cases {
        let full_out = dispatch_grain_gpu(gpu, full_size, [0, 0], region, grain, &tone, 0, &src);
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
            gpu, full_size, origin, tile_size, grain, &tone, 0, &tile_src,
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

    let tone = test_tone(true);
    for roughness in GrainRoughness::ALL {
        let grain = Grain { roughness };
        let cpu = apply_grain(&src_f64, full_size, [0, 0], size, grain, &tone, &cfg, 0);
        assert!(
            cpu.iter().all(|p| p[0] == p[1] && p[1] == p[2]),
            "CPU 黑白颗粒非逐位单色：{grain:?}"
        );
        let gpu_out = dispatch_grain_gpu(gpu, full_size, [0, 0], size, grain, &tone, 0, &src_f32);
        assert!(
            gpu_out.iter().all(|p| p[0] == p[1] && p[1] == p[2]),
            "GPU 黑白颗粒非逐位单色：{grain:?}"
        );
    }

    // 真实黑白胶片全链路（NegativeStage + PrintStage）
    let lib = library();
    let mut st = EditState::default();
    st.film.stock = "kodak-tri-x-400".into();
    st.print.paper = "ilford-multigrade-v-rc".into();
    st.grain = Grain {
        roughness: GrainRoughness::Strong,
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
    let cpu = apply_grain(
        &src_f64,
        size,
        [0, 0],
        size,
        Grain::off(),
        &test_tone(false),
        &cfg,
        0,
    );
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

/// 21 款相机胶片印在推荐介质上（黑白用 MULTIGRADE V RC）、默认参数、弱档的成片颗粒度：48 μm 孔径 σL*，
/// 依次是 L*20、18% 中灰、L*80（规格第 19.4 节的表；黑白已乘 0.7）。
const STRENGTH_48: [(&str, [f64; 3]); 21] = [
    ("fujichrome-astia-100f", [0.244, 0.331, 0.291]),
    ("fujichrome-provia-100f", [0.269, 0.350, 0.300]),
    ("fujichrome-velvia-100", [0.275, 0.378, 0.332]),
    ("fujichrome-velvia-50", [0.302, 0.392, 0.336]),
    ("fujicolor-pro-160c", [0.471, 0.675, 0.413]),
    ("fujicolor-pro-400h", [0.651, 0.905, 0.547]),
    ("fujicolor-superia-xtra-400", [0.529, 0.832, 0.500]),
    ("fujifilm-eterna-vivid-160", [0.640, 0.754, 0.367]),
    ("fujifilm-reala-500d", [0.652, 0.767, 0.390]),
    ("kodak-ektachrome-e100", [0.287, 0.379, 0.327]),
    ("kodak-ektar-100", [0.367, 0.418, 0.232]),
    ("kodak-gold-200", [0.876, 0.994, 0.593]),
    ("kodak-kodachrome-64", [0.386, 0.506, 0.433]),
    ("kodak-portra-160", [0.410, 0.501, 0.347]),
    ("kodak-portra-400", [0.572, 0.709, 0.488]),
    ("kodak-pro-image-100", [0.734, 0.987, 0.564]),
    ("kodak-t-max-100", [0.515, 0.727, 0.732]),
    ("kodak-t-max-400", [0.477, 0.744, 0.798]),
    ("kodak-tri-x-400", [0.865, 1.165, 1.396]),
    ("kodak-ultramax-400", [0.923, 1.051, 0.636]),
    ("kodak-vision3-500t", [0.797, 0.879, 0.464]),
];

/// 每卷的强弱和影调与规格第 19.4 节的表差 ≤ 2%，防止以后改坏。
#[test]
fn grain_strength_matches_the_spec_table() {
    let lib = full_library();
    let cameras = lib.stocks().filter(|s| s.kind.is_camera_film());
    assert!(
        cameras
            .map(|s| s.id.clone())
            .eq(STRENGTH_48.map(|(id, _)| id))
    );
    let cfg = GrainConfig::default();
    let mut worst = 0.0f64;
    for (id, expected) in STRENGTH_48 {
        let tone = GrainTone::build(&recommended_model(&lib, id), &FilmParams::default(), &cfg);
        let got = [0.20, luma_to_t(MIDDLE_GRAY), 0.80].map(|t| strength_48(&tone, t));
        for (g, e) in got.into_iter().zip(expected) {
            worst = worst.max((g / e - 1.0).abs());
        }
    }
    println!("和规格表最大差 {:.2}%（≤ 2%）", 100.0 * worst);
    assert!(worst <= 0.02);
}

/// 181 点、128 格的影调表和密表（2881 点、1024 格）的差：L*0–95 ≤ 0.12、L*95–100 ≤ 0.30（48 μm σL*）。
#[test]
fn grain_tone_table_is_dense_enough() {
    let lib = full_library();
    let base = FilmParams::default;
    let cases = [
        ("默认", base()),
        (
            "欠两档",
            FilmParams {
                exposure: -2.0,
                print_exposure: -1.0,
                ..base()
            },
        ),
        (
            "反差+100",
            FilmParams {
                contrast: 100.0,
                ..base()
            },
        ),
        (
            "反差−100",
            FilmParams {
                contrast: -100.0,
                ..base()
            },
        ),
        (
            "高光阴影到头",
            FilmParams {
                highlights: -100.0,
                shadows: 100.0,
                ..base()
            },
        ),
    ];
    let mut worst = [0.0f64; 2];
    for (id, _) in STRENGTH_48 {
        let model = recommended_model(&lib, id);
        for (name, params) in &cases {
            let mut dense = vec![0.0; 1024];
            grain::spread_over_tone(&grain::gray_axis(&model, params, 2881), &mut dense);
            let mut table = GrainTone {
                mono: model.mono,
                sigma: [0.0; grain::GRAIN_TONE_NODES],
            };
            let axis = grain::gray_axis(&model, params, grain::GRAY_AXIS_SAMPLES);
            grain::spread_over_tone(&axis, &mut table.sigma);
            for (i, &d) in dense.iter().enumerate() {
                let t = i as f64 / 1023.0;
                let error = 100.0 * (table.sigma_at(t) - d).abs();
                let zone = usize::from(t >= 0.95);
                worst[zone] = worst[zone].max(error);
                assert!(
                    error <= [0.12, 0.30][zone],
                    "{id} {name} L*{:.1}：差 {error:.3}",
                    100.0 * t
                );
            }
        }
    }
    println!(
        "影调表对密表最大差：L*0–95 {:.3}（≤ 0.12），L*95–100 {:.3}（≤ 0.30）",
        worst[0], worst[1]
    );
}

/// 中灰轴按“胶片实际受到的曝光”取样：不管负片曝光拨到几档，第 i 点都和 `trace` 在
/// `0.18 · 2^(e_i − 负片曝光)` 处的成片明度相同，所以影调表不看负片曝光。印放、影调、色彩、曲线都在里面。
#[test]
fn grain_gray_axis_follows_the_real_chain() {
    let lib = full_library();
    let curve = crate::film::ToneCurve {
        rgb: vec![[0.0, 0.0], [0.4, 0.55], [1.0, 1.0]],
        ..Default::default()
    };
    let params = |exposure: f64| FilmParams {
        exposure,
        temperature: 40.0,
        tint: -20.0,
        print_exposure: 0.7,
        filters: [5.0, -10.0, 20.0],
        bw_filter: crate::film::BwFilter::Red,
        bw_grade: 3.5,
        contrast: 30.0,
        highlights: -40.0,
        shadows: 25.0,
        saturation: 20.0,
        color_depth: 35.0,
        curve: curve.clone(),
        ..FilmParams::default()
    };
    let models = [
        recommended_model(&lib, "kodak-portra-400"),
        recommended_model(&lib, "fujichrome-velvia-50"),
        recommended_model(&lib, "kodak-tri-x-400"),
        lib.model(&lib.resolve("kodak-gold-200", crate::film::DIRECT_SCAN_STANDARD_ID))
            .unwrap(),
    ];
    let mut worst = 0.0f64;
    for model in &models {
        for exposure in [-2.0, 0.0, 1.6] {
            let params = params(exposure);
            for (i, [t, s]) in grain::gray_axis(model, &params, 37).into_iter().enumerate() {
                let y = MIDDLE_GRAY * (-10.0 + 0.5 * i as f64 - exposure).exp2();
                let printed = reference::trace(model, &params, [y; 3]).rgb;
                worst = worst.max((t - luma_to_t(rec2020_luma(printed))).abs());
                assert!(s.is_finite() && s >= 0.0);
            }
        }
    }
    println!("中灰轴明度和整条链路的最大差：{worst:.2e}（≤ 1e-9）");
    assert!(worst <= 1e-9);
}

/// 底片欠曝再印亮，中灰变粗；黑白过曝再压暗也变粗（影调表跟着印放走，不跟着负片曝光走）。
#[test]
fn grain_follows_exposure_through_the_print() {
    let lib = full_library();
    let cfg = GrainConfig::default();
    let mid = luma_to_t(MIDDLE_GRAY);
    for (id, stops, expected) in [
        ("kodak-portra-400", -2.0, 1.24),
        ("kodak-tri-x-400", 2.0, 1.20),
    ] {
        let model = recommended_model(&lib, id);
        // 印放曝光拨到 `stops` 档的中灰重新印成 18% 灰。
        let (mut lo, mut hi) = (-5.0f64, 5.0f64);
        let luma = |print_exposure: f64| {
            let params = FilmParams {
                exposure: stops,
                print_exposure,
                ..FilmParams::default()
            };
            rec2020_luma(reference::trace(&model, &params, [MIDDLE_GRAY; 3]).rgb)
        };
        for _ in 0..50 {
            let m = 0.5 * (lo + hi);
            if luma(m) > MIDDLE_GRAY {
                lo = m;
            } else {
                hi = m;
            }
        }
        let strength = |print_exposure: f64| {
            let params = FilmParams {
                print_exposure,
                ..FilmParams::default()
            };
            strength_48(&GrainTone::build(&model, &params, &cfg), mid)
        };
        let ratio = strength(lo) / strength(0.0);
        println!(
            "{id} {stops:+} 档、印放 {lo:+.2} 档拉回：中灰颗粒 {ratio:.3} 倍（约 {expected}）"
        );
        assert!((ratio / expected - 1.0).abs() <= 0.02);
    }
}

/// 摊格子：先升后降时同一格取平均，没经过的格子取最近的。
#[test]
fn grain_spread_averages_folds_and_fills_gaps() {
    let mut nodes = [0.0; 11];
    grain::spread_over_tone(&[[0.18, 1.0], [0.62, 1.0], [0.38, 3.0]], &mut nodes);
    assert_eq!(nodes[..4], [1.0; 4]);
    for (j, expected) in [
        (4, (1.0 + 2.0 / 0.24 * 0.22 + 1.0) / 2.0),
        (6, (1.0 + 1.0 + 2.0 / 0.24 * 0.02) / 2.0),
    ] {
        assert!((nodes[j] - expected).abs() < 1e-12, "{j}: {}", nodes[j]);
    }
    assert_eq!(nodes[7..], [nodes[6]; 4]);
}

/// 平坦灰块按 48 μm 圆孔径量：强度是影调表的 1.33 / 1.71 / 2.12 倍（各 ±5%）。
#[test]
fn grain_flat_patch_strength() {
    // 6 μm 一像素：圆孔径直径正好 8 像素；每个像素按被圆盖住的面积加权。
    let full_size = Size::new(6000, 4000);
    let size = Size::new(512, 512);
    let mut disk = [[0.0f64; 8]; 8];
    for (y, row) in disk.iter_mut().enumerate() {
        for (x, w) in row.iter_mut().enumerate() {
            for i in 0..256 {
                let dx = x as f64 + (f64::from(i % 16) + 0.5) / 16.0 - 4.0;
                let dy = y as f64 + (f64::from(i / 16) + 0.5) / 16.0 - 4.0;
                *w += f64::from(u8::from(dx * dx + dy * dy <= 16.0));
            }
        }
    }
    let area: f64 = disk.iter().flatten().sum();

    let lib = full_library();
    let cfg = GrainConfig::default();
    for (id, l) in [
        ("kodak-portra-400", 20.0),
        ("kodak-portra-400", 49.5),
        ("kodak-portra-400", 80.0),
        ("fujichrome-velvia-50", 49.5),
        ("kodak-tri-x-400", 49.5),
        ("kodak-tri-x-400", 80.0),
    ] {
        let model = recommended_model(&lib, id);
        let tone = GrainTone::build(&model, &FilmParams::default(), &cfg);
        let src = vec![[t_to_luma(l / 100.0); 3]; size.pixels() as usize];
        for (roughness, expected) in [
            (GrainRoughness::Weak, 1.33),
            (GrainRoughness::Medium, 1.71),
            (GrainRoughness::Strong, 2.12),
        ] {
            let grain = Grain { roughness };
            let out: Vec<f64> =
                apply_grain(&src, full_size, [600, 600], size, grain, &tone, &cfg, 7)
                    .into_iter()
                    .map(lstar)
                    .collect();
            let mut read = Vec::new();
            for y in (0..=504).step_by(4) {
                for x in (0..=504).step_by(4) {
                    let sum: f64 = (0..64)
                        .map(|i| disk[i / 8][i % 8] * out[(y + i / 8) * 512 + x + i % 8])
                        .sum();
                    read.push(sum / area);
                }
            }
            let ratio = mean_std(&read).1 / strength_48(&tone, l / 100.0);
            println!(
                "{id} L*{l} {}: {ratio:.3}（{expected} ±5%）",
                roughness.id()
            );
            assert!((ratio / expected - 1.0).abs() <= 0.05);
        }
    }
}

/// 纯黑、纯白和高于 1 的高光原样保留；粗团簇从阴影到高光衰减，相邻像素的相关跟着降。
#[test]
fn grain_keeps_the_ends_and_fades_clumps() {
    let cfg = GrainConfig::default();
    let full_size = Size::new(8256, 5504);
    let size = Size::new(512, 64);
    let grain = Grain::default();
    let tone = test_tone(false);
    for value in [[0.0; 3], [1.0; 3], [1.4, 1.2, 1.1], [f64::NAN, 0.2, 0.2]] {
        let out = apply_grain(
            &[value; 16],
            full_size,
            [0, 0],
            Size::new(4, 4),
            grain,
            &tone,
            &cfg,
            0,
        );
        assert!(
            out.iter()
                .all(|p| p.map(f64::to_bits) == value.map(f64::to_bits))
        );
    }
    // 单精度会把纯白算成 0.9999999：表的最后一格是 0，差这么一点不能多出颗粒。
    for mono in [false, true] {
        let tone = test_tone(mono);
        let out = apply_grain(
            &[[1.0 - 6e-8; 3]; 4096],
            full_size,
            [0, 0],
            Size::new(64, 64),
            grain,
            &tone,
            &cfg,
            0,
        );
        assert!(out.iter().flatten().all(|v| (v - 1.0).abs() < 1e-6));
    }
    let r1 = [20.0, 50.0, 85.0].map(|l: f64| {
        let src = vec![[t_to_luma(l / 100.0); 3]; size.pixels() as usize];
        let out: Vec<f64> = apply_grain(&src, full_size, [100, 100], size, grain, &tone, &cfg, 0)
            .into_iter()
            .map(lstar)
            .collect();
        let row = |skip: usize| {
            out.chunks(size.width as usize)
                .flat_map(move |r| r[skip..r.len() - 1 + skip].iter().copied())
                .collect::<Vec<f64>>()
        };
        corr(&row(0), &row(1))
    });
    println!(
        "相邻像素相关：L*20 {:.3}，L*50 {:.3}，L*85 {:.3}",
        r1[0], r1[1], r1[2]
    );
    assert!(r1[0] > r1[1] && r1[1] > r1[2]);
}

/// 颗粒不改变平均明度（≤ 0.05 L*）。查颗粒最重的 Tri-X 强档；单块灰的平均本身有约 0.05 的抽样起伏，
/// 所以取 16 个种子的平均。
#[test]
fn grain_keeps_mean_lightness() {
    let lib = full_library();
    let cfg = GrainConfig::default();
    let full_size = Size::new(6000, 4000);
    let size = Size::new(512, 512);
    let grain = Grain {
        roughness: GrainRoughness::Strong,
    };
    let model = recommended_model(&lib, "kodak-tri-x-400");
    let tone = GrainTone::build(&model, &FilmParams::default(), &cfg);
    for l in [20.0, 49.5, 80.0] {
        let src = vec![[t_to_luma(l / 100.0); 3]; size.pixels() as usize];
        let shift = |seed| {
            let out = apply_grain(&src, full_size, [600, 600], size, grain, &tone, &cfg, seed);
            mean_std(&out.into_iter().map(lstar).collect::<Vec<_>>()).0 - l
        };
        let mean = std::thread::scope(|scope| {
            let shift = &shift;
            let runs: Vec<_> = (1..=16)
                .map(|seed| scope.spawn(move || shift(seed)))
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).sum::<f64>() / 16.0
        });
        println!("Tri-X 强档 L*{l}：平均明度变化 {mean:+.4}（≤ 0.05）");
        assert!(mean.abs() <= 0.05);
    }
}

/// UX-06：全分辨率的颗粒按面积缩小 2×、4×、8×，和直接在小尺寸渲染的强度差 ≤ 4%。
#[test]
fn grain_ux06_downscale_consistency() {
    let cfg = GrainConfig::default();
    let mut worst = [0.0f64; 2];
    for (mono, y) in [(false, 0.18), (true, t_to_luma(0.80))] {
        let tone = test_tone(mono);
        for roughness in [
            GrainRoughness::Weak,
            GrainRoughness::Medium,
            GrainRoughness::Strong,
        ] {
            let grain = Grain { roughness };
            for full_w in [8192u32, 4096] {
                let full_size = Size::new(full_w, full_w * 2 / 3);
                let luma = |full_size, origin, size: Size| -> Vec<f64> {
                    let src = vec![[y; 3]; size.pixels() as usize];
                    apply_grain(&src, full_size, origin, size, grain, &tone, &cfg, 7)
                        .into_iter()
                        .map(rec2020_luma)
                        .collect()
                };
                let full = luma(full_size, [1024, 1024], Size::new(1024, 1024));
                for factor in [2u32, 4, 8] {
                    let (down, _, _) = box_downsample_2d(&full, 1024, 1024, factor as usize);
                    let small = Size::new(full_w / factor, full_size.height / factor);
                    let direct = luma(small, [100, 100], Size::new(400, 400));
                    let (m_down, s_down) = mean_std(&down);
                    let (m_direct, s_direct) = mean_std(&direct);
                    let rel = (s_down / s_direct - 1.0).abs();
                    let mean = (luma_to_t(m_down) - luma_to_t(m_direct)).abs();
                    worst = [worst[0].max(rel), worst[1].max(mean)];
                    assert!(
                        rel <= 0.04 && mean <= 0.002,
                        "UX-06 超限：{} w={full_w} 1/{factor}：强度差 {rel:.4}，均值差 {mean:.5}",
                        roughness.id()
                    );
                }
            }
        }
    }
    println!(
        "UX-06 36 组最差：强度差 {:.2}%（≤ 4%），均值差 {:.5}（≤ 0.002）",
        100.0 * worst[0],
        worst[1]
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

/// 影调表只在算它用的参数或模型变了时重建：换档位、缩放、平移、分块、拖负片曝光和光晕都沿用。
#[test]
fn grain_tone_is_rebuilt_only_when_its_inputs_change() {
    let gpu = gpu_or_skip!();
    let size = Size::new(32, 32);
    let neg_tex = LinearImage::from_f32(size, vec![[0.5; 3]; 1024]).upload(gpu);
    let out_tex = PrintStage::create_output(&gpu.device, size);
    let mut print = PrintStage::new(&gpu.device, library());
    let mut st = EditState::default();
    let mut builds = |st: &EditState, full_size: Size, origin: [u32; 2]| {
        let before = GRAIN_TONE_BUILDS.with(std::cell::Cell::get);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let handles = Gpu {
            device: &gpu.device,
            queue: &gpu.queue,
        };
        print.apply_region_for_frame(
            handles,
            &mut encoder,
            st,
            &neg_tex,
            &out_tex,
            full_size,
            origin,
            0,
        );
        gpu.submit_and_wait(encoder);
        GRAIN_TONE_BUILDS.with(std::cell::Cell::get) - before
    };

    let full = Size::new(8256, 5504);
    st.grain = Grain::off();
    assert_eq!(builds(&st, full, [0, 0]), 0, "关档不建表");
    st.grain = Grain::default();
    assert_eq!(builds(&st, full, [0, 0]), 1);
    assert_eq!(builds(&st, full, [1024, 0]), 0, "平移、分块");
    assert_eq!(builds(&st, Size::new(2560, 1707), [0, 0]), 0, "缩放");
    st.grain.roughness = GrainRoughness::Strong;
    assert_eq!(builds(&st, full, [0, 0]), 0, "换档位");
    st.film.exposure = 1.5;
    st.film.halation = 80.0;
    assert_eq!(builds(&st, full, [0, 0]), 0, "负片曝光、光晕");
    st.print.exposure = 0.5;
    assert_eq!(builds(&st, full, [0, 0]), 1, "印放曝光");
    st.tone.contrast = 20.0;
    assert_eq!(builds(&st, full, [0, 0]), 1, "反差");
    st.film.temperature = 15.0;
    assert_eq!(builds(&st, full, [0, 0]), 1, "色温");
    st.print.paper = "kodak-supra-endura".into();
    assert_eq!(builds(&st, full, [0, 0]), 1, "相纸");
    assert_eq!(builds(&st, full, [0, 0]), 0);
}
