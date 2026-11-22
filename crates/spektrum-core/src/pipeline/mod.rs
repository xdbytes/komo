//! 流水线：引擎的各个处理环节怎么串起来、之间传什么、参数怎么进来。
//!
//! - 环节实现 [`Stage`]：声明接受哪些输入纹理格式、输出什么格式；在 [`Stage::record`] 里
//!   把 GPU 命令记进调用方的 `CommandEncoder`——读一张输入纹理，写一张输出纹理。
//! - 参数：每次渲染的 [`RenderParams`] 带着整个 [`EditState`] 和渲染几何交给每个环节，
//!   环节只读编辑状态里属于自己的那一节，自己换算成 GPU 参数（写参数缓冲、需要时重建查找表）。
//!   这个换算属于该环节的规格。
//! - [`Pipeline`] 按顺序持有环节：创建时检查相邻环节的格式接得上；渲染时依次记录各环节，
//!   中间纹理由它持有、尺寸不变就复用，返回最后一个环节的输出。它只记录命令、不提交：
//!   什么时候提交、要不要拆开提交，由调用方（渲染调度 [`crate::schedule`]）决定。
//! - 渲染调度把输入转换单独跑、按渲染尺寸缓存它的输出，交给 Pipeline 的是输入转换后面的环节
//!   （曝光、显示编码……），所以 Pipeline 的输入通常已经是渲染尺寸。
//!
//! 约定和以后的扩展（按图块渲染）见 `docs/architecture.md` 第 3 节。

use std::fmt;

use crate::edit::EditState;

#[cfg(test)]
mod tests;

/// 引擎用的 GPU 句柄：外壳创建的设备和队列。
#[derive(Clone, Copy, Debug)]
pub struct Gpu<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
}

/// 像素尺寸。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// 像素数。
    pub const fn pixels(self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

/// 一次渲染的几何：照片多大，这次渲染多大。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderGeometry {
    /// 照片的全分辨率尺寸。流水线第一个环节（输入转换）读的就是这么大的图。
    pub source: Size,
    /// 这次渲染的尺寸：每个环节的输出都是这么大。拖动时先出低分辨率，就是 `size` 比 `source` 小
    /// （缩小在输入转换里做）；以后的空间效果按 `size / source` 把物理尺寸换算成像素。
    pub size: Size,
}

impl RenderGeometry {
    /// 按原尺寸渲染：`source` 和 `size` 相同。
    pub const fn unscaled(size: Size) -> Self {
        Self { source: size, size }
    }
}

/// 一次渲染交给每个环节的东西。
#[derive(Clone, Copy, Debug)]
pub struct RenderParams<'a> {
    /// 这次渲染用的编辑状态。
    pub state: &'a EditState,
    pub geometry: RenderGeometry,
}

/// 流水线的一个环节。每个环节都要照验证闭环写（规格、f64 参考、GPU 版本、逐级对比、金样图），
/// 实现在 `spektrum-core` 里只有一份，外壳不得自带副本。
pub trait Stage: Send {
    /// 环节名，用作纹理和命令的标签，也出现在出错信息里。
    fn name(&self) -> &'static str;

    /// 接受的输入纹理格式。
    fn input_formats(&self) -> &[wgpu::TextureFormat];

    /// 输出纹理的格式。
    fn output_format(&self) -> wgpu::TextureFormat;

    /// 把这一环节的 GPU 命令记进 `encoder`：读 `input`，写 `output`。
    ///
    /// - `output` 由 [`Pipeline`] 分配：格式是 [`Stage::output_format`]，尺寸是
    ///   `params.geometry.size`，用途至少有 `STORAGE_BINDING`、`TEXTURE_BINDING`、`COPY_SRC`。
    /// - `input` 的格式在 [`Stage::input_formats`] 里。输入转换读的是原图，`params.geometry.source`
    ///   那么大；其余环节的输入和输出一样大（`params.geometry.size`）。
    /// - 参数从 `params.state` 里自己那一节取。用 `queue.write_buffer` 写的参数在调用方提交时
    ///   才生效，所以同一个实例在一次提交里只能记录一次（见 [`Pipeline::record`]）。
    fn record(
        &mut self,
        gpu: Gpu<'_>,
        params: &RenderParams<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
        output: &wgpu::Texture,
    );
}

/// 按顺序串起来的环节，外加它们的输出纹理。
pub struct Pipeline {
    stages: Vec<Box<dyn Stage>>,
    /// 每个环节的输出纹理，下标和 `stages` 对应；尺寸变了才重建。
    outputs: Vec<Option<wgpu::Texture>>,
}

