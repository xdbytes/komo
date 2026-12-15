//! 双平面 YUV 视频输入转换（规格 `docs/specs/input-transform.md` v9 第 8 节）。
//!
//! 面向 10-bit（`R16Uint` + `Rg16Uint`，MSB 对齐，对应 iOS `420YpCbCr10BiPlanarVideoRange`）与
//! 8-bit（`R8Uint` + `Rg8Uint`）双平面视频帧，全端统一 WebGPU 核心纹理格式（零可选扩展依赖）：
//! 单遍 Compute Pass 内完成 4:2:0 左对齐色度上采样 → NCL YCbCr→RGB → 解析逆传递函数
//! （Apple Log / Apple Log 2 / HLG / sRGB，保留 > 1.0 线性高光）→ 精确面积平均 →
//! 线性 Rec.2020 工作空间（`rgba32float`）。

use std::borrow::Cow;

use wgpu::util::DeviceExt;

use super::gpu::{OUTPUT_FORMAT, WORKGROUP_SIZE};
use super::reference::{
    self, D65, DISPLAY_P3_PRIMARIES, Mat3, REC2020_PRIMARIES, SRGB_PRIMARIES, mat_inv, mat_mul,
    mat_vec, rgb_to_xyz,
};
use crate::pipeline::{Gpu, Size};

/// Apple Log 2 白皮书官方 Apple Wide Gamut 原色 CIE 1931 (x, y)（配 D65 白点）。
pub const APPLE_WIDE_GAMUT_PRIMARIES: [[f64; 2]; 3] =
    [[0.725, 0.301], [0.221, 0.814], [0.068, -0.076]];

// Apple Log / Apple Log 2 白皮书常数（规格 8.3.1）。
pub const ALOG_R0: f64 = -0.05641088;
pub const ALOG_RT: f64 = 0.01;
pub const ALOG_C: f64 = 47.28711236;
pub const ALOG_BETA: f64 = 0.00964052;
pub const ALOG_GAMMA: f64 = 0.08550479;
pub const ALOG_DELTA: f64 = 0.69336945;
/// `Pt = c * (Rt - R0)^2`。
pub const ALOG_PT: f64 = ALOG_C * (ALOG_RT - ALOG_R0) * (ALOG_RT - ALOG_R0);

// ITU-R BT.2100-2 Table 5 HLG 逆 OETF 常数（规格 8.3.2）。
pub const HLG_A: f64 = 0.17883277;
pub const HLG_B: f64 = 0.28466892;
pub const HLG_C: f64 = 0.55991073;
/// HLG 非线性信号上限：覆盖 10-bit Video Range 全部超白码值（941..=1019，最高至 1023 ≈ 1.09475），
/// 防止色度上采样越界导致 `exp()` 指数爆炸，同时无损保留合法超白高光（`E(1.0) = 1.0`、`E(1.095) ≈ 1.684`）。
pub const HLG_MAX_SIGNAL: f64 = 1.095;

/// 双平面 10-bit YUV 亮度平面格式（MSB 对齐存于高 10 位，右移 6 得 `0..=1023`）。
pub const YUV10_Y_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Uint;
/// 双平面 10-bit YUV 色度平面格式（MSB 对齐存于高 10 位，右移 6 得 `0..=1023`）。
pub const YUV10_UV_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Uint;
/// 双平面 8-bit YUV 亮度平面格式。
pub const YUV8_Y_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Uint;
/// 双平面 8-bit YUV 色度平面格式。
pub const YUV8_UV_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Uint;

const SHADER_SOURCE: &str = include_str!("input_transform_yuv.wgsl");

/// 视频非线性传递函数（规格 8.3）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoTransfer {
    /// Apple Log / Apple Log 2 共享曲线（18% 灰 = `0.18`，保留 > 1.0 高光与负趾部）。
    AppleLog,
    /// ITU-R BT.2100-2 Table 5 纯逆 OETF（归一化场景光，100% = `1.0`，保留 10-bit Video Range 超白高光至 ~`1.68`）。
    Hlg,
    /// IEC 61966-2-1 sRGB / Display P3 曲线（8-bit 视频回退路径）。
    Srgb,
}

