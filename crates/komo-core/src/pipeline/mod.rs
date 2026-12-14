//! 流水线：引擎的各个处理环节怎么串起来、之间传什么、参数怎么进来。
//!
//! - 环节实现 [`Stage`]：声明接受哪些输入纹理格式、输出什么格式；在 [`Stage::record`] 里
//!   把 GPU 命令记进调用方的 `CommandEncoder`——读一张输入纹理，写一张输出纹理。
//! - 参数：每次渲染的 [`RenderParams`] 带着整个 [`EditState`] 和渲染几何交给每个环节，
//!   环节只读编辑状态里属于自己的那一节，自己换算成 GPU 参数（写参数缓冲、需要时重建查找表）。
//!   这个换算属于该环节的规格。
//! - [`Pipeline`] 按顺序持有环节：创建时检查相邻环节的格式接得上；渲染时依次记录各环节，
//!   中间纹理由它持有、按尺寸各留一份复用（最多两种：拖动中、松手后），返回最后一个环节的输出。它只记录命令、不提交：
//!   什么时候提交、要不要拆开提交，由调用方（渲染调度 [`crate::schedule`]）决定。
//! - 渲染调度把输入转换单独跑、按渲染尺寸缓存它的输出，交给 Pipeline 的是输入转换后面的环节
//!   （曝光、显示编码……），所以 Pipeline 的输入通常已经是渲染尺寸。
//!
//! 约定和以后的扩展（按图块渲染）见 `docs/architecture.md` 第 3 节。

use std::fmt;

use crate::edit::{EditState, Film};
use crate::film::{BwFilter, Frame};

#[cfg(test)]
mod tests;

/// 环节输出缓存的键：用于跳过参数未变的流水线前缀（如 M4 拖动印放参数时跳过负片环节，D-21）。
/// 浮点按位比较，避免 `-0.0`/`+0.0` 或精度歧义。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageCacheKey {
    /// 负片环节缓存键：对应 `[film]` 一节（含画幅、曝光、色温色调、光晕与颗粒强度；`[tone]`、`[print]`
    /// 不在里面，拖它们时 100% 命中负片缓存，D-43）。
    Film {
        stock: String,
        frame: Frame,
        exposure_bits: u64,
        temperature_bits: u64,
        tint_bits: u64,
        halation_bits: u64,
        grain_bits: u64,
        /// 黑白负片的镜头滤镜（第 22.2 节）。
        bw_filter: BwFilter,
    },
}

impl StageCacheKey {
    pub fn from_film(film: &Film) -> Self {
        Self::Film {
            stock: film.stock.clone(),
            frame: film.frame,
            exposure_bits: film.effective_exposure().to_bits(),
            temperature_bits: film.temperature.to_bits(),
            tint_bits: film.tint.to_bits(),
            halation_bits: film.halation.to_bits(),
            grain_bits: film.grain.to_bits(),
            bw_filter: film.bw_filter,
        }
    }
}

/// 每个缓存环节最多保留几份（拖动中的尺寸和松手后的尺寸各一份，与输入转换缓存一致）。
const STAGE_CACHE_CAPACITY: usize = 2;

/// 不缓存的环节的输出纹理按尺寸各留一份，最多几种：拖动中的尺寸和松手后的尺寸来回换时不用重建
/// （D-40 补充一）。
const OUTPUT_SIZES: usize = 2;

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

/// 一次渲染的几何：照片多大，这次整幅渲染多大，以及可选的图块区域。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderGeometry {
    /// 照片的全分辨率尺寸。流水线第一个环节（输入转换）读的就是这么大的图。
    pub source: Size,
    /// 这次整幅渲染的尺寸（物理尺度按此计算）：整幅渲染时输出纹理就是这么大；
    /// 按图块或 100% 视口渲染时，纹理尺寸为 `tile_size`，但空间半径与光晕仍按整幅 `size` 换算。
    pub size: Size,
    /// 当前输入/输出纹理左上角在整幅 `size` 中的全局偏移（整幅渲染时为 `[0, 0]`）。
    pub tile_origin: [u32; 2],
    /// 按图块或 100% 视口渲染时的当前纹理尺寸；整幅渲染时为 `None`（即等于 `size`）。
    pub tile_size: Option<Size>,
}

impl RenderGeometry {
    /// 按原尺寸整幅渲染：`source` 和 `size` 相同，`tile_origin = [0, 0]`。
    pub const fn unscaled(size: Size) -> Self {
        Self {
            source: size,
            size,
            tile_origin: [0, 0],
            tile_size: None,
        }
    }

