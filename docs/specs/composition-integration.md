# `komo-core` 无损构图跨端接入契约（`EDIT-01`）

本文件面向所有接入共享引擎 `komo-core` 的外壳端（桌面端、Web 端以及未来的 iOS / Android / HarmonyOS 等原生移动端），作为 `docs/specs/composition.md` 的工程接入契约文档。本文仅描述公开的 `komo-core` Rust 接口、数据约定与通用集成模式，不含任何平台私有实现。

---

## 1. 推荐使用的公开 Rust 类型与方法

所有外壳均直接复用 `komo-core` 的同一份几何、状态与渲染实现，不得在客户端另写裁剪几何或像素重采样副本（D-46）。

### 1.1 几何与构图状态（`komo_core::composition`）

| 公开符号 | 用途 |
|---|---|
| `Composition` | 可序列化的单张无损构图状态（见第 2 节） |
| `STRAIGHTEN_LIMIT` (`45.0`) | 水平校正角度上下限（度） |
| `LANCZOS_RADIUS` (`3`) | 水平校正可分离 Lanczos-3 重采样半径（6×6 采样核） |
| `AspectPreset` | 标准宽高比预设枚举：`Free`、`Original`、`Ratio1x1`、`Ratio3x2`、`Ratio4x3`、`Ratio4x5`、`Ratio16x9`、`Ratio65x24`，提供 `ALL`、`id()`、`ratio_for(source, portrait)`、`detect(aspect, source)` |
| `CropHandle` | 交互拖拽控制柄枚举：`Move`、`Top`、`Bottom`、`Left`、`Right`、`TopLeft`、`TopRight`、`BottomLeft`、`BottomRight` |
| `CompositionLayout` | 原片满分辨率下的已求解构图有效区域（`image_size`、`origin`、`dx`、`dy`），提供 `identity(source)`、`is_identity(source)`、`is_exact_grid()`、`image_to_source([x, y])`、`source_to_image([x, y])`、`virtual_source_size(source, out_size)`、`sample_plan(...)`、`max_tiled_source_core(source, tile_size)` |
| `CropStageLayout` | 裁剪交互模式下的完整旋转舞台布局（`canvas_size`、`photo_quad`、`crop_rect`、`image_size`、`stage_origin`、`dx`、`dy`、`stage_to_source([u, v])`） |
| `SourceSamplePlan` | 渲染器内部使用的源图采样窗口与精确网格标记 |
| `reduced_ratio(w, h)` | 正整数宽高比约分辅助函数 |

`Composition` 推荐方法：

- 变换：`rotate_clockwise()`、`rotate_counterclockwise()`、`flip_horizontal()`、`reset()`
- 比例与方向：`with_aspect(source, Option<Size>)`、`toggle_orientation(source)`、`oriented_source_size(source)`、`oriented_crop()`、`set_oriented_crop([l, t, r, b])`
- 校验与查询：`is_default()`、`is_identity_for(source)`、`validate()`、`layout(source)`、`layout_or_full(source)`、`effective_size(source)`
- 裁剪舞台交互：`crop_stage_layout(source)`、`apply_stage_drag(source, handle, [du, dv])`

### 1.2 编辑状态与配方（`komo_core::edit`）

| 公开符号 | 用途 |
|---|---|
| `FORMAT_VERSION` (`13`) | 当前 `.komo` 配方版本号（支持自动迁移 v1–v12） |
| `EditState` | 完整单张编辑状态，内含 `pub composition: Composition` |
| `EditState::validate()` | 校验全部字段（含 `composition`）有限且在有效范围内 |
| `EditState::stripped_for_style_copy()` | 剥离照片级字段（`film.base_exposure` 归 `0.0`、`composition` 归默认）以供跨照片复制调色风格 |
| `EditState::apply_style(&style)` | 将外部风格套用到当前照片，保留当前照片的 `film.base_exposure`、`film.exposure` 与 `composition` |
| `EditState::reset_composition()` | 仅复位构图参数，保留全部胶片、影调、曲线、边框与印放调色 |
| `STRAIGHTEN` (`ParamSpec`) | 水平校正滑块与数值框元规格（`-45.0..=45.0`，步长 `0.1`，输入步进 `1.0`，1 位小数，带正负号） |
| `edit::to_toml(&state, app)` / `edit::from_toml(text)` | `.komo` 配方序列化与带版本迁移的反序列化 |
| `History` | 内置撤销/重做历史栈 |

