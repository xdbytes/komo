//! 流水线接口的测试：环节串接的检查、中间纹理的分配和复用、参数的传递，
//! 以及显示编码经流水线运行和直接调用结果逐位相同。

use std::sync::{Arc, Mutex};

use super::{ChainError, Gpu, Pipeline, RenderGeometry, RenderParams, Size, Stage};
use crate::display_encode::{ChannelOrder, DisplayEncoder};
use crate::edit::{EditState, Exposure};
use crate::testing::gpu::{self as test_gpu, TestGpu, f16_bytes, f16_to_f64, f32_bytes};

use wgpu::TextureFormat::{Rgba8Unorm, Rgba16Float, Rgba32Float};

// ---------------------------------------------------------------------------
// 不用 GPU 的检查
// ---------------------------------------------------------------------------

/// 只声明格式的假环节，用来测串接检查；不会被记录。
struct FormatsOnly {
    name: &'static str,
    inputs: Vec<wgpu::TextureFormat>,
    output: wgpu::TextureFormat,
}

impl FormatsOnly {
    fn boxed(
        name: &'static str,
        inputs: &[wgpu::TextureFormat],
        output: wgpu::TextureFormat,
    ) -> Box<dyn Stage> {
        Box::new(Self {
            name,
            inputs: inputs.to_vec(),
            output,
        })
    }
}

impl Stage for FormatsOnly {
    fn name(&self) -> &'static str {
        self.name
    }

    fn input_formats(&self) -> &[wgpu::TextureFormat] {
        &self.inputs
    }

    fn output_format(&self) -> wgpu::TextureFormat {
        self.output
    }

    fn record(
        &mut self,
        _: Gpu<'_>,
        _: &RenderParams<'_>,
        _: &mut wgpu::CommandEncoder,
        _: &wgpu::Texture,
        _: &wgpu::Texture,
    ) {
        unreachable!("只测格式检查，不记录命令");
    }
}

#[test]
fn empty_pipeline_is_rejected() {
    assert_eq!(Pipeline::new(Vec::new()).err(), Some(ChainError::Empty));
}

#[test]
fn mismatched_formats_are_rejected() {
    let error = Pipeline::new(vec![
        FormatsOnly::boxed("a", &[Rgba16Float], Rgba16Float),
        FormatsOnly::boxed("b", &[Rgba16Float], Rgba8Unorm),
        FormatsOnly::boxed("c", &[Rgba16Float, Rgba32Float], Rgba8Unorm),
    ])
    .err()
    .expect("b 输出 8 位，c 不接受");
    assert_eq!(
        error,
        ChainError::FormatMismatch {
            from: "b",
            output: Rgba8Unorm,
            to: "c",
            accepts: vec![Rgba16Float, Rgba32Float],
        }
    );
    let message = error.to_string();
    assert!(message.contains('b') && message.contains('c'), "{message}");
}

#[test]
fn matching_chain_reports_its_ends() {
    let pipeline = Pipeline::new(vec![
        FormatsOnly::boxed("a", &[Rgba16Float, Rgba32Float], Rgba32Float),
        FormatsOnly::boxed("b", &[Rgba32Float], Rgba16Float),
        FormatsOnly::boxed("c", &[Rgba16Float], Rgba8Unorm),
    ])
    .unwrap();
    assert_eq!(pipeline.input_formats(), &[Rgba16Float, Rgba32Float]);
    assert_eq!(pipeline.output_format(), Rgba8Unorm);
}

#[test]
fn unscaled_geometry_uses_one_size() {
    let size = Size::new(3, 2);
    assert_eq!(
        RenderGeometry::unscaled(size),
        RenderGeometry { source: size, size }
    );
    assert_eq!(size.pixels(), 6);
    assert_eq!(
        Size::new(u32::MAX, u32::MAX).pixels(),
        u64::from(u32::MAX).pow(2)
    );
}

// ---------------------------------------------------------------------------
// 在 GPU 上跑
// ---------------------------------------------------------------------------

