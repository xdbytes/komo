//! RAW 降噪的 GPU 版本：WGSL 计算着色器，用调用方的 `wgpu::Device`，原地改写原图纹理。

use std::borrow::Cow;

use wgpu::util::DeviceExt;

use super::RawNoise;
use super::reference::{LEVELS, REMOVED, THRESHOLD, dct_basis, removal_ratio};
use crate::pipeline::Gpu;

/// 原图纹理的格式：R、G、B 是线性码值，A 是分母。
pub const IMAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Uint;

/// 原图纹理要有的用途：最细层先把一条拷出来，再原地写回。
pub const IMAGE_USAGES: wgpu::TextureUsages = wgpu::TextureUsages::TEXTURE_BINDING
    .union(wgpu::TextureUsages::STORAGE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC);

/// 金字塔各层的格式，存 (Y, Co, Cg)。
const LEVEL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// 和 WGSL 里的 `@workgroup_size(8, 8)` 一致。
const WORKGROUP_SIZE: u32 = 8;

/// 最细层一条多少行工作组（512 行像素）。
const STRIP_GROUP_ROWS: u32 = 64;

/// 一条要多带的行数。下边：窗口伸出 4 行。上边：窗口 4 行；最后一条只剩几行时，底边的镜像会往回读到
/// 条的上边界之上 7 行，所以带 8 行。
const MARGIN_ABOVE: u32 = 8;
const MARGIN_BELOW: u32 = 4;

/// 每次提交几条：命令不攒成一大份，慢显卡上也不会一次占住 GPU 太久。
const STRIPS_PER_SUBMIT: u32 = 2;

/// RAW 降噪管线。创建要编译着色器（首次约 1 秒），每张照片调用一次 [`RawDenoiser::denoise`]。
pub struct RawDenoiser {
    layout: wgpu::BindGroupLayout,
    bilinear: wgpu::Sampler,
    downsample: wgpu::ComputePipeline,
    shrink: wgpu::ComputePipeline,
    /// 一次派发用不到的绑定填 1×1 的纹理：读的是零（最粗层没有更粗的改动，D₄ = 0，读的也是它），
    /// 写的另用一张，因为同一张纹理不能在一次派发里又读又写。
    empty_level: wgpu::Texture,
    empty_codes: wgpu::Texture,
    unused_level: wgpu::Texture,
    unused_codes: wgpu::Texture,
}

/// 金字塔：g₁…g₃ 和 D₁…D₃，下标是层数减一。
pub(super) struct Pyramid {
    pub levels: Vec<wgpu::Texture>,
    pub changes: Vec<wgpu::Texture>,
}

/// 一次派发读写的纹理，没写的用空纹理。
#[derive(Default)]
struct Textures<'a> {
    codes: Option<&'a wgpu::Texture>,
    level: Option<&'a wgpu::Texture>,
    coarser_change: Option<&'a wgpu::Texture>,
    output: Option<&'a wgpu::Texture>,
    output_codes: Option<&'a wgpu::Texture>,
}