### 1.3 统一渲染调度（`komo_core::schedule::Scheduler`）

| 方法 | 用途 |
|---|---|
| `effective_size(&state)` | 查询构图后的有效画面像素尺寸（不含外扩边框） |
| `canvas_layout(&state)` | 查询构图后叠加外扩边框的完整 `BorderLayout`（含 `canvas_size` 与 `image_rect()`） |
| `crop_stage_layout(&state)` | 查询当前已加载照片的 `CropStageLayout` |
| `start(request)` / `step(gpu, job, clock)` / `render(gpu, request, clock)` | 整幅预览（默认构图零开销旁路；非恒等构图自动走后置线性重采样 + 边框 + 显示编码） |
| `render_region(gpu, seq, phase, state, full_canvas, region, clock)` | 100% 放大与局部视口渲染（按统一全局 `CompositionLayout` 采样） |
| `render_original(gpu, seq, phase, state, color_space, display, region)` | 原图对比（自动匹配构图几何与边框位置，避免对比时画面跳变） |
| `render_crop_preview(gpu, seq, phase, state, display, backdrop_linear, clock)` | 裁剪交互模式底图（内置 `UncroppedFilmedCache`，拖动水平校正与 90° 旋转几乎零胶片重算开销） |
| `render_tiled(gpu, seq, state, full_canvas, tile_size, clock, on_tile)` | 全分辨率无接缝分块导出（8 位 JPEG / 16 位 TIFF） |

---

## 2. 构图状态字段、单位、范围与默认值

| Rust 字段 | TOML 键（`[composition]`） | 类型 / 单位 | 有效范围 | 默认值 | 说明 |
|---|---|---|---|---|---|
| `crop` | `crop` | `[f64; 4]`（原片归一化 `[l, t, r, b]`） | `0.0 ≤ l < r ≤ 1.0`，`0.0 ≤ t < b ≤ 1.0`，全有限 | `[0.0, 0.0, 1.0, 1.0]` | 在转正原片坐标系中的外包归一化窗口 |
| `aspect` | `aspect` | `Option<Size>`（TOML/JSON 序列化为可选 `[w, h]`） | 省略 / `None` 表示自由；`Some` 时 `w > 0 && h > 0` | `None`（TOML 中省略） | 锁定宽高比（以构图后方向计） |
| `quarter_turns` | `quarter_turns` | `u8`（顺时针 90° 次数） | `0..=3` | `0` | `1` = 顺时针 90°，`2` = 180°，`3` = 逆时针 90° |
| `mirror_x` | `mirror_x` | `bool` | `false` / `true` | `false` | 水平镜像标志 |
| `straighten_degrees` | `straighten_degrees` | `f64`（度，顺时针为正） | `[-45.0, +45.0]`，有限数 | `0.0` | 水平校正细调角 |

> [!IMPORTANT]
> **水平镜像请始终调用 `Composition::flip_horizontal()`**，而非直接翻转 `mirror_x = !mirror_x`。因几何变换顺序为“先水平镜像再顺时针旋转 `quarter_turns * 90° + straighten_degrees`”，`flip_horizontal()` 会同步取反 `quarter_turns`（模 4）与 `straighten_degrees`，保证在已旋转或已拉直的当前视觉画面上执行的是**屏幕水平左右翻转**。

---

## 3. 五层坐标系与精确转换关系

