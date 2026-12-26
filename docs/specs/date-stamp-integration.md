# `komo-core` 胶片日期印记跨端接入契约（`CAM-04`）

本文件面向所有接入共享引擎 `komo-core` 的外壳端（桌面端、Web 端以及独立私有仓库 `komo-mobile` 内的 iOS / Android / HarmonyOS 等原生移动端），作为 `docs/specs/date-stamp.md` 的工程接入契约文档。本文仅描述公开的 `komo-core` Rust 接口、数据约定、跨端确定性测试向量与通用集成模式，不含任何平台私有实现。

---

## 1. 公开 Rust 类型、方法及完整调用示例

所有外壳端均直接复用 `komo-core::date_stamp` 与 `Scheduler` 的同一份时间校验、格式化、七段字形 SDF、自适应布局与线性 Rec.2020 光学合成实现，严禁在客户端另写日期绘制或字体渲染副本（D-03 / D-04 / D-48）。

### 1.1 日期印记核心符号（`komo_core::date_stamp`）

| 公开符号 | 用途 |
|---|---|
| `DateStampMode` | 印记模式枚举：`Off`（默认）、`Date`（经典日期）、`DateTime`（日期+24小时制时间）；提供 `ALL`、`id()`、`from_id(&str)`、`is_enabled()` |
| `DateStamp` | 可序列化的 `[date_stamp]` 编辑状态子结构（含 `pub mode: DateStampMode`、`is_default()`） |
| `CaptureDateTime` | 经公历与 24 小时制严格校验的拍摄当地墙钟时间（`year`/`month`/`day`/`hour`/`minute`/`second`）；提供 `new(...)`、`parse_exif(&str)`、`from_exif_fields(date_time_original, offset_time_original)`、`format_stamp(mode)`、`format_display()` |
| `DateStampPlan` | 给定有效照片尺寸 `image_size`、模式与 `CaptureDateTime` 求解得到的完整布局与渲染计划（`text`、`digit_height`、`text_origin`、`text_size`、`bbox`、`glyphs`），提供 `build(...)`、`intersects_region(origin, size)`、`bbox_in_canvas(image_offset)` |
| `DateStampComposer` | 单遍线性 Rec.2020 GPU 计算合成器（`Scheduler` 内自动惰性创建与复用，外部亦可直接用于单测） |
| `is_leap_year(year)` / `days_in_month(year, month)` | 公历闰年与月末天数辅助函数 |

### 1.2 编辑状态与配方（`komo_core::edit`）

| 公开符号 | 用途 |
|---|---|
| `FORMAT_VERSION` (`14`) | 当前 `.komo` 配方版本号（支持自动读取迁移 v1–v13） |
| `EditState` | 完整单张编辑状态，新增 `pub date_stamp: DateStamp`（同时 re-export `DateStamp` / `DateStampMode`） |
| `EditState::stripped_for_style_copy()` | 剥离照片级字段（`film.base_exposure`、`composition`），保留 `date_stamp.mode` 风格开关；具体拍摄时间不在 `EditState` 中，天然不传播 |
| `EditState::apply_style(&style)` | 套用外部调色与 `date_stamp.mode`，保留目标照片自身的 `base_exposure`、`exposure`、`composition` 及自身拍摄时间 |
| `edit::to_toml(&state, app)` / `edit::from_toml(text)` | `.komo` v15 序列化与 v1–v15 兼容读取 |

### 1.3 渲染调度与直方图（`komo_core::schedule`、`komo_core::histogram`）

| 公开符号 | 用途 |
|---|---|
| `Scheduler::set_capture_time(Option<CaptureDateTime>)` | 在 `set_photo` 之后为当前照片注入真实拍摄当地墙钟时间；传 `None` 表示缺可信时间（不生成印记） |
| `Scheduler::capture_time() -> Option<CaptureDateTime>` | 查询当前照片已注入的拍摄时间 |
| `Rendered::date_stamp_rect: Option<[u32; 4]>` | 整幅渲染时返回日期印记在输出纹理坐标系中的包围盒 `[x, y, w, h]`（已计入边框偏移）；关闭、缺时间、原图对比或裁剪模式为 `None` |
| `GpuHistogram::record_in_rect_excluding(..., rect, exclude)` | 统计有效画面 `rect` 并排除 `exclude = rendered.date_stamp_rect`，防止高亮琥珀橙数字污染原图曝光直方图与高光溢出红点 |

