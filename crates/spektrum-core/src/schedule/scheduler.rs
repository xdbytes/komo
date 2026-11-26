//! 渲染调度对象：渲染线程持有，按请求选尺寸、缓存输入转换、一步一步提交。

use super::request::{Phase, RequestClock, Seq};
use super::resolution::{
    INTERACTIVE_PIXEL_BUDGET, NEGATIVE_INTERACTIVE_PIXEL_BUDGET, RenderBudget, fit,
};
use crate::edit::EditState;
use crate::film::spatial;
use crate::input_transform::{self, InputTransform, SourceColorSpace};
use crate::pipeline::{ChainError, Gpu, Pipeline, RenderGeometry, RenderParams, Size};

/// 输入转换的输出最多缓存几份：拖动中的尺寸和松手后的尺寸各一份。
const INPUT_CACHE_CAPACITY: usize = 2;

/// 局部渲染区域（100% 视口预览或分块导出）：在整幅目标尺寸 `full_size` 内的有效区域。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderRegion {
    /// 左上角在整幅图中的全局像素坐标。
    pub origin: [u32; 2],
    /// 有效区域尺寸（宽高均 ≥ 1）。
    pub size: Size,
}

/// 分块渲染产出的单个有效图块（D-15）。
#[derive(Clone, Debug)]
pub struct TiledTile {
    /// 该图块有效核心在整幅图中的左上角坐标。
    pub origin: [u32; 2],
    /// 该图块有效核心的尺寸（右边缘、底边缘块可小于标称块尺寸）。
    pub core_size: Size,
    /// 有效核心在 `texture` 中的起点偏移（剔除单侧 halo 边界）。
    pub core_offset: [u32; 2],
    /// 流水线输出纹理（尺寸为扩展后的 `core_size + halo`，在下次渲染前有效）。
    pub texture: wgpu::Texture,
    /// 写这张纹理的 GPU 提交序号。
    pub submission: wgpu::SubmissionIndex,
}

/// 一次渲染请求。
#[derive(Clone, Debug)]
pub struct RenderRequest {
    /// 这一路的 [`RequestClock`] 发的序号。
    pub seq: Seq,
    pub phase: Phase,
    /// 这次渲染用的编辑状态（拖动中是还没 `commit` 的临时值）。
    pub state: EditState,
    /// 照片在屏幕上占的物理像素，由外壳按版面算（见 [`super::render_size`]）。每边至少 1。
    pub display: Size,
}

/// 一次请求拆成的工作：由 [`Scheduler::start`] 建，交给 [`Scheduler::step`] 一步一步提交。
///
/// 现在最多两步：① 输入转换（缓存里没有这个尺寸时才有这一步）② 后面的流水线。以后按图块渲染
/// （M4 的 100% 图块、M5 的全分辨率出图）时，每块是一步，接口不变（`docs/architecture.md` 第 3 节）。
#[derive(Debug)]
pub struct Job {
    seq: Seq,
    phase: Phase,
    state: EditState,
    geometry: RenderGeometry,
    /// 建这个 Job 时照片的代号；照片换了，Job 就作废。
    photo: u64,
    next: Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Input,
    Pipeline,
    Finished,
}