1. **原片坐标（Source Space）**：
   - 外壳在解码导入原片时，**必须按 EXIF `Orientation` 一次性转正**（`komo-photo` / `komo-raw` / iOS `CIRAWFilter` 均在送入 `Scheduler::set_photo` 前完成），此后引擎与导出均视原片像素已为正向（`Orientation = 1`），绝不二次应用 EXIF 方向。
   - 坐标范围 `[0, source.width] × [0, source.height]`，像素中心在 `(x + 0.5, y + 0.5)`。
2. **构图有效区域坐标（Effective Image Space）**：
   - 经 `layout = comp.layout_or_full(source)` 求解得到满分辨率有效尺寸 `layout.image_size = (ew, eh)`。
   - 双向精确映射：
     - `src_pt = layout.image_to_source([ix, iy])`：`origin + ix * dx + iy * dy`
     - `img_pt = layout.source_to_image([sx, sy])`：`[(s - origin)·dx, (s - origin)·dy]`
3. **裁剪舞台坐标（Crop Stage Space，仅裁剪交互模式）**：
   - 由 `stage = comp.crop_stage_layout(source)` 给出旋转/镜像后的完整原片外接舞台尺寸 `stage.canvas_size`、归一化四角 `stage.photo_quad` 以及水平轴对齐的裁剪框归一化矩形 `stage.crop_rect = [u0, v0, u1, v1]`。
   - 交互拖拽时，客户端将指针相对拖拽起点的屏幕位移除以舞台显示宽高得到归一化 `[du, dv]`，直接调用 **`start_comp.apply_stage_drag(source, handle, [du, dv])`** 求解新构图（无累积误差，自动锚定对侧边/角并保证四角不越出原片边界）。
4. **最终输出画布坐标（Canvas Space，含边框）**：
   - `border_layout = border::compute_layout(layout.image_size, &state.border)`（或直接调用 `scheduler.canvas_layout(&state)`）。
   - 总输出尺寸：`border_layout.canvas_size`。
   - 有效照片在最终画布内的精确像素矩形：**`border_layout.image_rect() -> [x, y, w, h]`**。
   - 该 `image_rect` 既是 `GpuHistogram::record_in_rect` 的统计范围，也是未来日期印记、水印等叠加层的唯一锚定接口。
5. **预览纹理与视口坐标（Preview / Viewport Space）**：
   - `Rendered::geometry` 与 `Rendered::image_rect` 给出本次预览纹理实际对应的满画布源矩形与纹理内有效照片矩形；外壳仅负责把纹理按视口缩放/居中绘制到屏幕层（Metal / Vulkan / WebGPU）。

---

## 4. 查询有效尺寸与含边框输出尺寸

```rust
use komo_core::border;
use komo_core::edit::EditState;
use komo_core::pipeline::Size;

// 方式 A：纯计算（无需 Scheduler，适合文件列表、导出对话框、UI 尺寸读数）
let effective: Size = state.composition.effective_size(photo_size);
let border_layout = border::compute_layout(effective, &state.border);
let export_canvas: Size = border_layout.canvas_size;
let photo_rect_in_canvas: [u32; 4] = border_layout.image_rect();

// 方式 B：经已加载照片的 Scheduler 查询（语义完全一致）
let effective = scheduler.effective_size(&state).unwrap();
let border_layout = scheduler.canvas_layout(&state).unwrap();
```

---

## 5. 整幅预览、裁剪预览、100% 视口与原图对比