### 1.4 完整 Rust 调用示例

```rust
use std::sync::Arc;
use komo_core::border;
use komo_core::chain::{self, EXPORT_TILE_SIZE};
use komo_core::date_stamp::{CaptureDateTime, DateStampMode};
use komo_core::display_encode::{ChannelOrder, DisplaySpace};
use komo_core::edit::{self, EditState};
use komo_core::export_encode::{ExportBitDepth, ExportSpace};
use komo_core::film::FilmLibrary;
use komo_core::histogram::GpuHistogram;
use komo_core::input_transform::SourceColorSpace;
use komo_core::pipeline::{Gpu, Size};
use komo_core::schedule::{Phase, RenderRequest, RequestClock};

fn example_date_stamp_flow(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    library: Arc<FilmLibrary>,
    photo_texture: wgpu::Texture,
    color_space: &SourceColorSpace,
    photo_seed: u32,
    capture_time: Option<CaptureDateTime>,
) {
    let gpu = Gpu { device, queue };
    let source = Size::new(photo_texture.width(), photo_texture.height());
    let clock = RequestClock::new();

    // 1. 预览调度：set_photo 后立即注入 photo_seed 与 capture_time
    let mut scheduler =
        chain::scheduler(device, library.clone(), DisplaySpace::DisplayP3, ChannelOrder::Bgra);
    scheduler.set_photo(gpu, photo_texture.clone(), color_space);
    scheduler.set_photo_seed(photo_seed);
    scheduler.set_capture_time(capture_time);

    let mut state = EditState::default();
    state.date_stamp.mode = DateStampMode::Date;

    // 2. 整幅预览 + 排除日期印记区的实时直方图（1,040 B 回读）
    let rendered = scheduler
        .render(
            gpu,
            RenderRequest {
                seq: clock.issue(),
                phase: Phase::Settled,
                state: state.clone(),
                display: Size::new(1280, 960),
            },
            &clock,
        )
        .unwrap();

    let histogram = GpuHistogram::new(device);
    let mut enc = device.create_command_encoder(&Default::default());
    histogram.record_in_rect_excluding(
        gpu,
        &mut enc,
        &rendered.texture,
        ChannelOrder::Bgra,
        Some(rendered.image_rect),
        rendered.date_stamp_rect,
    );
    queue.submit([enc.finish()]);

    // 3. 全分辨率分块导出（同样注入 capture_time；无边框仅右下角 1–3 块运行日期合成）
    let effective = state.composition.effective_size(source);
    let full_canvas = border::compute_layout(effective, &state.border).canvas_size;
    let mut exporter =
        chain::export_scheduler(device, library, ExportSpace::DisplayP3, ExportBitDepth::Bit8);
    exporter.set_photo(gpu, photo_texture, color_space);
    exporter.set_photo_seed(photo_seed);
    exporter.set_capture_time(capture_time);
    let finished = exporter.render_tiled(
        gpu,
        clock.issue(),
        &state,
        full_canvas,
        EXPORT_TILE_SIZE,
        &clock,
        |_tile| {
            // 写入成品缓冲
        },
    );
    assert!(finished);

    // 4. 保存 .komo v15 配方
    let toml = edit::to_toml(&state, "1.0.0").unwrap();
    let reloaded = edit::from_toml(&toml).unwrap();
    assert_eq!(reloaded.state, state);
}
```

---

## 2. 日期印记模式、默认值及稳定标识

| Rust 枚举 | 稳定 ID / TOML 值 | C ABI 建议整数值 | 默认值 | 示例输出（`2026-12-13 16:28:09`） |
|---|---|---|---|---|
| `DateStampMode::Off` | `"off"` | `0` | **是** | 不输出（零开销旁路） |
| `DateStampMode::Date` | `"date"` | `1` | 否 | `'26 12 13` |
| `DateStampMode::DateTime` | `"date_time"` | `2` | 否 | `'26 12 13  16:28` |

---

## 3. 拍摄日期时间的输入格式及校验规则

