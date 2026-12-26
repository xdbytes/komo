# 无损构图与单张裁剪（`komo-core::composition` v1 · EDIT-01）

> 状态：**已定稿（2026-12-13，D-46）**。对应代码模块 `crates/komo-core/src/composition/`（几何 `mod.rs`、f64 参考 `reference.rs`、GPU 着色器 `composition.wgsl` + `gpu.rs`、验证测试 `tests.rs`），编辑状态 `EditState format = 13`。面向移动端与外部外壳的独立接入说明见 [composition-integration.md](composition-integration.md)。

---

## 1. 坐标约定与操作

- **输入坐标系**：解码器按 EXIF 方向一次性转正后的完整原片（`Orientation = 1`）。左上角为原点 `(0, 0)`，向右、向下为正，像素边界范围为 `[0, W] × [0, H]`，像素 `(i, j)` 的中心为 `(i + 0.5, j + 0.5)`。
- **构图状态 `Composition`**（沿用既有公开字段以保持三端兼容）：
  - `crop: [f64; 4]`：原片归一化裁剪窗口 `[left, top, right, bottom]`，满足有限、`0 ≤ left < right ≤ 1`、`0 ≤ top < bottom ≤ 1`；各边乘对应原片尺寸后四舍五入至最近整数，取整后宽或高不足 1 px 时 `layout` 返回 `None`。默认值 `[0.0, 0.0, 1.0, 1.0]`。
  - `mirror_x: bool`：是否先沿原片窗口水平镜像，默认 `false`。
  - `quarter_turns: u8`：在镜像后顺时针旋转的直角数（`0..=3`），默认 `0`。
  - `straighten_degrees: f64`：在当前画面上顺时针水平校正的残角，范围 `[-45.0, +45.0]`（单位度），默认 `0.0`。
  - `aspect: Option<Size>`：最终输出有效画面的目标宽高比（如 `1:1`、`3:2`、`4:3`、`4:5`、`16:9`、`65:24` 或原图约简比例），`None` 表示自由裁剪。非空时要求 `width > 0 && height > 0`。
- **操作语义**：
  - 以窗口中心为轴，先左右镜像，再顺时针旋转 `quarter_turns × 90°`，最后在当前画面顺时针校正 `straighten_degrees`。
  - `rotate_clockwise()` / `rotate_counterclockwise()`：调整 `quarter_turns` 并同步交换非空 `aspect` 的宽高，不改写 `crop`（画面内容整体随转）。
  - `flip_horizontal()`：在当前画面上做水平镜像，同时反转 `mirror_x`、取反旋转方向（`(4 - quarter_turns) % 4`）与 `straighten_degrees`。
  - `reset()`：恢复 `Composition::default()`（完整原图）。
  - `apply_stage_drag(source, handle, [du, dv])` / `apply_stage_zoom(source, factor, [fx, fy])`：供三端取景窗裁剪交互共用的无累积误差求解器。前者求解八向手柄缩放与底图平移（取景窗拖底图时传入 `[-du, -dv]`），后者以当前裁剪框内归一化锚点 `[fx, fy]` 按底图缩放倍率 `factor` 收缩/扩大裁剪框，严格保持宽高比、最小边长与原片边界不越界（含 90° 旋转、镜像与水平校正）。
- **有效矩形求解 `Composition::layout(source)`**：
  - 令直角旋转后的窗口为 `(A, B)`，在其中按给定 `aspect` 取最大居中矩形 `(w_0, h_0)`（`aspect = None` 时取 `(A, B)`）。
  - 设 `c = |cos θ|`、`s = |sin θ|`（`θ = straighten_degrees`）。为保证四角严格落在原窗口内、零黑边，统一缩放：
    $$k = \min\!\left(1,\; \frac{A}{c \cdot w_0 + s \cdot h_0},\; \frac{B}{s \cdot w_0 + c \cdot h_0}\right)$$
  - 有效输出尺寸为 `(⌊k · w_0⌋, ⌊k · h_0⌋)`，任一边 `< 1` 返回 `None`。
  - 逆变换基向量 `dx = [sign · c_q, -s_q]`、`dy = [sign · s_q, c_q]`（其中 `sign = mirror_x ? -1 : 1`，`(c_q, s_q)` 合并直角精确置换与 `sin/cos(θ)`，整直角绝不靠 `sin(π)` 逼近）。
  - 原点 `origin = [left + (width - w·dx[0] - h·dy[0]) / 2, top + (height - w·dx[1] - h·dy[1]) / 2]`；当 `straighten_degrees == 0.0` 时对 `origin` 逐分量 `floor`，避免无校正时的半像素插值。
  - 双向精确映射：
    - `image_to_source([x, y]) = origin + x · dx + y · dy`
    - `source_to_image([sx, sy]) = [dot(p - origin, dx), dot(p - origin, dy)]`

