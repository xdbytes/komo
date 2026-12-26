# Komo 的 logo

**圆头 KOMO 字标**（2026-12-26 项目所有者定，桌面端、Web 端、iOS 共用）：近黑底上一行白色圆头粗体 KOMO，末尾的 O 是一只光谱彩环，深蓝起，经一道白光转黄、橙、红，沉到酒红。没有拟物和辉光。

**logo 只有 KOMO 横排字标这一个**，不把彩环单独拿出来用（2026-12-26 项目所有者定）。顶栏、页脚、设置页用无底板的横排字标，不再配“图标 + Komo 文字”；空状态、关于页和系统图标用带底板的应用图标。

| 文件 | 用途 |
|---|---|
| `icon.svg` | 应用图标，所有尺寸同一张 |
| `icon-macos.svg` | 按 macOS 图标网格留边的版本 |
| `Komo.icns`、`Komo.ico`、`png/` | macOS、Windows、Linux 的图标文件 |
| `lockup-light.svg`、`lockup-dark.svg` | 横排字标，无底板：浅底（字色 `#1F1F1D`）、深底（字色 `#EDEDED`）。桌面端用 `png/komo-lockup-*.png` |
| `wordmark.svg` | 单色字标，裁到字边 |
| `mark-mono.svg` | 单色字标，方形画布 |
| `variants/` | 历史归档，不参与构建 |

- 字形是自己画的圆头描边路径，没用任何字体。几何和颜色都在 `gen.py` 里。
- Web 端由 `web/scripts/build-catalog.mjs` 复制：`icon.svg` → `/favicon.svg`，`lockup-*.svg` 同名。
- iOS 用 `icon.svg` 去掉圆角的满幅版，放在移动端私有仓库。

SVG 由 `gen.py` 生成，光栅图标由 `raster.py` 从 SVG 生成（只能在 macOS 上跑，要装 Chrome，用到 iconutil），都不手改。两个脚本只用 Python 标准库：

```sh
python3 assets/logo/gen.py
python3 assets/logo/raster.py
```

## 历史

| 日期 | 方案 | 归档 |
|---|---|---|
| 2026-11-24 | 染料云，同日换成谱线球 | 提交 `1315c9c`、`27cbe70` |
| 2026-11-30 | 暗房红晕 | `variants/icon-darkroom-halation.svg` |
| 2026-12-02 | 中性暗钛镜腔红晕（拟物） | `variants/icon-titanium-barrel.svg` |
| — | 精密镜腔冷调无红晕（备选，没用过） | `variants/icon-optical-barrel.svg` |
| 2026-12-26 | 圆头 KOMO 字标 | 现用 |