| 模式 | 推荐调用 | 关键注意点 |
|---|---|---|
| 常规整幅预览 | `scheduler.start(req)` + `scheduler.step(gpu, &mut job, clock)`（或 `scheduler.render`） | 默认构图零开销直接旁路；返回 `Rendered::image_rect` 供 `GpuHistogram::record_in_rect` 统计有效画面（自动排除边框与被裁区） |
| 放大后的局部视口 | `scheduler.render_region(gpu, seq, phase, &state, full_canvas, region, clock)` | 100% 时 `full_canvas` 取 `canvas_layout(&state).canvas_size`；介于适应和 100% 之间时取它等比缩小后的尺寸，带边框时照片按画布反推，取整可能差 1 px，外壳按返回的 `geometry` 落位；`region` 是最终含边框画布坐标系下的可见子矩形 |
| 原图对比 | `scheduler.render_original(gpu, seq, phase, &state, &color_space, display, region)` | 引擎自动走与正常预览一致的构图重采样与边框占位，对比切换零位置/尺寸跳变 |
| 裁剪交互模式底图 | `scheduler.render_crop_preview(gpu, seq, phase, &state, display, backdrop_linear, clock)` | `backdrop_linear` 为线性 Rec.2020/sRGB 中性衬底色。**重要性能技巧**：用户仅拖动裁剪框或切换比例时（`quarter_turns`、`mirror_x`、`straighten_degrees` 与调色均未变），**无需重调 `render_crop_preview`**，直接复用当前底图纹理，仅以 120 Hz 矢量重绘裁剪框；调整角度或旋转时命中引擎 `UncroppedFilmedCache`，单帧仅执行 `CompositionComposer(mode=2) + DisplayEncoder` |

---

## 6. 全分辨率分块导出与有界内存

```rust
use komo_core::chain::{self, EXPORT_TILE_SIZE};
use komo_core::export_encode::{ExportBitDepth, ExportSpace};
use komo_core::schedule::RequestClock;

let effective = state.composition.effective_size(photo_size);
let full_canvas = komo_core::border::compute_layout(effective, &state.border).canvas_size;

let mut exp = chain::export_scheduler(device, library.clone(), ExportSpace::DisplayP3, ExportBitDepth::Bit8);
exp.set_photo(gpu, photo_texture, &color_space);
exp.set_photo_seed(photo_seed);

let cancel = RequestClock::new();
let seq = cancel.issue();
let finished = exp.render_tiled(gpu, seq, &state, full_canvas, EXPORT_TILE_SIZE, &cancel, |tile| {
    // 将 tile.texture 中 [tile.core_offset .. +tile.core_size] 写入成品缓冲的 tile.origin 处
});
```

- **块间无缝**：`render_tiled` 全局只求解一次 `CompositionLayout`，每个输出块独立计算源图扩展窗口 + 邻域 halo（含 Lanczos-3 采样半径 + 散射/DIR 核半径），不会产生分块接缝、错位或黑边。
- **峰值显存约束（移动端 Jetsam 防护）**：整幅高分辨率源图只存一份在 GPU，分块期间按 `comp_layout.max_tiled_source_core(source, tile_size)` 固定分配单块中间纹理缓冲并复用（48 MP 导出不会额外分配第二张整幅高清纹理）。在移动端内存紧缺设备上可将 `tile_size` 设为 `512`（默认 `EXPORT_TILE_SIZE = 1024`）以进一步降低峰值显存。
- **导出 EXIF**：导出的像素已经包含原片 EXIF 转正与构图旋转，写出文件时 EXIF `Orientation` 固定写 `1`。

---

## 7. 保存、恢复、迁移与跨照片风格边界

- **格式版本**：`komo_core::edit::FORMAT_VERSION = 13`。
- **保存**：调用 `edit::to_toml(&state, app_version)`，自动写出 `format = 13` 及 `[composition]` 段（`aspect` 为 `None` 时省略该键）。
- **读取与向后兼容**：调用 `edit::from_toml(text)`：
  - `format = 1..=12` 的旧配方自动无损迁移，`composition` 自动填充默认完整构图（`[0.0, 0.0, 1.0, 1.0]`，无旋转/镜像/校正），不改变既有照片成像结果；
  - `format = 13` 完整恢复裁剪、比例、旋转、镜像与水平校正。
- **跨照片复制 / 粘贴调色风格**：
  - 复制时调用 `state.stripped_for_style_copy()`（自动清零 `film.base_exposure` 并复位 `composition`）；
  - 粘贴时调用 `current_state.apply_style(&pasted_state)`（保留目标照片的 `film.base_exposure`、`film.exposure` 与 `composition`）。