    /// 整幅渲染（`tile_origin = [0, 0]`，`tile_size = None`）。
    pub const fn full(source: Size, size: Size) -> Self {
        Self {
            source,
            size,
            tile_origin: [0, 0],
            tile_size: None,
        }
    }

    /// 当前单次流水线调用实际分配与写出的输出纹理尺寸。
    pub const fn output_size(self) -> Size {
        match self.tile_size {
            Some(tile) => tile,
            None => self.size,
        }
    }

    /// 输出纹理盖住原图的哪一块，原图像素 `[x, y, 宽, 高]`（可以是小数）。
    ///
    /// 输入转换按面积平均缩小，整幅 `size` 的像素 `x` 盖住原图的 `[x·W/w, (x+1)·W/w)`（输入转换规格
    /// 第 3.2 节），所以外壳按这块矩形放大显示，像素正好落在原位。整幅渲染是整张原图。
    pub fn source_rect(self) -> [f64; 4] {
        let sx = f64::from(self.source.width) / f64::from(self.size.width);
        let sy = f64::from(self.source.height) / f64::from(self.size.height);
        let out = self.output_size();
        [
            f64::from(self.tile_origin[0]) * sx,
            f64::from(self.tile_origin[1]) * sy,
            f64::from(out.width) * sx,
            f64::from(out.height) * sy,
        ]
    }
}

/// 全图上下文：整幅、100% 视口、降分辨率拖动与分块出图都在记录流水线之前经 [`Stage::prepare_global`] 交给各环节
/// （D-43）。现在只有负片环节的光晕用它。
#[derive(Clone, Copy, Debug)]
pub struct GlobalContext<'a> {
    /// 输入转换按面积平均缩到光晕网格（长边 ≤ 512 px）的整幅工作空间线性 RGB 纹理（`rgba32float`），
    /// 只依赖照片与光晕网格尺寸。
    pub halation_input: &'a wgpu::Texture,
    /// 这份光晕输入的代号：换照片或重建缓存时递增（环节缓存由它算出的低频图时作键用）。
    pub halation_id: u64,
}

/// 一次渲染交给每个环节的东西。
#[derive(Clone, Copy, Debug)]
pub struct RenderParams<'a> {
    /// 这次渲染用的编辑状态。
    pub state: &'a EditState,
    pub geometry: RenderGeometry,
    /// 时域随机种子：静态照片为 `0`（与既有金样图逐位一致）；视频逐帧渲染传递增帧号，
    /// 使物理颗粒与 TPDF 抖动在帧间统计独立，消除静态“脏玻璃”效应。
    pub frame_seed: u32,
}

impl<'a> RenderParams<'a> {
    /// 构造静态渲染参数（`frame_seed = 0`）。
    pub const fn new(state: &'a EditState, geometry: RenderGeometry) -> Self {
        Self {
            state,
            geometry,
            frame_seed: 0,
        }
    }

    /// 附带时域帧种子（供视频逐帧渲染使用）。
    pub const fn with_frame_seed(mut self, frame_seed: u32) -> Self {
        self.frame_seed = frame_seed;
        self
    }
}

/// 流水线的一个环节。每个环节都要照验证闭环写（规格、f64 参考、GPU 版本、逐级对比、金样图），
/// 实现在 `komo-core` 里只有一份，外壳不得自带副本。
///
/// 非 wasm32 平台上 `wgpu::WasmNotSend` 等价于 `Send`；在单线程 `wasm32` 上放开 `Send` 约束以兼容
/// WebGPU 句柄（D-42）。
pub trait Stage: wgpu::WasmNotSend {
    /// 环节名，用作纹理和命令的标签，也出现在出错信息里。
    fn name(&self) -> &'static str;

    /// 接受的输入纹理格式。
    fn input_formats(&self) -> &[wgpu::TextureFormat];

    /// 输出纹理的格式。
    fn output_format(&self) -> wgpu::TextureFormat;

    /// 可选缓存键：返回 `Some(key)` 时，流水线按 `(纹理尺寸, 整幅尺寸, 图块偏移, key)` 缓存该环节的输出；
    /// 下次渲染若命中，则直接跳过 `0..=当前环节` 的所有计算（D-21）。默认不缓存。
    fn cache_key(&self, _state: &EditState) -> Option<StageCacheKey> {
        None
    }

    /// 空间环节在渲染尺度 `params.geometry.size` 下所需的单侧边界填充像素数（逐像素环节为 0，D-15）。
    fn halo(&self, _params: &RenderParams<'_>) -> u32 {
        0
    }