- **结构化构造**：`CaptureDateTime::new(year, month, day, hour, minute, second) -> Option<CaptureDateTime>`
  - `year` ∈ `1900..=9999`
  - `month` ∈ `1..=12`
  - `day` ∈ `1..=days_in_month(year, month)`（精确判断公历闰年：`2000`/`2024` 闰年 2 月 29 天，`1900`/`2025`/`2100` 平年 2 月 28 天）
  - `hour` ∈ `0..=23`（24 小时制），`minute` ∈ `0..=59`，`second` ∈ `0..=59`
- **字符串解析**：`CaptureDateTime::parse_exif(raw: &str) -> Option<CaptureDateTime>`
  - 支持标准 EXIF `"YYYY:MM:DD HH:MM:SS"`、连字符写法 `"YYYY-MM-DD HH:MM:SS"`、ISO 8601 `"YYYY-MM-DDTHH:MM:SS[.fff][Z|±HH:MM|±HHMM|±HH]"`；
  - 存在时区后缀（如 `+08:00`、`-05:00`、`Z`）时仅校验后缀语法与范围（`±14:00` 内），**绝不做时区换算**，始终保留拍摄地当地墙钟时间；
  - 自动拒绝 `"0000:00:00 00:00:00"`、空白占位、缺时间部分、非法日期（`2025:02:29`、`2026:04:31`）、`24:00:00` 及尾随乱码。
- **严禁静默替代**：没有可信原始拍摄时间时必须传入 `None`，严禁用当前系统时间、导入时间、导出时间、编辑时间（如 IFD0 `DateTime` / `ModifyDate`）或文件修改时间替代；引擎绝不调用系统时钟。

---

## 4. 相机快门时间如何传入引擎（移动端拍照）

1. 用户在移动端按下快门捕获照片（RAW / DNG / HEIC / JPEG）瞬间，App 使用系统本地日历（`Calendar.current` / 当地 `TimeZone.current`）拆解该瞬间的当地墙钟分量 `(year, month, day, hour, minute, second)`；
2. 同步将相同当地时间写入落盘照片的 EXIF `DateTimeOriginal`（及当前 `OffsetTimeOriginal`），确保日后在桌面端、Web 端或更换时区重新打开该照片时印记完全一致；
3. 构造 `CaptureDateTime::new(year, month, day, hour, minute, second)`，在实时相机取景预览（如需实时预览）和快门后后台自动冲印 `Scheduler::set_capture_time(Some(dt))` 中显式传入。

---

## 5. 导入照片 EXIF 时间如何传入引擎

1. 从照片元数据中读取 EXIF `DateTimeOriginal`（Tag `0x9003`，iOS `kCGImagePropertyExifDateTimeOriginal`）与可选 `OffsetTimeOriginal`（Tag `0x9011`）；
2. 统一调用 `CaptureDateTime::from_exif_fields(date_time_original, offset_time_original)`（返回 `Option<CaptureDateTime>`）；
3. 在调用 `Scheduler::set_photo(...)` 之后，立即调用 `Scheduler::set_capture_time(capture_time)`；
4. 若返回 `None`：依然正常打开照片与执行全部调色/导出，仅不生成日期印记并在 UI 向用户说明缺少拍摄时间。

---

## 6. 自动冲印、预览、局部视口与导出调用方法

| 场景 | 调用要点 | 印记行为 |
|---|---|---|
| **后台自动冲印（移动端拍后出片）** | `exporter.set_photo(...)` → `set_photo_seed(...)` → `set_capture_time(shutter_dt)` → `render_tiled(...)` | 与暗房预览/导出 100% 像素一致 |
| **常规整幅预览** | `scheduler.start` + `step` / `scheduler.render` | 切换模式命中 `FilmedFrameCache`（0 ms 胶片重算）；返回 `Rendered::date_stamp_rect` 供 `GpuHistogram::record_in_rect_excluding` |
| **100% 放大与局部视口** | `scheduler.render_region(...)` | 仅当视口与 `DateStampPlan::bbox` 相交时执行合成，全局坐标无跳变 |
| **全分辨率分块导出** | `exporter.render_tiled(..., full_canvas, tile_size, ...)` | 48 MP 导出仅右下角 1–3 个相交块运行日期合成，跨块零接缝、零重复、零截断 |
| **原图对比** | `scheduler.render_original(...)` | 自动隐藏日期印记（`date_stamp_rect = None`） |
| **裁剪交互模式底图** | `scheduler.render_crop_preview(...)` | 自动隐藏日期印记，退出裁剪后自动按新有效画幅重定位 |
| **换照片** | `scheduler.set_photo(...)` | 引擎自动清空 `capture_time = None`，严防残留上一张照片时间 |