impl Job {
    pub fn seq(&self) -> Seq {
        self.seq
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// 这次渲染的几何：`source` 是原图尺寸，`size` 是选好的渲染尺寸。
    pub fn geometry(&self) -> RenderGeometry {
        self.geometry
    }

    /// 已经做完或放弃了。
    pub fn is_finished(&self) -> bool {
        self.next == Step::Finished
    }
}

/// [`Scheduler::step`] 做了什么。
#[derive(Debug)]
pub enum Progress {
    /// 提交了一步，后面还有。
    Submitted,
    /// 最后一步提交了。
    Done(Rendered),
    /// 什么也没提交，剩下的步也不做了：这是松手补全的请求，这一路又发过更新的请求；
    /// 或者照片已经换了。之前提交的步照常在 GPU 上跑完（wgpu 打断不了），结果不用。
    Abandoned,
}

/// 一次渲染的结果。
#[derive(Clone, Debug)]
pub struct Rendered {
    pub seq: Seq,
    pub phase: Phase,
    pub geometry: RenderGeometry,
    /// 流水线最后一个环节的输出，`geometry.size` 那么大。
    ///
    /// 尺寸不变时流水线每次写的是同一张纹理，所以内容只保证到下一次 [`Scheduler::step`] 之前：
    /// 外壳要在那之前把读回或上屏的命令提交上去（同一个队列按提交顺序执行，后面的渲染不会抢先覆盖）。
    pub texture: wgpu::Texture,
    /// 写这张纹理的那次提交，外壳可以等它。
    pub submission: wgpu::SubmissionIndex,
}

/// 渲染调度（UX-01、UX-02），渲染线程持有，用外壳的 wgpu 设备。
///
/// - 换照片：[`Scheduler::set_photo`]。
/// - 渲染：[`Scheduler::start`] 把请求拆成 [`Job`]，[`Scheduler::step`] 一次提交一步，每步之前
///   检查这一路有没有更新的请求；或者用 [`Scheduler::render`] 一口气做完。
/// - 输入转换不读编辑状态，它的输出按渲染尺寸缓存（最多两份：拖动中的和松手后的），拖动参数时
///   不重跑，只在换照片、渲染尺寸变了时重跑（输入转换规格第 2 节）。
/// - 显示前用 [`super::DisplayGate`] 判断结果还要不要显示。
pub struct Scheduler {
    /// 输入转换后面的环节（曝光、显示编码……）。
    pipeline: Pipeline,
    /// 输入转换，第一次 `set_photo` 时创建。
    input: Option<InputTransform>,
    photo: Option<wgpu::Texture>,
    /// 照片代号：每次 `set_photo` 加一。
    photo_generation: u64,
    cache: InputCache,
    /// 局部/分块渲染的输入转换单槽缓存：`(full_size, ext_origin, ext_size, tex)`，
    /// 100% 视口下拖曝光/印放参数时不重跑输入转换。
    region_input: Option<(Size, [u32; 2], Size, wgpu::Texture)>,
    /// 100% 视口裁剪后的干净输出纹理（按 `region.size` 复用）。
    region_output: Option<wgpu::Texture>,
    /// 整幅低分辨率（≤ 512 px）线性工作空间输入缓存，供分块/100% 渲染预计算全局光晕。
    hal_input: Option<(Size, wgpu::Texture)>,
    /// 拖动中的常规像素门槛，正常就是 [`INTERACTIVE_PIXEL_BUDGET`]；测试或移动端按需调整。
    pub(super) budget: u64,
    /// 拖动中未命中负片缓存时的像素门槛，默认 [`NEGATIVE_INTERACTIVE_PIXEL_BUDGET`]。
    negative_budget: u64,
}

impl Scheduler {
    /// `pipeline` 是输入转换后面的环节，第一个环节要接受输入转换的输出格式（`rgba32float`），
    /// 接不上时报错。
    pub fn new(pipeline: Pipeline) -> Result<Self, ChainError> {
        pipeline.check_follows("input-transform", input_transform::OUTPUT_FORMAT)?;
        Ok(Self {
            pipeline,
            input: None,
            photo: None,
            photo_generation: 0,
            cache: InputCache::default(),
            region_input: None,
            region_output: None,
            hal_input: None,
            budget: INTERACTIVE_PIXEL_BUDGET,
            negative_budget: NEGATIVE_INTERACTIVE_PIXEL_BUDGET,
        })
    }

    /// 当前的交互拖动像素预算。
    pub fn budget(&self) -> RenderBudget {
        RenderBudget {
            interactive: self.budget,
            negative_interactive: self.negative_budget,
        }
    }

    /// 设置交互拖动像素预算（供移动端按设备 GPU 档位或发热状态动态分档）。
    pub fn set_budget(&mut self, budget: RenderBudget) {
        assert!(budget.interactive > 0, "常规交互像素预算不能为 0");
        assert!(budget.negative_interactive > 0, "负片交互像素预算不能为 0");
        self.budget = budget.interactive;
        self.negative_budget = budget.negative_interactive;
    }