/// 视频源原色空间（均为 D65 白点，规格 8.4）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoPrimaries {
    /// ITU-R BT.2020（Apple Log、HLG，到工作空间 Rec.2020 为单位阵）。
    Rec2020,
    /// Apple Wide Gamut（Apple Log 2 专属宽色域原色）。
    AppleWideGamut,
    /// Display P3（SMPTE EG 432-1）。
    DisplayP3,
    /// BT.709 / sRGB。
    Bt709,
}

impl VideoPrimaries {
    pub fn primaries(self) -> [[f64; 2]; 3] {
        match self {
            Self::Rec2020 => REC2020_PRIMARIES,
            Self::AppleWideGamut => APPLE_WIDE_GAMUT_PRIMARIES,
            Self::DisplayP3 => DISPLAY_P3_PRIMARIES,
            Self::Bt709 => SRGB_PRIMARIES,
        }
    }
}

/// YCbCr 码值打包与范围规格（规格 8.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum YuvEncoding {
    /// 10-bit Video Range（Y: `[64, 940]`, CbCr: `[64, 960]`；纹理为 MSB 对齐 `R16Uint`/`Rg16Uint`）。
    TenBitVideoRange,
    /// 8-bit Video Range（Y: `[16, 235]`, CbCr: `[16, 240]`；纹理为 `R8Uint`/`Rg8Uint`）。
    EightBitVideoRange,
    /// 8-bit Full Range（Y: `[0, 255]`, CbCr: `[0, 255]` 中心 `128`；纹理为 `R8Uint`/`Rg8Uint`）。
    EightBitFullRange,
}

impl YuvEncoding {
    pub fn expected_formats(self) -> (wgpu::TextureFormat, wgpu::TextureFormat) {
        match self {
            Self::TenBitVideoRange => (YUV10_Y_FORMAT, YUV10_UV_FORMAT),
            Self::EightBitVideoRange | Self::EightBitFullRange => (YUV8_Y_FORMAT, YUV8_UV_FORMAT),
        }
    }

    pub fn shift_bits(self) -> u32 {
        match self {
            Self::TenBitVideoRange => 6,
            Self::EightBitVideoRange | Self::EightBitFullRange => 0,
        }
    }

    /// `(y_offset, 1/y_range, c_offset, 1/c_range)`。
    pub fn range_params(self) -> [f64; 4] {
        match self {
            Self::TenBitVideoRange => [64.0, 1.0 / 876.0, 512.0, 1.0 / 896.0],
            Self::EightBitVideoRange => [16.0, 1.0 / 219.0, 128.0, 1.0 / 224.0],
            Self::EightBitFullRange => [0.0, 1.0 / 255.0, 128.0, 1.0 / 255.0],
        }
    }
}

/// YCbCr ↔ R'G'B' 非恒定亮度（NCL）矩阵标准（规格 8.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum YuvMatrix {
    /// ITU-R BT.2020 NCL（`Kr = 0.2627, Kb = 0.0593`；Apple Log、Apple Log 2、HLG）。
    Bt2020,
    /// ITU-R BT.709（`Kr = 0.2126, Kb = 0.0722`；Display P3 与 SDR 视频）。
    Bt709,
}

impl YuvMatrix {
    /// 返回 `(r_cr, g_cb, g_cr, b_cb)`。
    pub fn coefficients(self) -> [f64; 4] {
        let (kr, kb) = match self {
            Self::Bt2020 => (0.2627, 0.0593),
            Self::Bt709 => (0.2126, 0.0722),
        };
        let kg = 1.0 - kr - kb;
        [
            2.0 * (1.0 - kr),
            -2.0 * kb * (1.0 - kb) / kg,
            -2.0 * kr * (1.0 - kr) / kg,
            2.0 * (1.0 - kb),
        ]
    }
}

/// 双平面 YUV 视频帧的完整色彩与编码说明。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VideoInputSpec {
    pub transfer: VideoTransfer,
    pub primaries: VideoPrimaries,
    pub yuv: YuvEncoding,
    pub matrix: YuvMatrix,
}

impl VideoInputSpec {
    /// iPhone 15 Pro+ Apple Log（10-bit Video Range BT.2020）。
    pub const APPLE_LOG: Self = Self {
        transfer: VideoTransfer::AppleLog,
        primaries: VideoPrimaries::Rec2020,
        yuv: YuvEncoding::TenBitVideoRange,
        matrix: YuvMatrix::Bt2020,
    };

