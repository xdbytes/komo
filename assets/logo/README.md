# Spektrum 的 logo

2026-11-24 初版定稿：近黑的底上一组谱线，拼成一个球（取代同日稍早的染料云方案，提交 `1315c9c`）。
2026-11-30 视觉升级（暗房红晕 / Darkroom Halation）：保留球形谱线核心基调，升级为多层光学狭缝结构、深邃电影暗房色温与右侧长波长胶片片基红橙光晕（现归档于 `variants/icon-darkroom-halation.svg`）。
2026-12-02 工业仪器风定稿（中性暗钛镜腔红晕 / Neutral Titanium Barrel Halation）：为对齐四端统一工业机械仪器风（Silver / Titanium 双主题），升级采用镜腔红晕方案并去除外框微紫偏色——严格零饱和中性暗钛阳极氧化外壳 + 多层 CNC 阶梯镜腔与四向基准刻度 + 纯黑光学暗井 + 胶片片基红光晕与正红内壁回光。

| 文件 | 用途 |
|---|---|
| `icon.svg` | 应用图标，**锁定的原稿**（中性暗钛镜腔红晕定稿版）：不生成、不改 |
| `icon-small.svg` | 32 像素及以下用，只留 5 根主线（同步中性暗钛微镜腔、配色与右侧红晕） |
| `icon-macos.svg`、`icon-macos-small.svg` | 按 macOS 图标网格留边的版本 |
| `Spektrum.icns`、`Spektrum.ico`、`png/` | macOS、Windows、Linux 的图标文件 |
| `lockup-light.svg`、`lockup-dark.svg` | 图标加字标的横排组合：浅底（`#1F1F1D`）、深底（`#EDEDED`） |
| `mark-mono.svg`、`mark-mono-small.svg` | 无底板的单色标志、单色小尺寸 |
| `wordmark.svg` | 字标（轮廓，没用任何字体） |
| `variants/icon-darkroom-halation.svg` | 历史定稿归档（2026-11-30 暗房红晕无镜腔版） |
| `variants/icon-optical-barrel.svg` | 备选归档（精密镜腔冷调无红晕版）：阳极氧化机身 + 微凹圆形光学暗井 + 多层镀膜反光 |

- 谱线渐隐到黑，所以彩色版总带着底板用；无底板的场合用单色版。
- 谱线是示意：取了汞、氢、钠等元素的几条谱线，另有几根只为画面，不是某一盏灯的真实光谱。
- `variants/` 目录保存经筛选留档的备选视觉方案，不参与当前构建，供日后品牌迭代随时启用。

除 `icon.svg` 与 `variants/` 归档原稿外，其余 SVG 由 `gen.py` 生成，不手改；光栅图标由 `raster.py` 从 SVG 生成（只能在 macOS 上跑，要装 Chrome，用到 iconutil）。两个脚本只用 Python 标准库：

```sh
python3 assets/logo/gen.py
python3 assets/logo/raster.py
```