    /// 主动释放中间缓存与流水线输出纹理（保留当前原图纹理与照片代号，供移动端退后台或内存告警调用）。
    ///
    /// 下次渲染会自动按需重建输入转换、负片缓存与全图光晕上下文，渲染结果不变。
    pub fn release_caches(&mut self) {
        self.cache.clear();
        self.region_input = None;
        self.region_output = None;
        self.hal_input = None;
        self.pipeline.release_resources();
    }

    /// 换照片。`texture` 是外壳上传好的原图，格式是 [`input_transform::INPUT_FORMAT`]，
    /// 用途要有 `TEXTURE_BINDING`；`color_space` 是它的色彩空间说明。
    ///
    /// 清空输入转换的缓存；之前 `start` 的 Job 都作废（`step` 返回 [`Progress::Abandoned`]）。
    pub fn set_photo(
        &mut self,
        gpu: Gpu<'_>,
        texture: wgpu::Texture,
        color_space: &SourceColorSpace,
    ) {
        assert!(
            input_transform::INPUT_FORMATS.contains(&texture.format()),
            "原图要用 {:?}，实际是 {:?}",
            input_transform::INPUT_FORMATS,
            texture.format()
        );
        assert!(
            texture
                .usage()
                .contains(wgpu::TextureUsages::TEXTURE_BINDING),
            "原图纹理要有 TEXTURE_BINDING 用途"
        );
        match &mut self.input {
            Some(input) => input.set_color_space(gpu.queue, color_space),
            None => self.input = Some(InputTransform::new(gpu.device, color_space)),
        }
        self.photo = Some(texture);
        self.photo_generation += 1;
        self.cache.clear();
        self.region_input = None;
        self.region_output = None;
        self.hal_input = None;
        self.pipeline.clear_caches();
    }

    /// 现在这张照片的尺寸；还没有照片时是 `None`。
    pub fn photo_size(&self) -> Option<Size> {
        self.photo
            .as_ref()
            .map(|texture| Size::new(texture.width(), texture.height()))
    }

    /// 开始一个请求：选渲染尺寸，拆成几步。还没有照片时返回 `None`。
    ///
    /// D-35 / D-40（60 Hz 硬底线，兼顾高端机 120 Hz 加分体验）：若流水线含负片前缀缓存且本次拖动未命中负片缓存，
    /// 拖动中按 [`NEGATIVE_INTERACTIVE_PIXEL_BUDGET`]（1536×960）渲染，松手立即补全至全分辨率；
    /// 拖动印放参数命中负片缓存时保持全分辨率 [`INTERACTIVE_PIXEL_BUDGET`]（2560×1600）。
    pub fn start(&self, request: RenderRequest) -> Option<Job> {
        let source = self.photo_size()?;
        let mut size = fit(source, request.display, request.phase, self.budget);
        if request.phase == Phase::Interactive
            && self.pipeline.has_cached_stage()
            && !self.pipeline.would_hit_cache(size, &request.state)
        {
            let neg_budget = self.budget.min(self.negative_budget);
            size = fit(source, request.display, Phase::Interactive, neg_budget);
        }
        Some(Job {
            seq: request.seq,
            phase: request.phase,
            state: request.state,
            geometry: RenderGeometry::full(source, size),
            photo: self.photo_generation,
            next: if self.cache.contains(size) {
                Step::Pipeline
            } else {
                Step::Input
            },
        })
    }

    /// 提交 `job` 的下一步。提交之前先检查：照片换了，或者这是松手补全的请求而 `clock` 这一路
    /// 又发过更新的请求，就什么也不提交，返回 [`Progress::Abandoned`]。拖动中的请求不放弃，
    /// 理由见 [`Phase::Interactive`]。
    ///
    /// `job` 已经做完或放弃了还调用会 panic。
    pub fn step(&mut self, gpu: Gpu<'_>, job: &mut Job, clock: &RequestClock) -> Progress {
        assert!(!job.is_finished(), "这个 Job 已经做完或放弃了");
        let stale = job.photo != self.photo_generation
            || (job.phase == Phase::Settled && clock.is_superseded(job.seq));
        if stale {
            job.next = Step::Finished;
            return Progress::Abandoned;
        }

        let photo = self.photo.as_ref().expect("照片代号对得上，照片一定在");
        let input = self.input.as_ref().expect("有照片就有输入转换");
        let size = job.geometry.size;
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule"),
            });

