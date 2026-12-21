# 胶片边框规格（`komo-core::border` v1）

> 状态：**已定稿（2026-12-07）**。对应代码模块 `crates/komo-core/src/border/`，编辑状态 `EditState format = 10`。

---

## 1. 定位与架构原则

1. **外扩画布、零构图裁切**：启用边框时，照片有效区 `image_size = (W, H)` 100% 完整保留，边框向外延展至 `canvas_size = (W + L + R, H + T + B)`，仅在片门交界处允许极微小的物理毛边/倒角光学过渡（≤ 0.5% 短边）。
2. **线性 Rec.2020 后置合成**：边框合成位于 `PrintStage` 与 `DisplayEncoder` / `ExportEncoder` 之间。
   - `BorderStyle::None` 时零开销直通，不分配额外纹理，现有 32 个金样图逐位不变；
   - 拖边框参数时复用照片有效区渲染结果，不重算 `NegativeStage` / `PrintStage`；
   - 边框色彩与过渡全部经由同一套 `DisplayEncoder` / `ExportEncoder` 做色彩管理（sRGB / Display P3 / Adobe RGB / 显示器 ICC）与 8/16 位量化；
   - `GpuHistogram` 仅统计照片有效区 `image_rect`，避免大面积白边或黑边污染直方图与溢出告警。
3. **纯程序化与零第三方字体**：全部齿孔、毛边、纸纹、斜切面与光学边码均由数学 SDF、确定性整数哈希 `lowbias32` 与原创解析几何 40 字形单通道 SDF 图集（60 KiB）实时计算，无外部位图素材，无第三方字体依赖，45 MP 导出与 800% 放大均无锯齿。

---

## 2. 编辑状态 `[border]`（`EditState format = 10`）

| 字段 | 类型 | 默认值 | 范围 / 枚举 | 生效范围 |
|---|---|---|---|---|
| `style` | `BorderStyle` | `none` | `none` / `strip_135` / `strip_120` / `strip_super16` / `carrier` / `paper` / `slide` | 全部胶片与印放路径（与 `[film].frame` 解耦，可自由组合） |
| `width` | `f64` | `1.0` | `[0.5, 2.0]`（界面步长 `0.05`） | `carrier` / `paper` / `slide` 生效；三款片边锁定物理标准比例，原值保留 |
| `paper_tone` | `PaperBorderTone` | `warm_white` | `warm_white` / `white` / `black` | 仅 `paper` 生效，其余原值保留 |
| `inner_black` | `bool` | `true` | `true` / `false` | 仅 `paper` 生效，其余原值保留 |

向后兼容：`format < 10` 的 `.komo` 存档缺省 `[border]` 节自动取默认值（`style = "none"`），无需专门迁移转换函数。

---

## 3. 几何布局 `BorderLayout`

给定有效照片尺寸 `image_size = (W, H)` 与边框参数 `border`，令 `short = min(W, H)`、`long = max(W, H)`、`portrait = H > W`：

| 样式 | 方向 | 左 `L` | 右 `R` | 上 `T` | 下 `B` |
|---|---|---|---|---|---|
| `None` | 全部 | `0` | `0` | `0` | `0` |
| `Strip135` | 横图（`W ≥ H`） | `round(0.042 · W)` | `round(0.042 · W)` | `round(0.228 · H)` | `round(0.228 · H)` |
| `Strip135` | 竖图（`H > W`） | `round(0.228 · W)` | `round(0.228 · W)` | `round(0.042 · H)` | `round(0.042 · H)` |
| `Strip120` | 横图（`W ≥ H`） | `round(0.044 · W)` | `round(0.044 · W)` | `round(0.102 · H)` | `round(0.102 · H)` |
| `Strip120` | 竖图（`H > W`） | `round(0.102 · W)` | `round(0.102 · W)` | `round(0.044 · H)` | `round(0.044 · H)` |
| `StripSuper16` | 横图（SMPTE 201M 左侧单排齿孔） | `round(0.175 · W)` | `round(0.042 · W)` | `round(0.042 · H)` | `round(0.042 · H)` |
| `StripSuper16` | 竖图（顶部单排齿孔） | `round(0.042 · W)` | `round(0.042 · W)` | `round(0.175 · H)` | `round(0.042 · H)` |
| `Carrier` | 全部 | `p` | `p` | `p` | `p`，其中 `p = round(0.048 · short · width)` |
| `Paper` | 全部 | `s + i` | `s + i` | `s + i` | `b + i`，其中 `s = round(0.125 · short · width)`，`b = round(0.165 · short · width)`，`i = inner_black ? round(0.017 · short · √width) : 0` |
| `Slide` | 横图（`W ≥ H`） | `round(0.145 · W · width)` | 同左 | `round(0.245 · H · width)` | 同上 |
| `Slide` | 竖图（`H > W`） | `round(0.245 · W · width)` | 同左 | `round(0.145 · H · width)` | 同上 |

非 `None` 样式各非零边距至少为 `1 px`。`canvas_size = (W + L + R, H + T + B)`，`image_offset = [L, T]`。

---

## 4. 全自动确定性照片指纹 `photo_seed: u32`

帧号、DX 二进制码与手锉片门轮廓全部由照片指纹 `photo_seed: u32` 全自动派生，不暴露人工种子控件：