---

## 7. 构图有效区域及边框定位规则

- 日期印记位于 **`CompositionComposer` 之后、`BorderComposer` 之前**，锚定于有效照片区域 `effective_size = state.composition.effective_size(source)`（等价于 `BorderLayout::image_rect()` 的宽与高）；
- 裁剪、90° 旋转、水平镜像与 ±45° 水平校正后，数字始终**正向、水平、固定位于最终有效画面右下方**；
- `DateStampPlan::bbox` 严格钳位在 `[0, effective_w] × [0, effective_h]` 内，**绝不越入外扩边框区域，也不会被边框遮挡**；
- 叠加边框后，印记在最终输出画布中的位置为 `plan.bbox_in_canvas(border_layout.image_offset)`，完全落于 `border_layout.image_rect()` 内部。

---

## 8. `.komo` 配方版本、迁移及错误处理

- **格式版本**：`komo_core::edit::FORMAT_VERSION = 14`，新增 `[date_stamp]` 节（`mode = "off" | "date" | "date_time"`）。
- **向后兼容（v1–v13 → v14）**：旧配方缺省 `[date_stamp]` 自动取 `DateStamp { mode: DateStampMode::Off }`，保留全部历史构图、曲线、边框、自动测光与调色参数，无需手动迁移。
- **旧版读取器遇 v14 配方**：仅支持 `FORMAT_VERSION = 13` 的旧客户端调用 `edit::from_toml` 遇到 `format = 14` 时，会明确返回 `Err(FileError::NewerFormat { found: 14 })`（错误码 `"edit.file.newer_format"`），并遵循 D-18 拒绝覆盖原 `.komo` 文件。
- **非法模式值**：遇到未知模式（如 `mode = "custom"`）返回 `Err(FileError::Params(_))`（错误码 `"edit.file.params"`），严禁静默覆盖。

---

## 9. 风格复制时的日期隔离规则

- `EditState.date_stamp` **仅存模式开关**（`off` / `date` / `date_time`），**绝不存具体拍摄日期时间**；
- 跨照片复制风格调用 `src_state.stripped_for_style_copy()`，粘贴调用 `dst_state.apply_style(&copied)`：
  - 目标照片获得复制来的日期印记模式开关（例如开启经典日期）；
  - 目标照片渲染时使用其**自身**通过 `Scheduler::set_capture_time` 注入的拍摄时间；
  - 若目标照片缺少可信拍摄时间，则不生成印记并提示缺失拍摄时间，**绝不会把来源照片的拍摄日期带入目标照片**。

---

## 10. 移动端 C ABI 建议暴露的接口

在独立私有仓 `komo-mobile` 的 `komo-mobile-ffi` 中，建议以极简纯值 C ABI 暴露以下能力：

```c
// 日期印记模式：0 = off, 1 = date, 2 = date_time
typedef uint8_t KomoDateStampMode;

// 经校验的拍摄当地墙钟时间（has_value == 0 表示无有效时间）
typedef struct {
    uint8_t  has_value;
    uint16_t year;    // 1900..=9999
    uint8_t  month;   // 1..=12
    uint8_t  day;     // 1..=31
    uint8_t  hour;    // 0..=23
    uint8_t  minute;  // 0..=59
    uint8_t  second;  // 0..=59
} KomoCaptureDateTime;

// 1. 解析并校验 EXIF DateTimeOriginal 字符串（内部调 CaptureDateTime::from_exif_fields）
KomoCaptureDateTime komo_parse_exif_capture_time(
    const char *date_time_original,
    const char *offset_time_original // 可为 NULL
);

// 2. 格式化预览文案（供 UI 预览槽直接显示，返回写入字节数；无效或 Off 返回 0）
size_t komo_format_date_stamp(
    KomoCaptureDateTime capture_time,
    KomoDateStampMode mode,
    char *out_buf,
    size_t out_cap
);

// 3. 向渲染会话 / 导出会话注入照片拍摄时间（在 set_photo 之后调用）
void komo_session_set_capture_time(
    KomoSession *session,
    KomoCaptureDateTime capture_time
);

// 4. 在 EditStateC / JSON 中读写 date_stamp.mode，渲染输出元数据附带
//    date_stamp_rect[4]（全 0 表示无印记），直方图内部自动传给 record_in_rect_excluding。
```