impl RawDenoiser {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("raw-denoise"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("raw_denoise.wgsl"))),
        });
        let layout = create_layout(device);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("raw-denoise"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("raw-denoise"),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };
        Self {
            downsample: pipeline("downsample"),
            shrink: pipeline("shrink"),
            bilinear: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("raw-denoise"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            empty_level: create_texture(device, LEVEL_FORMAT, [1, 1]),
            empty_codes: create_texture(device, IMAGE_FORMAT, [1, 1]),
            unused_level: create_texture(device, LEVEL_FORMAT, [1, 1]),
            unused_codes: create_texture(device, IMAGE_FORMAT, [1, 1]),
            layout,
        }
    }

    /// 对整幅原图降噪，原地写回（规格第 3 节）。命令已经提交，不等 GPU 做完：之后提交的命令读到的就是
    /// 降噪后的图。中间纹理在 GPU 做完后由 wgpu 释放。
    pub fn denoise(&self, gpu: Gpu<'_>, image: &wgpu::Texture, noise: &RawNoise) {
        self.denoise_in_strips(gpu, image, noise, STRIP_GROUP_ROWS);
    }

    /// 最细层每条 `strip_rows` 行工作组。条的高度不影响结果，测试用不同的值核对。
    pub(super) fn denoise_in_strips(
        &self,
        gpu: Gpu<'_>,
        image: &wgpu::Texture,
        noise: &RawNoise,
        strip_rows: u32,
    ) {
        assert_eq!(image.format(), IMAGE_FORMAT, "RAW 降噪的原图格式不对");
        assert!(
            image.usage().contains(IMAGE_USAGES),
            "RAW 降噪的原图纹理缺用途：{:?}",
            IMAGE_USAGES - image.usage()
        );
        let pyramid = self.coarse_levels(gpu, image, noise);

        let [width, height] = [image.width(), image.height()];
        let group_rows = height.div_ceil(WORKGROUP_SIZE);
        let strip_count = group_rows.div_ceil(strip_rows);
        // 第 k 条要读的图像行
        let span = |k: u32| {
            let top = (k * strip_rows * WORKGROUP_SIZE).saturating_sub(MARGIN_ABOVE);
            let bottom = (k + 1) * strip_rows * WORKGROUP_SIZE + MARGIN_BELOW;
            (top, bottom.min(height))
        };
        let strip_height = strip_rows * WORKGROUP_SIZE + MARGIN_ABOVE + MARGIN_BELOW;
        let strips = [(); 2]
            .map(|()| create_texture(gpu.device, IMAGE_FORMAT, [width, strip_height.min(height)]));
        let copy_out = |encoder: &mut wgpu::CommandEncoder, k: u32| {
            if k >= strip_count {
                return;
            }
            let (top, bottom) = span(k);
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d { x: 0, y: top, z: 0 },
                    ..image.as_image_copy()
                },
                strips[(k % 2) as usize].as_image_copy(),
                wgpu::Extent3d {
                    width,
                    height: bottom - top,
                    depth_or_array_layers: 1,
                },
            );
        };

        let new_encoder = || {
            gpu.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("raw-denoise-finest"),
                })
        };
        let mut encoder = new_encoder();
        copy_out(&mut encoder, 0);
        for k in 0..strip_count {
            // 写这一条会盖掉下一条要读的上边几行，所以先把下一条拷出来
            copy_out(&mut encoder, k + 1);
            let first_row = k * strip_rows;
            self.dispatch(
                gpu.device,
                &mut encoder,
                &self.shrink,
                &params_bytes(noise, 0, [width, height], first_row, span(k).0),
                Textures {
                    codes: Some(&strips[(k % 2) as usize]),
                    coarser_change: Some(&pyramid.changes[0]),
                    output_codes: Some(image),
                    ..Default::default()
                },
                [
                    width.div_ceil(WORKGROUP_SIZE),
                    strip_rows.min(group_rows - first_row),
                ],
            );
            if (k + 1) % STRIPS_PER_SUBMIT == 0 {
                let full = std::mem::replace(&mut encoder, new_encoder());
                gpu.queue.submit([full.finish()]);
            }
        }
        gpu.queue.submit([encoder.finish()]);
    }

    /// 建金字塔，收缩最细层以外的各层（规格 3.2、3.3），并提交。
    pub(super) fn coarse_levels(
        &self,
        gpu: Gpu<'_>,
        image: &wgpu::Texture,
        noise: &RawNoise,
    ) -> Pyramid {
        let mut sizes = vec![[image.width(), image.height()]];
        for level in 1..LEVELS {
            sizes.push(sizes[level - 1].map(|n| n.div_ceil(2)));
        }
        let create = || -> Vec<wgpu::Texture> {
            sizes[1..]
                .iter()
                .map(|&size| create_texture(gpu.device, LEVEL_FORMAT, size))
                .collect()
        };
        let pyramid = Pyramid {
            levels: create(),
            changes: create(),
        };
        let groups = |size: [u32; 2]| size.map(|n| n.div_ceil(WORKGROUP_SIZE));
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("raw-denoise-coarse"),
            });
        for level in 1..LEVELS {
            let from = level - 1;
            let (codes, finer) = match from {
                0 => (Some(image), None),
                _ => (None, Some(&pyramid.levels[from - 1])),
            };
            self.dispatch(
                gpu.device,
                &mut encoder,
                &self.downsample,
                &params_bytes(noise, from, sizes[from], 0, 0),
                Textures {
                    codes,
                    level: finer,
                    output: Some(&pyramid.levels[level - 1]),
                    ..Default::default()
                },
                groups(sizes[level]),
            );
        }
        for level in (1..LEVELS).rev() {
            self.dispatch(
                gpu.device,
                &mut encoder,
                &self.shrink,
                &params_bytes(noise, level, sizes[level], 0, 0),
                Textures {
                    level: Some(&pyramid.levels[level - 1]),
                    coarser_change: pyramid.changes.get(level),
                    output: Some(&pyramid.changes[level - 1]),
                    ..Default::default()
                },
                groups(sizes[level]),
            );
        }
        gpu.queue.submit([encoder.finish()]);
        pyramid
    }

    fn dispatch(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::ComputePipeline,
        params: &[u8],
        textures: Textures<'_>,
        groups: [u32; 2],
    ) {
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("raw-denoise-params"),
            contents: params,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let views = [
            textures.codes.unwrap_or(&self.empty_codes),
            textures.level.unwrap_or(&self.empty_level),
            textures.coarser_change.unwrap_or(&self.empty_level),
            textures.output.unwrap_or(&self.unused_level),
            textures.output_codes.unwrap_or(&self.unused_codes),
        ]
        .map(|texture| texture.create_view(&wgpu::TextureViewDescriptor::default()));
        let [codes, level, coarser_change, output, output_codes] = &views;
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("raw-denoise"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: params.as_entire_binding(),
                },
                texture(1, codes),
                texture(2, level),
                texture(3, coarser_change),
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.bilinear),
                },
                texture(5, output),
                texture(6, output_codes),
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("raw-denoise"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(groups[0], groups[1], 1);
    }
}