    /// 记录流水线之前（整幅、100% 视口、分块都调用），用全图上下文 `context` 预计算全图的东西（如大半径光晕的
    /// 低频图，按 `(统计代号, 参数)` 缓存）。命令记进 `encoder`，要在 [`Stage::record`] 之前提交或记在它前面。
    fn prepare_global(
        &mut self,
        _gpu: Gpu<'_>,
        _encoder: &mut wgpu::CommandEncoder,
        _state: &EditState,
        _context: &GlobalContext<'_>,
    ) {
    }

    /// 清除全图上下文（换照片时调用）。
    fn clear_global(&mut self) {}

    /// 主动释放该环节内部持有的中间显存与缓存（如负片环节按尺寸留的中间纹理、光晕低频图，
    /// D-38 移动端内存告警 / 退后台回收）。下次 [`Stage::record`] 按需重建，结果不变。
    fn release_caches(&mut self) {}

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

/// 缓存键：纹理尺寸、整幅尺寸、图块偏移、帧种子与环节参数键共同唯一标识一份缓存纹理。
type CacheEntryKey = (Size, Size, [u32; 2], u32, StageCacheKey);

/// 按顺序串起来的环节，外加它们的输出纹理和前缀缓存。
pub struct Pipeline {
    stages: Vec<Box<dyn Stage>>,
    /// 不缓存的环节的输出纹理，下标和 `stages` 对应；按尺寸各留一份（最多 [`OUTPUT_SIZES`] 种），
    /// 最近用过的在后面。
    outputs: Vec<Vec<wgpu::Texture>>,
    /// 最近一次 [`Pipeline::record`] 的结果（最后一个环节的输出）。
    last: Option<wgpu::Texture>,
    /// 每个支持 `cache_key` 的环节的 LRU 缓存（最多 [`STAGE_CACHE_CAPACITY`] 份）。
    caches: Vec<Vec<(CacheEntryKey, wgpu::Texture)>>,
    #[cfg(test)]
    cache_hits: usize,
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
        let n = stages.len();
        Ok(Self {
            stages,
            outputs: (0..n).map(|_| Vec::new()).collect(),
            last: None,
            caches: (0..n).map(|_| Vec::new()).collect(),
            #[cfg(test)]
            cache_hits: 0,
        })
    }

    /// 流水线里是否存在支持前缀缓存的环节（例如 `NegativeStage`）。
    pub fn has_cached_stage(&self) -> bool {
        self.stages
            .iter()
            .any(|stage| stage.cache_key(&EditState::default()).is_some())
    }

    /// 整幅渲染尺寸 `size` 与 `state` 是否会命中前缀缓存（用于 D-35 区分负片拖动与印放拖动）。
    pub fn would_hit_cache(&self, size: Size, state: &EditState) -> bool {
        self.would_hit_cache_at(size, size, [0, 0], state)
    }

    /// 按图块渲染（纹理尺寸 `tex_size`、整幅 `full_size`、图块偏移 `tile_origin`）时 `state` 会不会命中前缀缓存
    /// （100% 视口拖动中据此选交互预算，D-40 补充一；静态照片默认 `frame_seed = 0`）。
    pub fn would_hit_cache_at(
        &self,
        tex_size: Size,
        full_size: Size,
        tile_origin: [u32; 2],
        state: &EditState,
    ) -> bool {
        self.would_hit_cache_with_seed(tex_size, full_size, tile_origin, 0, state)
    }

    /// 带时域帧种子 `frame_seed` 的前缀缓存命中查询（视频单帧暂停调参可命中同一帧负片缓存）。
    pub fn would_hit_cache_with_seed(
        &self,
        tex_size: Size,
        full_size: Size,
        tile_origin: [u32; 2],
        frame_seed: u32,
        state: &EditState,
    ) -> bool {
        for index in (0..self.stages.len()).rev() {
            let Some(key) = self.stages[index].cache_key(state) else {
                continue;
            };
            let entry_key = (tex_size, full_size, tile_origin, frame_seed, key);
            if self.caches[index]
                .iter()
                .any(|(cached_key, _)| *cached_key == entry_key)
            {
                return true;
            }
        }
        false
    }

    /// 清空所有环节的中间缓存与全图分块上下文（换照片时由渲染调度调用）。
    pub fn clear_caches(&mut self) {
        for cache in &mut self.caches {
            cache.clear();
        }
        self.clear_global();
    }

    /// 主动释放流水线持有的全部中间缓存与输出纹理（供移动端退后台或系统内存告警时释放显存）。
    ///
    /// 下次 [`Self::record`] 会自动按需重新分配，输出逐位不变。
    pub fn release_resources(&mut self) {
        self.clear_caches();
        for output in &mut self.outputs {
            output.clear();
        }
        self.last = None;
        for stage in &mut self.stages {
            stage.release_caches();
        }
    }