    /// iPhone 17 Pro+ Apple Log 2（10-bit Video Range BT.2020 容器 + Apple Wide Gamut 原色）。
    pub const APPLE_LOG_2: Self = Self {
        transfer: VideoTransfer::AppleLog,
        primaries: VideoPrimaries::AppleWideGamut,
        yuv: YuvEncoding::TenBitVideoRange,
        matrix: YuvMatrix::Bt2020,
    };

    /// 非 Pro iPhone（如 iPhone Air / 标准版）10-bit HLG（BT.2020 Video Range）。
    pub const HLG_BT2020: Self = Self {
        transfer: VideoTransfer::Hlg,
        primaries: VideoPrimaries::Rec2020,
        yuv: YuvEncoding::TenBitVideoRange,
        matrix: YuvMatrix::Bt2020,
    };

    /// 8-bit Display P3（Video Range，BT.709 矩阵）。
    pub const P3_8BIT_VIDEO: Self = Self {
        transfer: VideoTransfer::Srgb,
        primaries: VideoPrimaries::DisplayP3,
        yuv: YuvEncoding::EightBitVideoRange,
        matrix: YuvMatrix::Bt709,
    };

    /// 8-bit Display P3（Full Range，BT.709 矩阵）。
    pub const P3_8BIT_FULL: Self = Self {
        transfer: VideoTransfer::Srgb,
        primaries: VideoPrimaries::DisplayP3,
        yuv: YuvEncoding::EightBitFullRange,
        matrix: YuvMatrix::Bt709,
    };

    /// 规格 8.4：源原色线性 RGB → 工作空间线性 Rec.2020（D65）的 3×3 矩阵。
    pub fn to_working_space_matrix(self) -> Mat3 {
        if self.primaries == VideoPrimaries::Rec2020 {
            return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        }
        mat_mul(
            &mat_inv(&rgb_to_xyz(REC2020_PRIMARIES, D65)),
            &rgb_to_xyz(self.primaries.primaries(), D65),
        )
    }
}

// ---------------------------------------------------------------------------
// f64 CPU 参考实现（规格第 8 节的可执行版本）
// ---------------------------------------------------------------------------

/// 规格 8.3.1：Apple Log / Apple Log 2 逆传递函数（f64 参考）。
pub fn apple_log_to_linear_f64(p: f64) -> f64 {
    if p >= ALOG_PT {
        let clamped = p.min(1.25);
        ((clamped - ALOG_DELTA) / ALOG_GAMMA).exp2() - ALOG_BETA
    } else if p >= 0.0 {
        (p / ALOG_C).sqrt() + ALOG_R0
    } else {
        ALOG_R0
    }
}

/// 规格 8.3.2：ITU-R BT.2100-2 Table 5 纯逆 OETF（f64 参考，保留 `1.0..=1.095` 超白高光）。
///
/// 不叠加 BT.2408 广电参考白 3.774× 增益：消费级 HLG 相机（如 iPhone `HLG_BT2020`）以
/// BT.2100 归一化 `[0, 1]` 域曝光（兼顾 SDR 向后兼容，18% 灰位于 ~67.2% 信号，100% 标称白
/// 为 `1.0`），并利用 Video Range 超白码值 `941..=1019` 承载延伸高光。
pub fn hlg_to_linear_f64(p: f64) -> f64 {
    let e = p.clamp(0.0, HLG_MAX_SIGNAL);
    if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - HLG_C) / HLG_A).exp() + HLG_B) / 12.0
    }
}

