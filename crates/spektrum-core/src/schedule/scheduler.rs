//! 渲染调度对象：渲染线程持有，按请求选尺寸、缓存输入转换、一步一步提交。

use super::request::{Phase, RequestClock, Seq};
use super::resolution::{INTERACTIVE_PIXEL_BUDGET, fit};
use crate::edit::EditState;
use crate::input_transform::{self, InputTransform, SourceColorSpace};
use crate::pipeline::{ChainError, Gpu, Pipeline, RenderGeometry, RenderParams, Size};

/// 输入转换的输出最多缓存几份：拖动中的尺寸和松手后的尺寸各一份。
const INPUT_CACHE_CAPACITY: usize = 2;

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
    /// 拖动中的像素门槛，正常就是 [`INTERACTIVE_PIXEL_BUDGET`]；测试里改小。
    pub(super) budget: u64,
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
            budget: INTERACTIVE_PIXEL_BUDGET,
        })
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
        assert_eq!(
            texture.format(),
            input_transform::INPUT_FORMAT,
            "原图要用 {:?}",
            input_transform::INPUT_FORMAT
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
    }

    /// 现在这张照片的尺寸；还没有照片时是 `None`。
    pub fn photo_size(&self) -> Option<Size> {
        self.photo
            .as_ref()
            .map(|texture| Size::new(texture.width(), texture.height()))
    }

    /// 开始一个请求：选渲染尺寸，拆成几步。还没有照片时返回 `None`。
    pub fn start(&self, request: RenderRequest) -> Option<Job> {
        let source = self.photo_size()?;
        let size = fit(source, request.display, request.phase, self.budget);
        Some(Job {
            seq: request.seq,
            phase: request.phase,
            state: request.state,
            geometry: RenderGeometry { source, size },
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