/// 测试专用的环节：把 rgba16float 乘 2 写进 rgba32float（f16 的值乘 2 在 f32 里是精确的），
/// 同时记下每次收到的曝光参数和几何，检查参数确实传到了环节里。
/// 乘 2 是为了让输出和输入不同：流水线要是把原始输入错交给后一个环节，结果就对不上。
struct Double {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    seen: Arc<Mutex<Vec<(f64, RenderGeometry)>>>,
}

const DOUBLE_SHADER: &str = "
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba32float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    textureStore(dst, id.xy, 2.0 * textureLoad(src, id.xy, 0));
}
";

impl Double {
    fn new(device: &wgpu::Device, seen: Arc<Mutex<Vec<(f64, RenderGeometry)>>>) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test-double"),
            source: wgpu::ShaderSource::Wgsl(DOUBLE_SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("test-double"),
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
                        format: Rgba32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("test-double"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("test-double"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            pipeline,
            layout,
            seen,
        }
    }
}

impl Stage for Double {
    fn name(&self) -> &'static str {
        "test-double"
    }

    fn input_formats(&self) -> &[wgpu::TextureFormat] {
        &[Rgba16Float]
    }

    fn output_format(&self) -> wgpu::TextureFormat {
        Rgba32Float
    }

    fn record(
        &mut self,
        gpu: Gpu<'_>,
        params: &RenderParams<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    ) {
        self.seen
            .lock()
            .unwrap()
            .push((params.state.exposure.ev, params.geometry));
        assert_eq!(input.size(), output.size(), "测试环节不缩放");
        let input_view = input.create_view(&Default::default());
        let output_view = output.create_view(&Default::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("test-double"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&output_view),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(output.width().div_ceil(8), output.height().div_ceil(8), 1);
    }
}

fn test_gpu() -> Option<&'static TestGpu> {
    test_gpu::gpu()
}

fn handles(gpu: &TestGpu) -> Gpu<'_> {
    Gpu {
        device: &gpu.device,
        queue: &gpu.queue,
    }
}

/// 一张测试输入：宽高故意不是工作组 8 × 8 的整数倍；值是 [−1.25, 1.25] 里伪随机的有限 f16
/// （含负值和超过 1 的值，覆盖显示编码的裁剪）。
struct TestImage {
    size: Size,
    pixels: Vec<[u16; 4]>,
}

impl TestImage {
    fn new(size: Size) -> Self {
        let value = |i: usize, salt: usize| -> u16 {
            let magnitude = ((i * 7_919 + salt * 104_729) % 0x3d00) as u16;
            let sign = if (i + salt).is_multiple_of(5) {
                0x8000
            } else {
                0
            };
            sign | magnitude
        };
        let pixels = (0..size.pixels() as usize)
            .map(|i| [value(i, 1), value(i, 2), value(i, 3), 0x3c00])
            .collect();
        Self { size, pixels }
    }

    /// 原样上传成 rgba16float。
    fn upload(&self, gpu: &TestGpu) -> wgpu::Texture {
        let bytes = f16_bytes(&self.pixels);
        gpu.upload_texture(Rgba16Float, self.size.width, self.size.height, &bytes)
    }

    /// 在 CPU 上乘 2，上传成 rgba32float：[`Double`] 的输出应该和它逐位相同。
    fn upload_doubled(&self, gpu: &TestGpu) -> wgpu::Texture {
        let doubled: Vec<[f32; 4]> = self
            .pixels
            .iter()
            .map(|pixel| pixel.map(|bits| (2.0 * f16_to_f64(bits)) as f32))
            .collect();
        let bytes = f32_bytes(&doubled);
        gpu.upload_texture(Rgba32Float, self.size.width, self.size.height, &bytes)
    }
}

/// 直接调用显示编码，不经过流水线。
fn encode_directly(gpu: &TestGpu, order: ChannelOrder, input: &wgpu::Texture) -> Vec<[u8; 4]> {
    let encoder_stage = DisplayEncoder::new(&gpu.device, order);
    let output = DisplayEncoder::create_output(&gpu.device, input.width(), input.height());
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder_stage.encode(&gpu.device, &mut encoder, input, &output);
    gpu.submit_and_wait(encoder);
    gpu.read_rgba8(&output)
}