/// 规格 8.3.3：IEC 61966-2-1 sRGB 逆传递函数（f64 参考）。
pub fn srgb_to_linear_f64(p: f64) -> f64 {
    let c = p.max(0.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// 规格 8.3：按传递函数将非线性单通道编码值转为场景线性值。
pub fn video_transfer_to_linear_f64(transfer: VideoTransfer, p: f64) -> f64 {
    match transfer {
        VideoTransfer::AppleLog => apple_log_to_linear_f64(p),
        VideoTransfer::Hlg => hlg_to_linear_f64(p),
        VideoTransfer::Srgb => srgb_to_linear_f64(p),
    }
}

/// 规格 8.1–8.4：整幅双平面 YUV 帧的 f64 参考转换（输出工作空间线性 Rec.2020）。
///
/// `y_codes` 为去位移后的码值（10-bit 为 `0..=1023`，8-bit 为 `0..=255`），行优先；
/// `uv_codes` 为半分辨率（或任意色度尺寸）的 `[cb, cr]` 码值，行优先。
#[allow(clippy::too_many_arguments)]
pub fn transform_yuv_image_f64(
    y_codes: &[u16],
    y_size: Size,
    uv_codes: &[[u16; 2]],
    uv_size: Size,
    out_size: Size,
    spec: VideoInputSpec,
    exposure_ev: f64,
) -> Vec<[f64; 3]> {
    assert_eq!(y_codes.len(), y_size.pixels() as usize);
    assert_eq!(uv_codes.len(), uv_size.pixels() as usize);
    let range = spec.yuv.range_params();
    let coeff = spec.matrix.coefficients();
    let scale = if exposure_ev.is_finite() && exposure_ev != 0.0 {
        exposure_ev.clamp(-20.0, 20.0).exp2()
    } else {
        1.0
    };
    let mut matrix = spec.to_working_space_matrix();
    for row in &mut matrix {
        for v in row {
            *v *= scale;
        }
    }

    let load_lin = |i: u32, j: u32| -> [f64; 3] {
        let y_c = f64::from(y_codes[(j * y_size.width + i) as usize]);
        // 规格 8.1：左对齐（H.273 chroma_sample_loc_type 0），水平与亮度共位、垂直居中。
        let u = f64::from(i) * f64::from(uv_size.width) / f64::from(y_size.width);
        let v = (f64::from(j) + 0.5) * f64::from(uv_size.height) / f64::from(y_size.height) - 0.5;
        let x0 = u.floor() as i64;
        let y0 = v.floor() as i64;
        let fx = u - x0 as f64;
        let fy = v - y0 as f64;
        let mx = uv_size.width as i64 - 1;
        let my = uv_size.height as i64 - 1;
        let at_uv = |cx: i64, cy: i64| -> [f64; 2] {
            let px = cx.clamp(0, mx) as u32;
            let py = cy.clamp(0, my) as u32;
            let pair = uv_codes[(py * uv_size.width + px) as usize];
            [f64::from(pair[0]), f64::from(pair[1])]
        };
        let p00 = at_uv(x0, y0);
        let p10 = at_uv(x0 + 1, y0);
        let p01 = at_uv(x0, y0 + 1);
        let p11 = at_uv(x0 + 1, y0 + 1);
        let cb_c = (p00[0] * (1.0 - fx) + p10[0] * fx) * (1.0 - fy)
            + (p01[0] * (1.0 - fx) + p11[0] * fx) * fy;
        let cr_c = (p00[1] * (1.0 - fx) + p10[1] * fx) * (1.0 - fy)
            + (p01[1] * (1.0 - fx) + p11[1] * fx) * fy;

        let yn = (y_c - range[0]) * range[1];
        let cbn = (cb_c - range[2]) * range[3];
        let crn = (cr_c - range[2]) * range[3];
        let rgb = [
            yn + coeff[0] * crn,
            yn + coeff[1] * cbn + coeff[2] * crn,
            yn + coeff[3] * cbn,
        ];
        rgb.map(|ch| video_transfer_to_linear_f64(spec.transfer, ch))
    };

    let mut linear_src = Vec::with_capacity(y_size.pixels() as usize);
    for j in 0..y_size.height {
        for i in 0..y_size.width {
            linear_src.push(load_lin(i, j));
        }
    }

    let mut out = Vec::with_capacity(out_size.pixels() as usize);
    for oy in 0..out_size.height {
        for ox in 0..out_size.width {
            let avg = reference::area_average(&linear_src, y_size, out_size, ox, oy);
            out.push(mat_vec(&matrix, avg));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// GPU 实现（全端统一 WGSL，支持单次提交内多次不同参数调用）
// ---------------------------------------------------------------------------

/// 双平面 YUV 视频输入转换 GPU 管线。
pub struct YuvInputTransform {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl YuvInputTransform {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("input-transform-yuv"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(SHADER_SOURCE)),
        });
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("input-transform-yuv"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: compute,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: compute,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: OUTPUT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: compute,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("input-transform-yuv"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("input-transform-yuv"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("transform"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline, layout }
    }

    /// 分配与 `InputTransform` 一致的输出纹理（`rgba32float` 工作空间线性 Rec.2020）。
    pub fn create_output(device: &wgpu::Device, size: Size) -> wgpu::Texture {
        super::gpu::InputTransform::create_output(device, size)
    }

    /// 整幅双平面 YUV 转换（输出按 `output` 尺寸精确面积平均缩小，支持同一 `CommandEncoder` 内连续多次调用）。
    #[allow(clippy::too_many_arguments)]
    pub fn transform(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        y_tex: &wgpu::Texture,
        uv_tex: &wgpu::Texture,
        output: &wgpu::Texture,
        spec: VideoInputSpec,
        exposure_ev: f64,
    ) {
        self.record_inner(
            gpu,
            encoder,
            y_tex,
            uv_tex,
            output,
            spec,
            exposure_ev,
            [0, 0],
            Size::new(0, 0),
        );
    }

    /// 按图块区域做双平面 YUV 转换（用于 4K `1024×1024` 分块视频冲印，与整幅渲染逐像素等价）。
    #[allow(clippy::too_many_arguments)]
    pub fn transform_region(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        y_tex: &wgpu::Texture,
        uv_tex: &wgpu::Texture,
        output: &wgpu::Texture,
        spec: VideoInputSpec,
        exposure_ev: f64,
        full_size: Size,
        tile_origin: [u32; 2],
    ) {
        assert!(
            tile_origin[0] + output.width() <= full_size.width
                && tile_origin[1] + output.height() <= full_size.height,
            "YUV 输入图块 {:?}+{}×{} 超出整幅 {}×{}",
            tile_origin,
            output.width(),
            output.height(),
            full_size.width,
            full_size.height
        );
        self.record_inner(
            gpu,
            encoder,
            y_tex,
            uv_tex,
            output,
            spec,
            exposure_ev,
            tile_origin,
            full_size,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn record_inner(
        &self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        y_tex: &wgpu::Texture,
        uv_tex: &wgpu::Texture,
        output: &wgpu::Texture,
        spec: VideoInputSpec,
        exposure_ev: f64,
        tile_origin: [u32; 2],
        full_size: Size,
    ) {
        let (exp_y, exp_uv) = spec.yuv.expected_formats();
        assert_eq!(y_tex.format(), exp_y, "YUV 亮度平面格式与 spec 不匹配");
        assert_eq!(uv_tex.format(), exp_uv, "YUV 色度平面格式与 spec 不匹配");
        assert_eq!(
            output.format(),
            OUTPUT_FORMAT,
            "YUV 输出纹理格式须为 rgba32float"
        );

        let params_buf = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("input-transform-yuv-params"),
                contents: &yuv_params_bytes(spec, exposure_ev, tile_origin, full_size),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let y_view = y_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let uv_view = uv_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let out_view = output.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("input-transform-yuv"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&y_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&uv_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&out_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: params_buf.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("input-transform-yuv"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups(
            output.width().div_ceil(WORKGROUP_SIZE),
            output.height().div_ceil(WORKGROUP_SIZE),
            1,
        );
    }
}

fn yuv_params_bytes(
    spec: VideoInputSpec,
    exposure_ev: f64,
    tile_origin: [u32; 2],
    full_size: Size,
) -> Vec<u8> {
    let scale = if exposure_ev.is_finite() && exposure_ev != 0.0 {
        exposure_ev.clamp(-20.0, 20.0).exp2()
    } else {
        1.0
    };
    let matrix = spec.to_working_space_matrix();
    let mut bytes = Vec::with_capacity(112);
    for row in &matrix {
        for v in [
            (row[0] * scale) as f32,
            (row[1] * scale) as f32,
            (row[2] * scale) as f32,
            0.0f32,
        ] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    for v in spec.yuv.range_params() {
        bytes.extend_from_slice(&(v as f32).to_le_bytes());
    }
    for v in spec.matrix.coefficients() {
        bytes.extend_from_slice(&(v as f32).to_le_bytes());
    }
    let transfer_mode = match spec.transfer {
        VideoTransfer::AppleLog => 0u32,
        VideoTransfer::Hlg => 1u32,
        VideoTransfer::Srgb => 2u32,
    };
    for u in [spec.yuv.shift_bits(), transfer_mode, 0u32, 0u32] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    for u in [
        tile_origin[0],
        tile_origin[1],
        full_size.width,
        full_size.height,
    ] {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    debug_assert_eq!(bytes.len(), 112);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::gpu::{self as test_gpu, TestGpu};

    fn upload_r16(gpu: &TestGpu, size: Size, codes: &[u16], shift: u32) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-y10"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: YUV10_Y_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<u8> = codes
            .iter()
            .flat_map(|&c| (c << shift).to_le_bytes())
            .collect();
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 2),
                rows_per_image: Some(size.height),
            },
            wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
        );
        tex
    }

    fn upload_rg16(gpu: &TestGpu, size: Size, codes: &[[u16; 2]], shift: u32) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-uv10"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: YUV10_UV_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<u8> = codes
            .iter()
            .flat_map(|&[cb, cr]| [(cb << shift), (cr << shift)])
            .flat_map(u16::to_le_bytes)
            .collect();
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 4),
                rows_per_image: Some(size.height),
            },
            wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
        );
        tex
    }

    fn upload_r8(gpu: &TestGpu, size: Size, codes: &[u16]) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-y8"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: YUV8_Y_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<u8> = codes.iter().map(|&c| c as u8).collect();
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width),
                rows_per_image: Some(size.height),
            },
            wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
        );
        tex
    }

    fn upload_rg8(gpu: &TestGpu, size: Size, codes: &[[u16; 2]]) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test-uv8"),
            size: wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: YUV8_UV_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<u8> = codes
            .iter()
            .flat_map(|&[cb, cr]| [cb as u8, cr as u8])
            .collect();
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.width * 2),
                rows_per_image: Some(size.height),
            },
            wgpu::Extent3d {
                width: size.width,
                height: size.height,
                depth_or_array_layers: 1,
            },
        );
        tex
    }

    #[test]
    fn chroma_is_left_sited_horizontally_and_centered_vertically() {
        // 规格 8.1：色度第 k 列与亮度第 2k 列共位。Cr 在第 2 列起抬高 100 码，
        // 亮度第 0、2 列取到原 Cr，第 4–7 列取到抬高后的 Cr，第 3 列恰为两者中点。
        let spec = VideoInputSpec {
            transfer: VideoTransfer::Srgb,
            primaries: VideoPrimaries::Rec2020,
            yuv: YuvEncoding::TenBitVideoRange,
            matrix: YuvMatrix::Bt709,
        };
        let y_size = Size::new(8, 2);
        let uv_size = Size::new(4, 1);
        let y_codes = vec![502u16; y_size.pixels() as usize];
        let uv_codes = vec![[512u16, 512], [512, 512], [512, 612], [512, 612]];
        let out = transform_yuv_image_f64(&y_codes, y_size, &uv_codes, uv_size, y_size, spec, 0.0);
        let r_cr = YuvMatrix::Bt709.coefficients()[0];
        let red =
            |cr_offset: f64| srgb_to_linear_f64((502.0 - 64.0) / 876.0 + r_cr * cr_offset / 896.0);
        for row in 0..2 {
            let at = |x: usize| out[row * 8 + x][0];
            assert!((at(0) - red(0.0)).abs() < 1e-12);
            assert!(
                (at(2) - red(0.0)).abs() < 1e-12,
                "第 2 列应与色度第 1 列共位"
            );
            assert!((at(3) - red(50.0)).abs() < 1e-12, "第 3 列应为两列色度中点");
            for x in 4..8 {
                assert!(
                    (at(x) - red(100.0)).abs() < 1e-12,
                    "第 {x} 列应取抬高后的 Cr"
                );
            }
        }
    }

    #[test]
    fn apple_log_and_hlg_anchor_constants_are_exact() {
        // 1. Apple Log 18% 灰精确往返：P(0.18) ≈ 0.48827 → 0.18
        let p_gray = ALOG_GAMMA * (0.18 + ALOG_BETA).log2() + ALOG_DELTA;
        let r_gray = apple_log_to_linear_f64(p_gray);
        assert!(
            (r_gray - 0.18).abs() < 1e-12,
            "Apple Log 18% 灰往返误差过大：{r_gray}"
        );

        // 2. Apple Log 满码 1.0 保留 ~1200% 高光反射率；趾部连接点 Rt=0.01 连续
        let r_max = apple_log_to_linear_f64(1.0);
        assert!(
            (r_max - 12.0).abs() < 0.02,
            "Apple Log 1.0 高光反射率异常：{r_max}"
        );
        let r_pt_hi = apple_log_to_linear_f64(ALOG_PT);
        let r_pt_lo = apple_log_to_linear_f64(ALOG_PT - 1e-12);
        assert!((r_pt_hi - ALOG_RT).abs() < 1e-6 && (r_pt_lo - ALOG_RT).abs() < 1e-6);

        // 3. HLG 纯逆 OETF（BT.2100 Table 5）：0→0，0.5 连续等于 1/12，~0.67236→0.18，
        //    0.75→~0.26496，1.0→1.0，且保留 10-bit Video Range 超白 941..=1019（> 1.0）
        assert_eq!(hlg_to_linear_f64(-0.1), 0.0);
        assert_eq!(hlg_to_linear_f64(0.0), 0.0);
        let hlg_half_lo = hlg_to_linear_f64(0.5);
        let hlg_half_hi = hlg_to_linear_f64(0.5 + 1e-12);
        assert!((hlg_half_lo - 1.0 / 12.0).abs() < 1e-12);
        assert!((hlg_half_hi - 1.0 / 12.0).abs() < 1e-9);
        assert!((hlg_to_linear_f64(0.672358) - 0.18).abs() < 1e-5);
        assert!((hlg_to_linear_f64(0.75) - 0.26496256).abs() < 1e-6);
        assert!((hlg_to_linear_f64(1.0) - 1.0).abs() < 1e-6);
        let super_white_1019 = hlg_to_linear_f64((1019.0 - 64.0) / 876.0);
        assert!(
            super_white_1019 > 1.63 && super_white_1019 < 1.66,
            "HLG 10-bit 超白 1019 线性值异常：{super_white_1019}"
        );
        let super_white_max = hlg_to_linear_f64(HLG_MAX_SIGNAL);
        assert!(
            super_white_max > super_white_1019 && super_white_max < 1.70,
            "HLG 上限线性值异常：{super_white_max}"
        );
        assert_eq!(hlg_to_linear_f64(1.5), super_white_max);
        // 核对 WGSL 中的 ALOG_PT 常量精度
        assert!((ALOG_PT - 0.20855531595464202).abs() < 1e-12);

        // 4. Apple Wide Gamut → Rec.2020 保持 D65 白色恒等 [1, 1, 1] → [1, 1, 1]
        let m = VideoInputSpec::APPLE_LOG_2.to_working_space_matrix();
        let white = mat_vec(&m, [1.0, 1.0, 1.0]);
        for k in 0..3 {
            assert!(
                (white[k] - 1.0).abs() < 1e-12,
                "Apple Wide Gamut 白点未保持恒等：{white:?}"
            );
        }
    }

    #[test]
    fn gpu_yuv_matches_f64_reference_across_specs_and_tiles() {
        let Some(gpu) = test_gpu::gpu() else { return };
        let y_size = Size::new(96, 64);
        let uv_size = Size::new(48, 32);
        let out_size = Size::new(53, 37);

        let yuv_xform = YuvInputTransform::new(&gpu.device);
        let specs = [
            ("AppleLog", VideoInputSpec::APPLE_LOG, 1.5e-4_f64),
            ("AppleLog2", VideoInputSpec::APPLE_LOG_2, 1.5e-4_f64),
            ("HLG", VideoInputSpec::HLG_BT2020, 5e-5_f64),
            ("P3_8v", VideoInputSpec::P3_8BIT_VIDEO, 2e-5_f64),
            ("P3_8f", VideoInputSpec::P3_8BIT_FULL, 2e-5_f64),
        ];

        for (label, spec, max_rel_or_abs) in specs {
            let is_10bit = matches!(spec.yuv, YuvEncoding::TenBitVideoRange);
            let mut y_codes = Vec::with_capacity(y_size.pixels() as usize);
            for j in 0..y_size.height {
                for i in 0..y_size.width {
                    // 覆盖暗部、中灰到高光与超白（10-bit 覆盖 50..=1019，含略低于黑电平与全部合法超白 941..=1019）
                    let code = if is_10bit {
                        (50 + ((i * 11 + j * 17) % 970)) as u16
                    } else {
                        (12 + ((i * 7 + j * 13) % 235)) as u16
                    };
                    y_codes.push(code);
                }
            }
            let mut uv_codes = Vec::with_capacity(uv_size.pixels() as usize);
            for j in 0..uv_size.height {
                for i in 0..uv_size.width {
                    let (cb, cr) = if is_10bit {
                        (
                            (320 + ((i * 19 + j * 13) % 384)) as u16,
                            (320 + ((i * 23 + j * 7) % 384)) as u16,
                        )
                    } else {
                        (
                            (72 + ((i * 11 + j * 5) % 112)) as u16,
                            (72 + ((i * 7 + j * 13) % 112)) as u16,
                        )
                    };
                    uv_codes.push([cb, cr]);
                }
            }

            let (y_tex, uv_tex) = if is_10bit {
                (
                    upload_r16(gpu, y_size, &y_codes, 6),
                    upload_rg16(gpu, uv_size, &uv_codes, 6),
                )
            } else {
                (
                    upload_r8(gpu, y_size, &y_codes),
                    upload_rg8(gpu, uv_size, &uv_codes),
                )
            };

            let out_tex = YuvInputTransform::create_output(&gpu.device, out_size);
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            yuv_xform.transform(
                Gpu {
                    device: &gpu.device,
                    queue: &gpu.queue,
                },
                &mut enc,
                &y_tex,
                &uv_tex,
                &out_tex,
                spec,
                0.0,
            );
            gpu.submit_and_wait(enc);
            let actual = gpu.read_rgba32f(&out_tex);
            let expected =
                transform_yuv_image_f64(&y_codes, y_size, &uv_codes, uv_size, out_size, spec, 0.0);

            let mut worst = 0.0_f64;
            for (idx, (a, e)) in actual.iter().zip(&expected).enumerate() {
                assert_eq!(a[3], 1.0);
                for k in 0..3 {
                    let scale = e[k].abs().max(1.0);
                    let err = (f64::from(a[k]) - e[k]).abs() / scale;
                    worst = worst.max(err);
                    assert!(
                        err <= max_rel_or_abs,
                        "YUV {label} 像素 {idx} ch={k}: gpu={} ref={} rel_err={err:e} > {max_rel_or_abs:e}",
                        a[k],
                        e[k]
                    );
                }
            }
            eprintln!(
                "YUV 输入转换 {label}（{}）：最大归一化误差 {worst:.3e}（阈值 {max_rel_or_abs:.3e}）",
                gpu.info.name
            );

            // 验证单次 CommandEncoder 内分块 region 渲染与整幅渲染逐位一致。
            let origin = [17u32, 11u32];
            let tile_size = Size::new(23, 19);
            let tile_tex = YuvInputTransform::create_output(&gpu.device, tile_size);
            let mut enc2 = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            yuv_xform.transform_region(
                Gpu {
                    device: &gpu.device,
                    queue: &gpu.queue,
                },
                &mut enc2,
                &y_tex,
                &uv_tex,
                &tile_tex,
                spec,
                0.0,
                out_size,
                origin,
            );
            gpu.submit_and_wait(enc2);
            let tile_actual = gpu.read_rgba32f(&tile_tex);
            for ty in 0..tile_size.height {
                for tx in 0..tile_size.width {
                    let full_px =
                        actual[((origin[1] + ty) * out_size.width + (origin[0] + tx)) as usize];
                    let tile_px = tile_actual[(ty * tile_size.width + tx) as usize];
                    assert_eq!(
                        tile_px, full_px,
                        "YUV {label} 分块 ({tx},{ty}) 与整幅未逐位一致"
                    );
                }
            }
        }
    }
}