fn create_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let sampled = |sample_type| wgpu::BindingType::Texture {
        sample_type,
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    };
    let stored = |format| wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format,
        view_dimension: wgpu::TextureViewDimension::D2,
    };
    let filterable = wgpu::TextureSampleType::Float { filterable: true };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("raw-denoise"),
        entries: &[
            entry(
                0,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entry(1, sampled(wgpu::TextureSampleType::Uint)),
            entry(2, sampled(filterable)),
            entry(3, sampled(filterable)),
            entry(
                4,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
            entry(5, stored(LEVEL_FORMAT)),
            entry(6, stored(IMAGE_FORMAT)),
        ],
    })
}

fn create_texture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    [width, height]: [u32; 2],
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("raw-denoise"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        // COPY_DST 给最细层的条；COPY_SRC 给测试逐级读回
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// WGSL 里 `Params` 的字节。
fn params_bytes(
    noise: &RawNoise,
    level: usize,
    size: [u32; 2],
    first_group_row: u32,
    codes_top: u32,
) -> Vec<u8> {
    let white = noise.camera_white;
    let [slope_r, slope_g, slope_b] = white.map(|w| noise.a / w);
    let [floor_r, floor_g, floor_b] = white.map(|w| noise.b / (w * w));
    let [y, co, cg] = THRESHOLD.map(|t| t * t);
    let [rate_rb, rate_g] = noise.cfa.inverse_rates();
    let mut vectors = vec![
        [slope_r, slope_g, slope_b, 1.0 / removal_ratio(noise.cfa)],
        [floor_r, floor_g, floor_b, REMOVED[0]],
        [
            white[0],
            white[1],
            white[2],
            f64::from(u8::from(level == 0)),
        ],
        [y, co, cg, 0.0],
        [rate_rb, rate_g, 0.0, 0.0],
    ];
    let power = &noise.cfa.noise_power()[level];
    vectors.extend((0..64).map(|i| {
        let [y, co, cg] = [0, 1, 2].map(|k| f64::from(power[k][i]));
        [y, co, cg, 0.0]
    }));
    vectors.extend((0..8).map(|k| std::array::from_fn(|x| dct_basis(k, x))));
    vectors.extend((0..16).map(|i| std::array::from_fn(|k| dct_basis(4 * (i % 2) + k, i / 2))));
    [size[0], size[1], first_group_row, codes_top]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .chain(
            vectors
                .iter()
                .flatten()
                .flat_map(|&v| (v as f32).to_le_bytes()),
        )
        .collect()
}