---

## 2. 渲染管线位置与胶片物理不变性（D-46）

1. **后置线性 Rec.2020 域**：构图重采样位于 `PrintStage` 之后、`BorderComposer` 与 `DisplayEncoder` / `ExportEncoder` 之前的线性 Rec.2020 工作空间（`rgba32float`）。
2. **未裁原片坐标系运行胶片模型**：
   - `InputTransform`、`NegativeStage` 与 `PrintStage` 始终在完整未裁原片的坐标系与尺度下执行。
   - 给定构图后目标有效尺寸 `out_size`（满分辨率 `C = layout.image_size` 或预览缩放后的 `out_size ≤ C`），按像素步距匹配推导未裁原片的虚拟分辨率 `V = (V_w, V_h)`（当 `out_size == C` 时严格 `V == source`；缩放预览时按 `s = (out_w / C_w, out_h / C_h)` 缩原片并对齐 `spatial::halation_size(source)`，避免重算全图光晕输入）。
   - 对任意输出图块或整幅有效区，反查其在虚拟原片 `V` 上的精确包围盒 `src_core`（水平校正或亚像素偏移时单侧外扩 `LANCZOS_RADIUS = 3` 像素），再外扩 `film_halo` 交给 `InputTransform::transform_region` 与胶片流水线，仅计算覆盖目标输出所需的局部原片区域。
3. **物理不变性保证**：
   - **物理画幅独立**：`pixel_um` 按未裁原片 `V` 与 `state.film.frame` 计算，与裁剪比例、裁剪大小无关；
   - **颗粒不变**：颗粒哈希坐标取未裁原片全局坐标 `ext_origin + local`，纯裁剪同尺度下不跳变；
   - **光晕与邻域不变**：光晕低频图始终源自完整未裁原片（≤ 512 px），乳剂散射与 DIR 跨越裁剪边缘读取真实未裁像素，绝不在裁剪边制造截断伪影；
   - **指纹不变**：边框 `photo_seed` 始终由未裁原片生成。
4. **恒等零开销旁路**：当 `Composition::is_identity_for(source)` 为真（包含全部 v1–v12 旧配方与默认构图），调度器完全绕过构图着色器与中间纹理，既有 32 份金样图与性能逐位不变。

---

## 3. 像素重采样算法

构图着色器（`composition.wgsl`）与 CPU 参考实现（`reference.rs`）支持三种严格一致的采样模式：

1. **精确整数直通模式（`mode = ExactGrid`）**：
   - 触发条件：`straighten_degrees == 0.0` 且满分辨率 1:1（`out_size == layout.image_size` 且 `V == source`），此时每输出像素中心 `(ox + lx + 0.5, oy + ly + 0.5)` 精确落在整数原片像素中心 `(sx + 0.5, sy + 0.5)`。
   - 行为：整数坐标增量 `p = exact_origin + lx * step_x + ly * step_y`，单次 `textureLoad`，零浮点插值、零清晰度损失。
   - 等价性：纯裁剪 1:1 输出的线性 Rec.2020 像素与完整未裁成片对应子区域逐位一致（误差 `0.0`）。
2. **归一化可分离 Lanczos-3 重采样模式（`mode = Lanczos3`）**：
   - 触发条件：`straighten_degrees != 0.0` 或缩放预览中存在亚像素偏移。
   - 坐标计算：在 CPU 侧用 `f64` 算出图块首像素 `(ox + 0.5, oy + 0.5)` 在局部源纹理（已减 `ext_origin`）中的连续像素中心坐标 `pos_0` 与步进向量 `dx_v, dy_v`，再转 `f32` 写入 uniform，确保 60 MP+ 大图分块坐标误差 `< 2e-4 px`。
   - 核函数（半径 `a = 3`，6×6 支持域）：
     $$L_3(t) = \begin{cases} 1, & |t| < 10^{-6} \\ \dfrac{\sin(\pi t)\sin(\pi t / 3)}{(\pi t)(\pi t / 3)}, & 10^{-6} \le |t| < 3 \\ 0, & |t| \ge 3 \end{cases}$$
   - 设 `u = pos.x - 0.5`、`v = pos.y - 0.5`，基准整数索引 `i0 = ⌊u⌋`、`j0 = ⌊v⌋`，对 `m, n ∈ [-2, 3]` 分别计算一维权重 `w_x[m] = L_3(u - (i0 + m))`、`w_y[n] = L_3(v - (j0 + n))`，各轴除以自身权重和归一化以严格保持直流与纯色场，越界坐标按 `clamp-to-edge` 夹至局部纹理边界，在线性 Rec.2020 中加权求和。
   - 由于 `PrintStage` 输出已经过胶片特性曲线动态压缩且乳剂散射自然限带，同时缩放预览已由 `InputTransform` 面积平均完成抗混叠，Lanczos-3 在 1:1 步距下可兼顾锐利细节、抗锯齿、抗摩尔纹与颗粒保留。