---

## 11. 与前一版本 `EditState`（v13）的差异及移动端升级必同步清单

> [!IMPORTANT]
> 移动端仓库 `komo-mobile` 将 `komo-core` 升级到本提交后，以下变动会**直接影响 Rust 编译或运行期行为**，第二阶段必须逐项同步：

1. **`EditState` 新增公开字段 `pub date_stamp: DateStamp`（破坏结构体字面量初始化）**：
   - 凡在 `komo-mobile-ffi` 中未使用 `..EditState::default()` 的 `EditState { ... }` 字面量构造处，需补齐 `date_stamp: DateStamp::default()`（或改用 `..Default::default()`）；
   - 若移动端 FFI 有镜像 C 结构体或 JSON DTO 映射 `EditState`，需同步补齐 `date_stamp.mode` 字段。
2. **`Rendered` 新增公开字段 `pub date_stamp_rect: Option<[u32; 4]>`**：
   - 仅读取 `Rendered` 字段的调用方零影响；若存在完整解构 `let Rendered { ... } = r;`，需补上 `date_stamp_rect` 或 `..`；
   - 建议立即将直方图调用从 `GpuHistogram::record_in_rect(..., Some(r.image_rect))` 升级为 `GpuHistogram::record_in_rect_excluding(..., Some(r.image_rect), r.date_stamp_rect)`。
3. **配方版本号升级 `FORMAT_VERSION: 13 -> 14`**：
   - 移动端如有硬编码断言 `FORMAT_VERSION == 13` 的测试或版本文案，需更新为 `14`；v1–v13 旧配方无需修改即可继续读取。
4. **生命周期调用补齐**：
   - 在移动端实时预览、相册导入编辑、后台自动冲印与成片导出四条链路中，`Scheduler::set_photo(...)` 之后务必同步调用 `Scheduler::set_capture_time(...)`（因为 `set_photo` 会自动将 `capture_time` 清零）。

---

## 12. 跨端确定性测试向量（可供桌面 / Web / 移动端 FFI 直接复用）

下列向量由 `komo_core::date_stamp::tests` 自动化回归锁定，各端绑定层可直接断言逐值一致：

| 向量 | 输入 | 预期输出 / 断言 |
|---|---|---|
| **D1 · 标准日期与时间格式** | `date_time_original = "2026:12:13 16:28:09"`, `offset = "+08:00"` | `Date` → `"'26 12 13"`；`DateTime` → `"'26 12 13  16:28"`（日期与时间之间两个空格）；`Off` → `None` |
| **D2 · 跨年与午夜/23:59** | `2025:12:31 23:59:59` 与 `2026:01:01 00:00:00` | 分别为 `"'25 12 31"` / `"'25 12 31  23:59"` 与 `"'26 01 01"` / `"'26 01 01  00:00"` |
| **D3 · 世纪闰年与非闰年** | `2000:02:29 00:05:00`（合法）、`2024:02:29`（合法）、`1900:02:29`/`2025:02:29`（非法） | `2000-02-29` → `"'00 02 29"` / `"'00 02 29  00:05"`；平年 2/29 返回 `None` |
| **D4 · 跨时区墙钟不变性** | `2026:12:31 23:45:00` 分别配 `"+09:00"` 与 `"-05:00"`，及 ISO `2026-01-01T00:05:12+08:00` / `-0800` / `Z` | 均严格保留原墙钟时间，绝不因客户端本机时区跨天 |
| **D5 · 缺少/非法拍摄时间** | `None`、`""`、`"0000:00:00 00:00:00"`、`"2026:04:31 12:00:00"`、`"2026:12:13 24:00:00"` | 均返回 `None`；渲染输出与 `DateStampMode::Off` 逐位一致 |
| **D6 · 3:2 与 65:24 布局** | `dt = 2026-12-13 16:28:09`；`6000×4000` 与 `6500×2400` | `6000×4000`：`digit_height = 136.0 px`（`Date` 7 字形、`DateTime` 12 字形）；`6500×2400`：`digit_height = 81.6 px`，包围盒严守 `[0, W]×[0, H]` |
| **D7 · 构图 + 边框定位** | `6000×4000` 套 `BorderStyle::Paper` | `plan.bbox_in_canvas(layout.image_offset)` 100% 落在 `layout.image_rect()` 内，边框像素零污染 |
| **D8 · 旧配方 v13 迁移与高版本保护** | `format = 13`（无 `[date_stamp]`）与 `format = 15` | v13 成功返回 `date_stamp.mode == Off`；v15 返回 `Err(FileError::NewerFormat { found: 15 })` |
| **D9 · 跨照片风格复制隔离** | 源片 `DateTime` + `2026-12-13` 复制到目标片 `2024-05-01` 或无时间目标片 | 目标片获得 `mode = DateTime`，分别渲染 `'24 05 01  ...` 或不生成印记，绝不出现 `'26 12 13` |
| **D10 · 跨分块无缝渲染** | `320×240` 按 `64×64` 分块横竖切穿右下角数字与光晕（含构图与边框） | GPU 分块拼接 vs 整幅线性误差 `≤ 1.0e-5`，8 位编码差 `≤ 1` 码值 |