- **切换胶片 / 相纸 / 画幅 / 边框**：仅修改对应子结构体，**绝不重置 `state.composition`**。
- **复位构图**：调用 `state.reset_composition()`，仅恢复构图字段并保留全部调色参数。
- **撤销历史**：一次裁剪模式会话从进入至「确认」只调用一次 `History::commit`；点击「取消」直接恢复进入前的完整 `EditState` 快照，不向 `History` 追加记录。

---

## 8. 非法输入与不支持配方版本的处理

1. **配方读取失败不覆盖（D-18）**：
   - `edit::from_toml` 遇到 `format > FORMAT_VERSION` 返回 `Err(FileError::NewerFormat { found })`（稳定错误码 `"edit.file.newer_format"`）；
   - 遇到非法坐标（如 `NaN`、`Inf`、越界 `[0, 1]`、`left >= right`、`quarter_turns > 3`、`|straighten_degrees| > 45.0`、`aspect` 含 `0`）返回 `Err(FileError::InvalidParam(_))`（稳定错误码 `"edit.invalid_param"`）。
   - 外壳遇到 `NewerFormat` 或损坏文件时，**严禁覆写原 `.komo` 文件**，应按只读/锁定态处理并提示用户。
2. **运行时防御**：
   - 交互参数更新前经 `STRAIGHTEN.snap(deg)` 夹紧至 `[-45.0, 45.0]`；
   - 渲染器内部使用 `comp.layout_or_full(source)` 安全降级，即便面对极端小图或异常构图也绝不 panic 或产生 0 尺寸纹理。

---

## 9. 物理画幅、颗粒、光晕与自动测光不变性保障

- **管线位置（D-46）**：构图重采样位于线性 Rec.2020 空间的 **`PrintStage` 之后、`BorderComposer` / `DisplayEncoder` / `ExportEncoder` 之前**。
- **胶片物理不变性**：`InputTransform → NegativeStage → PrintStage` 始终在以**完整原片坐标与 `virtual_source_size`** 为基准的扩展源图补丁上执行：
  - `pixel_um` 按完整原片与物理画幅 `film.frame`（如 135 / 6×7）计算，**裁剪绝不改变画幅、颗粒物理尺寸与随机序列位置**；
  - 光晕低频图按完整原片生成，散射与 DIR 邻域读取裁剪边界外的真实原片像素，边缘不会出现异常光晕截断；
  - `photo_seed` 基于完整原片指纹计算，不因裁剪而变化。
- **自动测光不变性**：`film.base_exposure` 仅在首次打开无配方原片时对完整原片测算一次；任何裁剪、旋转、拉直或复位构图操作均**不得触发自动重新测光**。

---

## 10. 对已有 `Composition` 接口的兼容性说明

相较提交 `2b653c0` 中首期落地的 `komo_core::composition` 几何模块（移动端已接入）：

- **100% 向后兼容，零破坏性变更**：原有 `Composition` 结构体 5 个字段名与类型（`crop: [f64; 4]`、`mirror_x: bool`、`quarter_turns: u8`、`straighten_degrees: f64`、`aspect: Option<Size>`）、`CompositionLayout` 字段（`image_size`、`origin`、`dx`、`dy`）及原有方法（`rotate_clockwise`、`flip_horizontal`、`layout`、`image_to_source`、`source_to_image`）全部原样保留，语义无变化。
- **纯增量新增**：新增 `Serialize`/`Deserialize` 派生（`aspect` 序列化为可选 `[u32; 2]`）、`AspectPreset`、`CropHandle`、`CropStageLayout`、`SourceSamplePlan`、`CompositionComposer` 以及第 1 节所列辅助方法与 `Scheduler` 渲染接口。移动端升级引擎依赖后无需修改既有几何调用代码即可无缝编译并逐步接入新能力。

---

## 11. 建议的移动端 FFI 能力清单

