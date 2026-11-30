# Spektrum 的 logo

2026-11-24 初版定稿：近黑的底上一组谱线，拼成一个球（取代同日稍早的染料云方案，提交 `1315c9c`）。
2026-11-30 视觉升级定稿（暗房红晕 / Darkroom Halation）：保留球形谱线核心基调，升级为多层光学狭缝结构、深邃电影暗房色温、右侧长波长胶片片基红橙光晕（Halation）与极克制的暗曜石微斜切边。

| 文件 | 用途 |
|---|---|
| `icon.svg` | 应用图标，**锁定的原稿**（暗房红晕定稿版）：不生成、不改 |
| `icon-small.svg` | 32 像素及以下用，只留 5 根主线（同步暗房红晕配色与微光晕） |
| `icon-macos.svg`、`icon-macos-small.svg` | 按 macOS 图标网格留边的版本 |
| `Spektrum.icns`、`Spektrum.ico`、`png/` | macOS、Windows、Linux 的图标文件 |
| `lockup-light.svg`、`lockup-dark.svg` | 图标加字标的横排组合：浅底、深底 |
| `mark-mono.svg`、`mark-mono-small.svg` | 无底板的单色标志、单色小尺寸 |
| `wordmark.svg` | 字标（轮廓，没用任何字体） |
| `variants/icon-optical-barrel.svg` | 备选归档（方案三 · 精密镜腔）：阳极氧化机身 + 微凹圆形光学暗井 + 多层镀膜反光 |
| `variants/icon-barrel-halation.svg` | 备选归档（方案五 · 镜腔红晕）：精密镜腔与暗房红晕的融合版，含镜筒内壁暖回光 |

- 谱线渐隐到黑，所以彩色版总带着底板用；无底板的场合用单色版。
- 谱线是示意：取了汞、氢、钠等元素的几条谱线，另有几根只为画面，不是某一盏灯的真实光谱。
- `variants/` 目录保存经筛选留档的备选视觉方案，不参与当前构建，供日后品牌迭代随时启用。

除 `icon.svg` 与 `variants/` 归档原稿外，其余 SVG 由 `gen.py` 生成，不手改；光栅图标由 `raster.py` 从 SVG 生成（只能在 macOS 上跑，要装 Chrome，用到 iconutil）。两个脚本只用 Python 标准库：

```sh
python3 assets/logo/gen.py
python3 assets/logo/raster.py
```
