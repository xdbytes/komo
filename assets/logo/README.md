# Spektrum 的 logo

2026-11-24 定稿：一个由染料云聚成的 S。只用黄、品、青三种颗粒，靠各层疏密变化，从红走到绿，再到蓝紫。

| 文件 | 用途 |
|---|---|
| `icon.svg`、`icon-small.svg` | 应用图标；32 像素及以下用 `icon-small.svg` |
| `icon-macos.svg`、`icon-macos-small.svg` | 按 macOS 图标网格留边的版本 |
| `Spektrum.icns`、`Spektrum.ico`、`png/` | macOS、Windows、Linux 的图标文件 |
| `lockup-light.svg`、`lockup-dark.svg`、`lockup-bare.svg` | 图标加字标的横排组合：浅底、深底、无底板（浅底用） |
| `mark.svg`、`mark-mono.svg`、`mark-mono-small.svg` | 无底板的彩色 S、单色、单色小尺寸 |
| `wordmark.svg` | 字标（轮廓，没用任何字体） |

SVG 由 `gen.py` 生成，不手改；光栅图标由 `raster.py` 从 SVG 生成（只能在 macOS 上跑，要装 Chrome，用到 iconutil）。两个脚本只用 Python 标准库：

```sh
python3 assets/logo/gen.py
python3 assets/logo/raster.py
```