        // 缓存可能在 start 之后被别的 Job 填上或挤掉了，以现在为准。
        let cached = match self.cache.get(size) {
            Some(cached) => cached,
            None => {
                input.reset_region(gpu.queue);
                let output = self.cache.insert(gpu.device, size);
                input.transform(gpu.device, &mut encoder, photo, output);
                if job.next == Step::Input {
                    // 输入转换单独一步：它可能要读几百 MB 的原图，提交后先看看有没有新请求。
                    gpu.queue.submit([encoder.finish()]);
                    job.next = Step::Pipeline;
                    return Progress::Submitted;
                }
                output
            }
        };

        // 整幅模式不使用分块预计算光晕，确保两种模式互不干扰。
        self.pipeline.clear_global();
        let params = RenderParams {
            state: &job.state,
            geometry: job.geometry,
        };
        let texture = self
            .pipeline
            .record(gpu, &params, &mut encoder, cached)
            .clone();
        let submission = gpu.queue.submit([encoder.finish()]);
        job.next = Step::Finished;
        Progress::Done(Rendered {
            seq: job.seq,
            phase: job.phase,
            geometry: job.geometry,
            texture,
            submission,
        })
    }

    /// 预备全图低分辨率（≤ 512 px）线性输入并调用 `pipeline.prepare_global`（分块与 100% 视口共用）。
    fn ensure_global_context(&mut self, gpu: Gpu<'_>, state: &EditState, full_size: Size) {
        let photo = self.photo.as_ref().expect("已检查照片存在");
        let input = self.input.as_ref().expect("有照片就有输入转换");
        let hal_size = spatial::halation_size(full_size);
        let need_hal_input = self.hal_input.as_ref().is_none_or(|(s, _)| *s != hal_size);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule-global"),
            });
        let mut submitted_any = false;
        if need_hal_input {
            input.reset_region(gpu.queue);
            let tex = InputTransform::create_output(gpu.device, hal_size);
            input.transform(gpu.device, &mut encoder, photo, &tex);
            self.hal_input = Some((hal_size, tex));
            submitted_any = true;
        }
        let lowres = &self.hal_input.as_ref().expect("刚刚建好").1;
        self.pipeline
            .prepare_global(gpu, &mut encoder, state, lowres);
        // `prepare_global` 内部命中缓存时 encoder 可能为空，但提交空 encoder 零开销且省去追踪标志。
        let _ = submitted_any;
        gpu.queue.submit([encoder.finish()]);
    }

    /// 渲染整幅尺寸 `full_size` 内的局部区域 `region`（供桌面 100% 缩放视口预览使用，UX-06）。
    ///
    /// 自动按流水线所需 `halo` 扩展读取区、复用全图光晕低频图、并在 GPU 端裁剪回精确的 `region.size` 纹理返回。
    #[allow(clippy::too_many_arguments)]
    pub fn render_region(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        phase: Phase,
        state: &EditState,
        full_size: Size,
        region: RenderRegion,
        clock: &RequestClock,
    ) -> Option<Rendered> {
        let source = self.photo_size()?;
        if phase == Phase::Settled && clock.is_superseded(seq) {
            return None;
        }
        assert!(
            region.size.pixels() > 0
                && region.origin[0] + region.size.width <= full_size.width
                && region.origin[1] + region.size.height <= full_size.height,
            "局部区域 {region:?} 超出整幅尺寸 {full_size:?}"
        );
        self.ensure_global_context(gpu, state, full_size);

        let full_params = RenderParams {
            state,
            geometry: RenderGeometry::full(source, full_size),
        };
        let halo = self.pipeline.total_halo(&full_params);
        let ext_x0 = region.origin[0].saturating_sub(halo);
        let ext_y0 = region.origin[1].saturating_sub(halo);
        let ext_x1 = (region.origin[0] + region.size.width + halo).min(full_size.width);
        let ext_y1 = (region.origin[1] + region.size.height + halo).min(full_size.height);
        let ext_origin = [ext_x0, ext_y0];
        let ext_size = Size::new(ext_x1 - ext_x0, ext_y1 - ext_y0);
        let core_offset = [region.origin[0] - ext_x0, region.origin[1] - ext_y0];

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("schedule-region"),
            });
        let hit_region_input = self.region_input.as_ref().is_some_and(|(fs, org, sz, _)| {
            *fs == full_size && *org == ext_origin && *sz == ext_size
        });
        if !hit_region_input {
            let photo = self.photo.as_ref().expect("已检查照片存在");
            let input = self.input.as_ref().expect("有照片就有输入转换");
            let tex = self
                .region_input
                .take()
                .map(|(_, _, _, t)| t)
                .filter(|t| (t.width(), t.height()) == (ext_size.width, ext_size.height))
                .unwrap_or_else(|| InputTransform::create_output(gpu.device, ext_size));
            input.transform_region(gpu, &mut encoder, photo, &tex, full_size, ext_origin);
            self.region_input = Some((full_size, ext_origin, ext_size, tex));
        }
        let tile_in = &self.region_input.as_ref().expect("刚刚建好").3;
        let tile_geom = RenderGeometry {
            source,
            size: full_size,
            tile_origin: ext_origin,
            tile_size: Some(ext_size),
        };
        let params = RenderParams {
            state,
            geometry: tile_geom,
        };
        let raw_out = self
            .pipeline
            .record(gpu, &params, &mut encoder, tile_in)
            .clone();

        // 裁剪出有效核心到 `region.size` 纹理，便于外壳统一按整帧尺寸读回与显示。
        let out_format = self.pipeline.output_format();
        let fits = self.region_output.as_ref().is_some_and(|t| {
            (t.width(), t.height()) == (region.size.width, region.size.height)
                && t.format() == out_format
        });
        if !fits {
            self.region_output = Some(gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("schedule-region-output"),
                size: wgpu::Extent3d {
                    width: region.size.width,
                    height: region.size.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: out_format,
                usage: wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }));
        }
        let cropped = self.region_output.as_ref().expect("刚刚建好").clone();
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &raw_out,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: core_offset[0],
                    y: core_offset[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &cropped,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: region.size.width,
                height: region.size.height,
                depth_or_array_layers: 1,
            },
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        Some(Rendered {
            seq,
            phase,
            geometry: RenderGeometry {
                source,
                size: region.size,
                tile_origin: region.origin,
                tile_size: Some(region.size),
            },
            texture: cropped,
            submission,
        })
    }

    /// 全管线按图块渲染整幅图（D-15，供 4500 万像素出图与 PERF-03 验证）。
    ///
    /// 循环前预计算一次全图低频光晕；逐块按 `halo` 扩展后跑完输入转换与整条流水线，每块交由
    /// `on_tile` 读回/拼接，块间检查 `clock.is_superseded(seq)` 支持取消。返回是否全部完成。
    #[allow(clippy::too_many_arguments)]
    pub fn render_tiled(
        &mut self,
        gpu: Gpu<'_>,
        seq: Seq,
        state: &EditState,
        full_size: Size,
        tile_size: u32,
        clock: &RequestClock,
        mut on_tile: impl FnMut(&TiledTile),
    ) -> bool {
        let Some(source) = self.photo_size() else {
            return false;
        };
        assert!(tile_size >= 16, "图块边长太小：{tile_size}");
        if clock.is_superseded(seq) {
            return false;
        }
        self.ensure_global_context(gpu, state, full_size);

        let full_params = RenderParams {
            state,
            geometry: RenderGeometry::full(source, full_size),
        };
        let halo = self.pipeline.total_halo(&full_params);

        let mut y = 0u32;
        while y < full_size.height {
            let core_h = tile_size.min(full_size.height - y);
            let mut x = 0u32;
            while x < full_size.width {
                if clock.is_superseded(seq) {
                    return false;
                }
                let core_w = tile_size.min(full_size.width - x);
                let ext_x0 = x.saturating_sub(halo);
                let ext_y0 = y.saturating_sub(halo);
                let ext_x1 = (x + core_w + halo).min(full_size.width);
                let ext_y1 = (y + core_h + halo).min(full_size.height);
                let ext_origin = [ext_x0, ext_y0];
                let ext_size = Size::new(ext_x1 - ext_x0, ext_y1 - ext_y0);
                let core_offset = [x - ext_x0, y - ext_y0];

                let mut encoder =
                    gpu.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("schedule-tile"),
                        });
                let tex = self
                    .region_input
                    .take()
                    .map(|(_, _, _, t)| t)
                    .filter(|t| (t.width(), t.height()) == (ext_size.width, ext_size.height))
                    .unwrap_or_else(|| InputTransform::create_output(gpu.device, ext_size));
                {
                    let photo = self.photo.as_ref().expect("已检查照片存在");
                    let input = self.input.as_ref().expect("有照片就有输入转换");
                    input.transform_region(gpu, &mut encoder, photo, &tex, full_size, ext_origin);
                }
                let tile_geom = RenderGeometry {
                    source,
                    size: full_size,
                    tile_origin: ext_origin,
                    tile_size: Some(ext_size),
                };
                let params = RenderParams {
                    state,
                    geometry: tile_geom,
                };
                let raw_out = self
                    .pipeline
                    .record(gpu, &params, &mut encoder, &tex)
                    .clone();
                self.region_input = Some((full_size, ext_origin, ext_size, tex));
                let submission = gpu.queue.submit([encoder.finish()]);

                let tile = TiledTile {
                    origin: [x, y],
                    core_size: Size::new(core_w, core_h),
                    core_offset,
                    texture: raw_out,
                    submission,
                };
                on_tile(&tile);
                x += core_w;
            }
            y += core_h;
        }
        true
    }

    /// 一口气做完一个请求：[`Scheduler::start`]，再一步一步 [`Scheduler::step`]，步与步之间照常检查。
    /// 还没有照片或者中途放弃时返回 `None`。
    pub fn render(
        &mut self,
        gpu: Gpu<'_>,
        request: RenderRequest,
        clock: &RequestClock,
    ) -> Option<Rendered> {
        let mut job = self.start(request)?;
        loop {
            match self.step(gpu, &mut job, clock) {
                Progress::Submitted => {}
                Progress::Done(rendered) => return Some(rendered),
                Progress::Abandoned => return None,
            }
        }
    }

    /// 缓存里有哪些尺寸，最近用过的在后面。
    #[cfg(test)]
    pub(super) fn cached_sizes(&self) -> Vec<Size> {
        self.cache.entries.iter().map(|(size, _)| *size).collect()
    }

    /// 流水线内部前缀缓存（如负片缓存）累计命中次数。
    #[cfg(test)]
    pub(crate) fn pipeline_cache_hits(&self) -> usize {
        self.pipeline.cache_hits()
    }
}

/// 输入转换的输出，按渲染尺寸存，最多 [`INPUT_CACHE_CAPACITY`] 份，最近用过的在后面。
#[derive(Default)]
struct InputCache {
    entries: Vec<(Size, wgpu::Texture)>,
}

impl InputCache {
    fn contains(&self, size: Size) -> bool {
        self.entries.iter().any(|(cached, _)| *cached == size)
    }

    /// 取 `size` 的那一份，并记为最近用过。
    fn get(&mut self, size: Size) -> Option<&wgpu::Texture> {
        let index = self
            .entries
            .iter()
            .position(|(cached, _)| *cached == size)?;
        let entry = self.entries.remove(index);
        self.entries.push(entry);
        self.entries.last().map(|(_, texture)| texture)
    }

    /// 新建 `size` 的一份（内容由调用方写），满了就挤掉最久没用的。
    fn insert(&mut self, device: &wgpu::Device, size: Size) -> &wgpu::Texture {
        debug_assert!(!self.contains(size));
        if self.entries.len() == INPUT_CACHE_CAPACITY {
            self.entries.remove(0);
        }
        self.entries
            .push((size, InputTransform::create_output(device, size)));
        &self.entries.last().expect("刚放进去").1
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}