---

## 13. 已知限制与性能测量结果

### 13.1 已知限制（首发范围约定）
- 首发仅提供一种经过视觉精调的复古琥珀橙七段石英电子风格与三种状态（`off` / `date` / `date_time`），固定位于最终有效画面右下方，不支持自定义字体、颜色、位置或手动修改/伪造拍摄时间；
- 桌面端与 Web 端严格以 EXIF `DateTimeOriginal` 作为可信拍摄时间源，不包含 EXIF `DateTimeOriginal` 的截图或去除了 EXIF 的网图不生成印记。

### 13.2 性能与显存测量（Apple M1 Pro Metal，Release 实测）

`DateTime` 各项在 2026-12-13 测得，当时印的是 9 个字形；2026-12-26 补上年份后是 12 个，未重测。

- **默认关闭零开销**：`DateStampMode::Off` 或无拍摄时间时完全旁路，零管线创建、零额外显存、零帧时增加；
- **GPU / CPU 逐像素精度**：`Date` 最大通道绝对误差 `7.49e-6`、`DateTime` 最大误差 `2.48e-6`（阈值 `1.0e-4`）；64×64 跨分块接缝误差 `≤ 1.0e-5`（8 位编码差 `≤ 1`）；
- **`2560×1600` 预览（拖印放曝光，命中负片缓存）**：
  - 关闭（`Off`）：`p50 = 2.06 ms` / `p95 = 3.03 ms`
  - 经典日期（`Date`）：`p50 = 2.86 ms` / `p95 = 3.95 ms`（增幅仅 `+0.80 ms`）
  - 日期+时间（`DateTime`）：`p50 = 3.14 ms` / `p95 = 4.10 ms`（远优于 D-40 14 ms 引擎硬底线，满足 120 Hz 加分项）
- **`2560×1600` 切换日期模式（命中 `FilmedFrameCache`）**：`p50 = 1.68 ms` / `p95 = 1.79 ms`（0 ms 胶片重算）；
- **桌面 `--bench` 预览链路回归（2560×1600，拖负片曝光）**：链路合计 `p50 = 4.63 ms` / `p95 = 5.20 ms`（0% 超过 16 ms，双达 60 Hz 硬底线与 120 Hz 加分项，内存趋势 `+0.000 MiB/min`）；
- **高分辨率全链路分块导出（Portra 400 + Supra Endura，Display P3，8 位，`tile = 1024`）**：
  - **12 MP（`4000×3000`）**：`Off = 46.4 ms` vs `DateTime = 43.3 ms`（噪声内零退化）
  - **24 MP（`6000×4000`）**：`Off = 88.6 ms` vs `DateTime = 88.6 ms`（`Δ = -0.1 ms`）
  - **48 MP（`8064×6048`）**：`Off = 191.0 ms` vs `DateTime = 192.3 ms`（`Δ = +1.3 ms`，仅 `+0.68%`；48 块中仅右下角 1–2 块运行 `DateStampComposer`，零新增常驻全分辨率显存纹理）。