/// 经流水线渲染一帧，返回输出纹理。
fn record(
    gpu: &TestGpu,
    pipeline: &mut Pipeline,
    state: &EditState,
    geometry: RenderGeometry,
    input: &wgpu::Texture,
) -> wgpu::Texture {
    let params = RenderParams { state, geometry };
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let output = pipeline
        .record(handles(gpu), &params, &mut encoder, input)
        .clone();
    gpu.submit_and_wait(encoder);
    output
}

#[test]
fn display_encode_through_pipeline_matches_direct_call() {
    let Some(gpu) = test_gpu() else { return };
    let size = Size::new(67, 45);
    let input = TestImage::new(size).upload(gpu);
    for order in [ChannelOrder::Rgba, ChannelOrder::Bgra] {
        let mut pipeline =
            Pipeline::new(vec![Box::new(DisplayEncoder::new(&gpu.device, order))]).unwrap();
        assert_eq!(pipeline.input_formats(), &[Rgba16Float, Rgba32Float]);
        assert_eq!(pipeline.output_format(), Rgba8Unorm);

        let output = record(
            gpu,
            &mut pipeline,
            &EditState::default(),
            RenderGeometry::unscaled(size),
            &input,
        );
        assert_eq!((output.width(), output.height()), (size.width, size.height));
        assert_eq!(
            gpu.read_rgba8(&output),
            encode_directly(gpu, order, &input),
            "{order:?}：经流水线和直接调用的结果应该逐位相同"
        );
    }
}

#[test]
fn chain_passes_textures_and_params_through() {
    let Some(gpu) = test_gpu() else { return };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut pipeline = Pipeline::new(vec![
        Box::new(Double::new(&gpu.device, seen.clone())),
        Box::new(DisplayEncoder::new(&gpu.device, ChannelOrder::Bgra)),
    ])
    .unwrap();
    assert_eq!(pipeline.input_formats(), &[Rgba16Float]);

    let size = Size::new(33, 70);
    let image = TestImage::new(size);
    let state = EditState {
        exposure: Exposure { ev: 0.75 },
    };
    // 输入就是渲染尺寸；source 写得不同，只为确认几何原样传到环节里。
    let geometry = RenderGeometry {
        source: Size::new(330, 700),
        size,
    };
    let output = record(gpu, &mut pipeline, &state, geometry, &image.upload(gpu));

    // 中间的 rgba32float 纹理是输入的精确 2 倍，所以和直接编码“CPU 上乘 2 的输入”逐位相同。
    assert_eq!(
        gpu.read_rgba8(&output),
        encode_directly(gpu, ChannelOrder::Bgra, &image.upload_doubled(gpu))
    );
    assert_eq!(*seen.lock().unwrap(), vec![(0.75, geometry)]);
}

#[test]
fn outputs_are_reused_until_the_size_changes() {
    let Some(gpu) = test_gpu() else { return };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut pipeline = Pipeline::new(vec![
        Box::new(Double::new(&gpu.device, seen.clone())),
        Box::new(DisplayEncoder::new(&gpu.device, ChannelOrder::Rgba)),
    ])
    .unwrap();
    let state = EditState::default();

    let small = Size::new(16, 9);
    let small_input = TestImage::new(small).upload(gpu);
    let first = record(
        gpu,
        &mut pipeline,
        &state,
        RenderGeometry::unscaled(small),
        &small_input,
    );
    let again = record(
        gpu,
        &mut pipeline,
        &state,
        RenderGeometry::unscaled(small),
        &small_input,
    );
    assert_eq!(first, again, "尺寸没变，输出纹理应该复用");

    let large = Size::new(40, 24);
    let large_image = TestImage::new(large);
    let resized = record(
        gpu,
        &mut pipeline,
        &state,
        RenderGeometry::unscaled(large),
        &large_image.upload(gpu),
    );
    assert_ne!(first, resized, "尺寸变了，输出纹理应该重建");
    assert_eq!((resized.width(), resized.height()), (40, 24));
    assert_eq!(
        gpu.read_rgba8(&resized),
        encode_directly(gpu, ChannelOrder::Rgba, &large_image.upload_doubled(gpu))
    );
    assert_eq!(seen.lock().unwrap().len(), 3);
}