3. **裁剪模式全图旋转预览模式（`mode = StagePreview`）**：
   - 供 `Scheduler::render_crop_preview` 使用，渲染完整未裁原片经 `mirror_x + quarter_turns + straighten_degrees` 旋转后的外接画布，使裁剪框在屏幕上始终保持水平轴对齐。
   - 在有效原片边界 `[0, src_w] × [0, src_h]` 内用 Lanczos-3 采样（复用整幅未裁成片缓存 `uncropped_filmed_cache`，拖动水平校正时不重跑胶片管线），边界外填照片背景的线性颜色 `backdrop_linear`，并在外边缘做 1 px 抗锯齿平滑过渡。

---

## 4. 边框、直方图、原图对比、100% 视口与分块导出

- **边框与未来日期印记契约**：
  - `Scheduler::canvas_layout(state)` 先算 `effective = state.composition.effective_size(source)`，再调 `border::compute_layout(effective, &state.border)`。
  - `BorderLayout::image_size` 为构图后有效图像尺寸，`BorderLayout::canvas_size` 为含外扩边框后的最终导出/显示画布尺寸，`BorderLayout::image_rect()` 返回有效图像在画布中的 `[x, y, w, h]`（供直方图统计及未来日期印记定位）。
- **实时直方图**：`Rendered::image_rect` 指向构图后且排除边框的有效画面区域，`GpuHistogram::record_in_rect` 仅统计有效画面。
- **原图对比**：`Scheduler::render_original` 经过完全相同的构图布局、虚拟原片补丁、`CompositionComposer` 与 `BorderComposer`，确保整幅与 100% 视口下对比原图零尺寸/位置跳变。
- **100% 视口与分块导出**：整幅预览、`render_region` 与 `render_tiled` 共享同一全局 `CompositionLayout`；分块导出时对水平校正自动按最大旋转包围盒锁定统一 `ext_size`，保障分块间 100% 复用中间纹理、内存有界且零接缝。

---

## 5. 编辑状态持久化（`EditState format = 13`）

- 在 `EditState` 新增 `[composition]` 节，版本号由 `12` 升至 `13`（详规见 [film-data.md](film-data.md) §5.11）。
- v1–v12 旧配方缺省 `[composition]` 自动恢复 `Composition::default()`，画面逐位不变；遇 `format > 13` 返回 `FileError::NewerFormat` 严禁覆盖。
- 照片级与风格级边界：`[composition]` 与 `[film].base_exposure` 属于单张照片数据，跨图拷贝风格时经 `EditState::stripped_for_style_copy()` 剥离，粘贴风格时经 `EditState::apply_style()` 保留目标照片自身构图；构图复位经 `EditState::reset_composition()` 仅恢复构图。

---

## 6. 误差要求与验证闭环（D-05）

| 检查项 | 阈值 / 要求 | 依据 |
|---|---|---|
| 几何映射（无水平校正：直角旋转/镜像/复位） | 精确相等（`0.0`） | 整数精确置换与 `floor` 对齐 |
| 几何映射（水平校正往返与四角不越界） | `≤ 1e-8 px` | `8064×6048` 下 f64 三角与累加舍入 |
| `ExactGrid` GPU vs f64 参考（纯裁剪 / 90° / 镜像） | 最大绝对误差 `0.0`（逐位相同） | 单次整数 `textureLoad` 无浮点插值 |
| `Lanczos3` GPU vs f64 参考（±45° 任意角、常规/高对比/斜线） | 最大通道绝对误差 `≤ 1e-5` | f32 核权重与 6×6 乘加舍入 |
| 纯裁剪 1:1 整链线性输出 vs 完整成片对应子区域 | 最大通道绝对误差 `≤ 1e-6`（金属快速数学下同输入同核实测 `0.0`） | 同未裁坐标系、同 halation/scatter/DIR/grain |
| 分块导出 vs 整幅 GPU（含水平校正与 6 款边框） | 线性域 `≤ 1e-5`，16 位 TIFF 码值差 `≤ 1 LSB`（纯裁剪 `0 LSB`） | 全局 `CompositionLayout` + `resample_pad + film_halo` |
| 既有 32 份金样图（默认完整构图） | 100% 逐位不变 | `is_identity_for` 零开销旁路 |