    /// 整条流水线所需的累计单侧边界填充像素数（各环节 `halo` 之和，D-15）。
    pub fn total_halo(&self, params: &RenderParams<'_>) -> u32 {
        self.stages.iter().map(|s| s.halo(params)).sum()
    }

    /// 记录流水线之前，把全图上下文交给各环节预计算（见 [`Stage::prepare_global`]）。
    pub fn prepare_global(
        &mut self,
        gpu: Gpu<'_>,
        encoder: &mut wgpu::CommandEncoder,
        state: &EditState,
        context: &GlobalContext<'_>,
    ) {
        for stage in &mut self.stages {
            stage.prepare_global(gpu, encoder, state, context);
        }
    }

    /// 清除所有环节的全图上下文（换照片时调用）。
    pub fn clear_global(&mut self) {
        for stage in &mut self.stages {
            stage.clear_global();
        }
    }

    /// 测试用：前缀缓存累计命中次数。
    #[cfg(test)]
    pub fn cache_hits(&self) -> usize {
        self.cache_hits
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
        let full_size = params.geometry.size;
        let tex_size = params.geometry.output_size();
        let tile_origin = params.geometry.tile_origin;
        assert!(
            full_size.pixels() > 0 && tex_size.pixels() > 0,
            "渲染尺寸不能为 0"
        );
        assert!(
            self.input_formats().contains(&input.format()),
            "流水线的第一个环节 {} 不接受输入格式 {:?}",
            self.stages[0].name(),
            input.format()
        );

        // 从后往前找最靠后且命中缓存的环节：若命中，直接跳过 0..=hit_idx，从 hit_idx + 1 开始记录。
        let mut start_index = 0usize;
        let mut hit_texture: Option<wgpu::Texture> = None;
        for index in (0..self.stages.len()).rev() {
            let Some(key) = self.stages[index].cache_key(params.state) else {
                continue;
            };
            let entry_key = (tex_size, full_size, tile_origin, params.frame_seed, key);
            if let Some(pos) = self.caches[index]
                .iter()
                .position(|(cached_key, _)| *cached_key == entry_key)
            {
                let entry = self.caches[index].remove(pos);
                let texture = entry.1.clone();
                self.caches[index].push(entry);
                hit_texture = Some(texture);
                start_index = index + 1;
                #[cfg(test)]
                {
                    self.cache_hits += 1;
                }
                break;
            }
        }

        let mut previous = hit_texture;
        for index in start_index..self.stages.len() {
            let stage = &self.stages[index];
            let key = stage.cache_key(params.state);
            let create =
                || create_output(gpu.device, stage.name(), stage.output_format(), tex_size);
            let target = if key.is_some() {
                // 缓存环节：满了就淘汰最久没用的同尺寸那份、复用它的纹理（拖动中、松手后的尺寸各留一份）；
                // 没有同尺寸的才淘汰最久没用的那份、新建。
                let cache = &mut self.caches[index];
                if cache.len() >= STAGE_CACHE_CAPACITY {
                    let same_size = cache.iter().position(|((size, ..), _)| *size == tex_size);
                    let evicted = cache.remove(same_size.unwrap_or(0)).1;
                    if same_size.is_some() {
                        evicted
                    } else {
                        create()
                    }
                } else {
                    create()
                }
            } else {
                let outputs = &mut self.outputs[index];
                let target = match outputs
                    .iter()
                    .position(|t| (t.width(), t.height()) == (tex_size.width, tex_size.height))
                {
                    Some(pos) => outputs.remove(pos),
                    None => create(),
                };
                outputs.push(target.clone());
                if outputs.len() > OUTPUT_SIZES {
                    outputs.remove(0);
                }
                target
            };
            let source = previous.as_ref().unwrap_or(input);
            self.stages[index].record(gpu, params, encoder, source, &target);
            if let Some(key) = key {
                let entry_key = (tex_size, full_size, tile_origin, params.frame_seed, key);
                self.caches[index].push((entry_key, target.clone()));
            }
            previous = Some(target);
        }
        self.last = previous;
        self.last.as_ref().expect("至少有一个环节")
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

impl ChainError {
    /// 稳定的机器可读错误码，供跨语言 FFI 与多语言界面本地化使用。
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Empty => "pipeline.empty",
            Self::FormatMismatch { .. } => "pipeline.format_mismatch",
        }
    }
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