- CPU 解码/上传原图时，取原图尺寸 `(W, H)` 与整帧均匀间隔的 64 个像素采样点，按 FNV-1a 32 位累加后再经 `lowbias32` 混淆得到 `photo_seed`；
- 未提供像素采样时（如单测或兜底）仅用 `(W, H)` 经同一混淆函数派生；
- 同一张照片在桌面、Web、移动端以及预览 / 100% 视口 / 分块导出下得到完全相同的 `photo_seed`。

帧号派生规则：
- 135 / 半格：主帧 `n = 1 + (photo_seed % 35)`（范围 `1..=35`），底部显示 `n`、`▸ nA`、`n+1`；
- 120：主帧 `n = 1 + (photo_seed % 11)`（范围 `1..=11`），底部显示 `n`、`▲ nA`、`n+1`；
- Super 16：Keykode 脚数与帧偏移 `KK <10..99> <1000..9999> +<00..39>` 由 `photo_seed` 派生；
- Slide：右下角红印编号 `1 + (photo_seed % 36)`。

---

## 5. 原创解析几何 SDF 字形图集

- 字符集共 40 个字形：`0..=9`（0–9）、`A..=Z`（10–35）、`-`（36）、`+`（37）、`.`（38）、`▸`（39）。
- 每个字形在归一化网格 `[0, 1] × [0, 1.5]` 上由直线段（`sd_segment`）与圆弧（`sd_arc`）定义，笔画半宽 `r = 0.072`（工业纤细无衬线比例）；图集单元格四向各扩展 `ATLAS_PAD = 0.50` 物理出血留白（覆盖 `[-0.50, 1.50] × [-0.50, 2.00]`），CPU 启动期 `f64` 烘焙为 `64 × 80` 单通道 `u8` 纹理（图集总尺寸 `2560 × 80`，200 KiB），编码公式：
  $$u = \mathrm{round}\!\left(255 \cdot \mathrm{clamp}\!\left(0.5 - \frac{d}{2 \cdot R_{\text{spread}}},\; 0,\; 1\right)\right), \quad R_{\text{spread}} = 0.55$$
- GPU 与 CPU 参考均使用显式双线性插值从图集读取归一化距离 `d_norm`，按像素字号换算物理柔化宽度，合成字形核心 `smoothstep` 与平滑窗截断的双高斯线性光乳剂渗光晕（在 `d = 0.52 < R_{\text{spread}}` 处 $C^1$ 归零，彻底消除字框截断）。

---

## 6. 胶片边码自动映射

全自动读取当前 `FilmStock`（`id`、`name`、`kind`）生成 `(primary_label, secondary_label, edge_palette)`：
- 21 款拍摄胶片按当前编号映射边码，历史编号先按 D-53 迁移（如 `kodak-portra-400` → `KODAK PORTRA 400` / `5031`；`kodak-tri-x-400` → `KODAK 400TX` / `SAFETY FILM 5063`；`kodak-vision3-500t` → `KODAK 7219 500T`；`fujichrome-velvia-50` → `FUJICHROME VELVIA 50` / `RVP50` 等），其余自定义胶片包自动转大写 `name` 兜底；
- 边码光学配色按 `StockKind` 区分：
  - 彩负 / 电影片：琥珀金核心 + 橙红乳剂底层渗光晕；
  - 黑白负片：银盐暖灰白核心 + 微弱中性光学柔晕；
  - 彩色反转片（正片）：冷暖中性乳白核心（幻灯片框内为克制深暖灰印油 + 正红帧号）。
- **轨道自适应防碰撞与防越界（2026-12-14 补充）**：全部带边码边框（`Strip135`、`Strip120`、`StripSuper16`、`Slide`）的每一条边码轨道，均在 `BorderRenderPlan::build` 内按轨道边界、各文本/条形码/定位圆点实际沿轴跨度与最小净间隙对基准字宽 `char_w` 做解析限幅（`clamp_track_char_w`），确保从 `1:1` 方图到 `2.39:1` / `65:24` 超宽幅及 `9:21` 超长竖图、含任意长度胶片名称时，边码既不互相重叠也不被画布边缘裁切。

---

## 7. 渲染着色与精度要求

1. **色彩域**：所有边框常量按精确 sRGB EOTF 与 `sRGB → Rec.2020` 线性矩阵转为工作空间线性 Rec.2020 RGB。
2. **整图坐标不变性**：任何单像素 `(gx, gy)` 的边框值仅依赖整幅画布坐标 `(gx, gy)`、整幅 `BorderLayout`、`photo_seed` 与边码字符串，不依赖图块原点 `tile_origin`。因此整幅预览、100% 局部视口与 `1024×1024` 分块导出严丝合缝、零接缝。
3. **验证闭环误差阈值（QA-01 / QA-02）**：
   - GPU 线性 Rec.2020 输出与 CPU `f64` 参考实现的最大通道绝对误差 **≤ `2.0e-3`**；
   - 经 `DisplayEncoder`（sRGB 8 位）编码后最大通道码值差 **≤ 1**（绝大多数像素为 0）；
   - 整幅 GPU 与按图块 GPU 输出逐像素最大绝对误差 **≤ `1.0e-5`**（纯整数噪声与确定性边界完全一致）。