impl Pipeline {
    /// 用 `stages` 建一条流水线。没有环节，或者相邻环节的格式接不上时报错。
    pub fn new(stages: Vec<Box<dyn Stage>>) -> Result<Self, ChainError> {
        if stages.is_empty() {
            return Err(ChainError::Empty);
        }
        for pair in stages.windows(2) {
            check_link(pair[0].name(), pair[0].output_format(), pair[1].as_ref())?;
        }
        let outputs = stages.iter().map(|_| None).collect();
        Ok(Self { stages, outputs })
    }

    /// 流水线接受的输入格式（第一个环节的）。
    pub fn input_formats(&self) -> &[wgpu::TextureFormat] {
        self.stages[0].input_formats()
    }

    /// 流水线输出的格式（最后一个环节的）。
    pub fn output_format(&self) -> wgpu::TextureFormat {
        self.stages[self.stages.len() - 1].output_format()
    }

    /// 检查这条流水线能不能接在环节 `from`（输出 `output`）后面，规则和 [`Pipeline::new`] 一样。
    pub fn check_follows(
        &self,
        from: &'static str,
        output: wgpu::TextureFormat,
    ) -> Result<(), ChainError> {
        check_link(from, output, self.stages[0].as_ref())
    }

    /// 把整条流水线的命令记进 `encoder`，返回最后一个环节的输出纹理（下次调用前一直有效，
    /// 尺寸不变时下次还是同一张）。不提交。
    ///
    /// 同一个实例在一次提交里只能记录一次：环节用 `queue.write_buffer` 写的参数在提交时才生效，
    /// 记两次的话两次都会用后一次的参数。一次渲染一组变体（试条，UX-05）用几个实例。
    pub fn record(
        &mut self,
        gpu: Gpu<'_>,
        params: &RenderParams<'_>,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::Texture,
    ) -> &wgpu::Texture {
        let size = params.geometry.size;
        assert!(size.pixels() > 0, "渲染尺寸不能为 0：{size:?}");
        assert!(
            self.input_formats().contains(&input.format()),
            "流水线的第一个环节 {} 不接受输入格式 {:?}",
            self.stages[0].name(),
            input.format()
        );

        for (stage, output) in self.stages.iter().zip(&mut self.outputs) {
            let fits = output.as_ref().is_some_and(|texture| {
                (texture.width(), texture.height()) == (size.width, size.height)
            });
            if !fits {
                *output = Some(create_output(
                    gpu.device,
                    stage.name(),
                    stage.output_format(),
                    size,
                ));
            }
        }

        for (index, stage) in self.stages.iter_mut().enumerate() {
            let source = match index {
                0 => input,
                _ => self.outputs[index - 1]
                    .as_ref()
                    .expect("前一个环节的输出已经建好"),
            };
            let target = self.outputs[index].as_ref().expect("输出已经建好");
            stage.record(gpu, params, encoder, source, target);
        }

        self.outputs
            .last()
            .and_then(Option::as_ref)
            .expect("至少有一个环节")
    }
}

/// 环节 `from` 的输出（格式 `output`）能不能交给 `to`。
fn check_link(
    from: &'static str,
    output: wgpu::TextureFormat,
    to: &dyn Stage,
) -> Result<(), ChainError> {
    if to.input_formats().contains(&output) {
        Ok(())
    } else {
        Err(ChainError::FormatMismatch {
            from,
            output,
            to: to.name(),
            accepts: to.input_formats().to_vec(),
        })
    }
}

fn create_output(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
    size: Size,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        // 环节用计算着色器写（STORAGE_BINDING），下一个环节读（TEXTURE_BINDING），
        // 最后的结果拷出去读回或交给外壳（COPY_SRC）；中间结果也能拷出来检查。
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// 环节串不起来。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChainError {
    /// 一个环节也没有。
    Empty,
    /// 前一个环节的输出格式，后一个环节不接受。
    FormatMismatch {
        from: &'static str,
        output: wgpu::TextureFormat,
        to: &'static str,
        accepts: Vec<wgpu::TextureFormat>,
    },
}

impl fmt::Display for ChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "流水线里没有环节"),
            Self::FormatMismatch {
                from,
                output,
                to,
                accepts,
            } => write!(
                f,
                "环节 {from} 输出 {output:?}，下一个环节 {to} 只接受 {accepts:?}"
            ),
        }
    }
}

impl std::error::Error for ChainError {}