未来在移动端私有仓库封装纯 C ABI FFI 时，建议围绕以下最小闭环暴露接口（所有参数均用纯值 / C 结构体 / JSON 传递，不暴露内部 Rust 指针细节）：

1. **构图几何查询与交互（纯 CPU，微秒级、同步无锁）**：
   - `komo_crop_stage_layout(source_w, source_h, comp) -> CropStageLayoutC`（返回 `canvas_size`、`photo_quad`、`crop_rect`、`effective_size`）
   - `komo_crop_apply_drag(source_w, source_h, start_comp, handle, du, dv) -> CompositionC`
   - `komo_crop_set_aspect(source_w, source_h, comp, preset_id, portrait) -> CompositionC`
   - `komo_crop_toggle_orientation(source_w, source_h, comp) -> CompositionC`
   - `komo_crop_rotate(comp, clockwise) -> CompositionC`
   - `komo_crop_flip_horizontal(comp) -> CompositionC`
   - `komo_effective_canvas_size(source_w, source_h, state) -> (effective_size, canvas_size, image_rect)`
2. **渲染模式切换（直连原生 `wgpu::Surface` 零拷贝上屏）**：
   - 常规预览：`render_frame`（自动走 `Scheduler::start/step` 与 `render_region`，返回 `image_rect` 供 `GpuHistogram` 回读 1,040 B）
   - 裁剪模式预览：`render_crop_preview(state, display_size, backdrop_linear)`（复用 `UncroppedFilmedCache` 支撑触控旋转/拉直 60–120 Hz 跟手；纯手势拖动裁剪框时不调此函数）
   - 原图对比：`render_original(state, display_size, optional_region)`
3. **分块导出与状态持久化**：
   - `export_tiled`：按 `effective_size → border_layout.canvas_size` 调用 `Scheduler::render_tiled`（可配置块大小 512 / 1024）
   - `state_to_toml` / `state_from_toml`（返回结构化错误码以严格区分 `edit.file.newer_format` 与 `edit.invalid_param`）
   - `state_strip_for_style_copy` / `state_apply_style`

---

## 12. 完整共享引擎调用示例与跨端确定性测试样例

### 12.1 完整 Rust 调用示例

```rust
use std::sync::Arc;
use komo_core::border;
use komo_core::chain::{self, EXPORT_TILE_SIZE};
use komo_core::composition::{AspectPreset, CropHandle};
use komo_core::display_encode::{ChannelOrder, DisplaySpace};
use komo_core::edit::{self, EditState, History};
use komo_core::export_encode::{ExportBitDepth, ExportSpace};
use komo_core::film::FilmLibrary;
use komo_core::input_transform::SourceColorSpace;
use komo_core::pipeline::{Gpu, Size};
use komo_core::schedule::{Phase, RenderRequest, RequestClock};

fn example_workflow(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    library: Arc<FilmLibrary>,
    photo_texture: wgpu::Texture,
    color_space: &SourceColorSpace,
    photo_seed: u32,
) {
    let gpu = Gpu { device, queue };
    let source = Size::new(photo_texture.width(), photo_texture.height());
    let clock = RequestClock::new();

    // 1. 初始化预览调度器与编辑历史
    let mut scheduler = chain::scheduler(device, library.clone(), DisplaySpace::DisplayP3, ChannelOrder::Bgra);
    scheduler.set_photo(gpu, photo_texture.clone(), color_space);
    scheduler.set_photo_seed(photo_seed);
    let mut history = History::new(EditState::default());

    // 2. 进入裁剪交互：选 16:9 横向 → 微调 4.5° → 拖动平移 → 渲染裁剪预览底图
    let mut draft = history.current().clone();
    let ori = draft.composition.oriented_source_size(source);
    let ratio = AspectPreset::Ratio16x9.ratio_for(ori, false);
    draft.composition = draft.composition.with_aspect(source, ratio);
    draft.composition.straighten_degrees = 4.5;
    draft.composition = draft.composition.apply_stage_drag(source, CropHandle::Move, [0.02, -0.01]);

    let _stage = draft.composition.crop_stage_layout(source);
    let _crop_preview = scheduler.render_crop_preview(
        gpu,
        clock.issue(),
        Phase::Interactive,
        &draft,
        Size::new(1280, 800),
        [0.02, 0.02, 0.02],
        &clock,
    );

    // 3. 确认构图：记 1 条历史、序列化为 .komo v13 并渲染正式预览
    history.commit(draft.clone());
    let toml = edit::to_toml(&draft, "1.0.0").unwrap();
    let reloaded = edit::from_toml(&toml).unwrap();
    assert_eq!(reloaded.format, edit::FORMAT_VERSION);
    assert_eq!(reloaded.state, draft);

    let _preview = scheduler.render(
        gpu,
        RenderRequest {
            seq: clock.issue(),
            phase: Phase::Settled,
            state: draft.clone(),
            display: Size::new(1280, 800),
        },
        &clock,
    );

    // 4. 全分辨率分块导出
    let effective = draft.composition.effective_size(source);
    let full_canvas = border::compute_layout(effective, &draft.border).canvas_size;
    let mut exporter = chain::export_scheduler(device, library, ExportSpace::DisplayP3, ExportBitDepth::Bit8);
    exporter.set_photo(gpu, photo_texture, color_space);
    exporter.set_photo_seed(photo_seed);
    let finished = exporter.render_tiled(
        gpu,
        clock.issue(),
        &draft,
        full_canvas,
        EXPORT_TILE_SIZE,
        &clock,
        |_tile| {
            // 读回或拷贝 tile 核心区域写入输出缓冲
        },
    );
    assert!(finished);
}
```

