//! 测试用的假环节。

use crate::pipeline::{Gpu, RenderParams, Stage};

/// 只声明格式的假环节，用来测串接检查；不会被记录。
pub struct FormatsOnly {
    name: &'static str,
    inputs: Vec<wgpu::TextureFormat>,
    output: wgpu::TextureFormat,
}

impl FormatsOnly {
    pub fn boxed(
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