### 12.2 跨端确定性测试样例（可供桌面 / Web / 移动端 FFI 复用验证）

下列样例由 `komo_core::composition::tests::integration_contract_reference_vectors` 自动化回归锁定，各端绑定层可直接断言逐值一致：

| 样例 | 原片 `source` | 输入 `Composition` | 预期 `effective_size` | 关键几何断言 |
|---|---|---|---|---|
| **V1 · 默认恒等** | `6000×4000` | `Composition::default()` | `6000×4000` | `is_identity_for == true`，`image_to_source([100.5, 200.5]) == [100.5, 200.5]` |
| **V2 · 纯精确裁剪** | `6000×4000` | `crop = [0.1, 0.2, 0.9, 0.8]` | `4800×2400` | `is_exact_grid() == true`，`origin == [600.0, 800.0]`，`dx == [1.0, 0.0]`，`dy == [0.0, 1.0]` |
| **V3 · 顺时针 90° + 1:1** | `6000×4000` | `crop = [0.1, 0.0, 0.9, 1.0]`，`quarter_turns = 1`，`aspect = Some(1×1)` | `4000×4000` | `is_exact_grid() == true`，`dx == [0.0, -1.0]`，`dy == [1.0, 0.0]` |
| **V4 · 90° 后屏幕水平镜像** | `6000×4000` | 起点 `quarter_turns = 1, straighten = 10.0` 调用 `flip_horizontal()` | 仍保持合法旋转尺寸 | `mirror_x == true`，`quarter_turns == 3`，`straighten_degrees == -10.0` |
| **V5 · 65:24 宽幅 + 水平校正** | `6000×4000` | `with_aspect(65×24)` + `straighten_degrees = 12.0` | `3894×1437` | `is_exact_grid() == false`；输出四角经 `image_to_source` 全部严格落在 `[0, 6000] × [0, 4000]` 内 |
| **V6 · v12 旧配方自动迁移** | 任意 | `format = 12` 且无 `[composition]` 段 | 等于原片尺寸 | `edit::from_toml` 成功返回 `format = 12`，`state.composition == Composition::default()` |
| **V7 · 高版本配方保护** | 任意 | `format = 99` | — | `edit::from_toml` 返回 `Err(FileError::NewerFormat { found: 99 })`，错误码 `"edit.file.newer_format"` |
