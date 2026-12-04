# Web 端 RAW 分带：空 OpcodeList3 与暗角校正也分带（2026-12-04）

对应需求 `IN-01`、`WEB-02`、`UX-05`，决定 D-42 补充三第 4 条（2026-12-04 修订）。起因：项目所有者反馈 Web 端切图时左下角频繁出现“正在解码 16 位 RAW”。

## 结论

1. **一半慢的是没能分带**：当时 `04_建筑街拍与几何影调` 的 9 张拜耳 DNG 里有 5 张退回单 Worker。原因有三种：
   - 安卓手机 Camera2 的 DNG（moto g7、Pixel 2 XL、realme）写了**空的 OpcodeList3**（0 个操作），程序只看“有没有这个标签”就放弃分带，是判断上的 bug；
   - iPhone（sigedits 街拍、iPhone 8）和大疆 Mavic Pro 的 OpcodeList3 只有 **FixVignetteRadial**（暗角校正，逐点、不挪像素）；
   - 徕卡 SL2 / Q / CL、Sigma fp、Pixel 6/8 Pro、大疆 Mavic 3、哈苏 L1D 的 OpcodeList3 有 **WarpRectilinear**（畸变校正，会挪像素），这次不动。
2. **前两种改为分带**：空列表按没有处理；暗角校正在每带去马赛克之后、裁切量化之前按整图的宽高和子图起始行各自做。
3. **输出不变**：本地全部 53 张 DNG 整图解码的像素 SHA-256 改前改后一致；新能分带的 7 张（4 张 sigedits 街拍、iPhone 8、大疆 Mavic Pro、华为）分 4 带、6 带都和整图逐位相同；合成 DNG 测试 `bands_match_whole_image_with_vignette` 另把整图结果和老路径（去马赛克 → 整幅执行 OpcodeList3 → 裁切）逐位比过。
4. **受影响的 10 张解码快 2.3–3.5 倍**，12 MP 左右的手机 DNG 解码都降到 0.5 s 上下（见下表），多数切图不再出解码提示（提示门槛 800 ms，是从打开到真 RAW 显示，比下表多出读文件、上传纹理和自动测光）。

## 机器与方法

- MacBook Pro 2021，Apple M1 Pro（`hardwareConcurrency` = 10），macOS 27.2；Claude 桌面版内置浏览器（Chromium），面板在前台。
- `pnpm --dir web build:wasm`，Vite 开发服务器；样张经 `/@fs/` 读入内存，直接调用 `RawDecodePool.decode`（分块交给一个什么都不做的出口，不含上传纹理）。
- 每张先强制单 Worker（`localStorage['spektrum.rawBands'] = '1'`，即改动前这类文件走的路径），再用默认带数，各解两次取较快的一次；每次解码前预热带 Worker 并等 300 ms（真实流程里预热与读文件并行）。
- 逐位核对用原生：`cargo test -p spektrum-raw --release -- --ignored decode_hashes_on_local_samples` 与 `bands_match_whole_on_local_samples`。

## 解码耗时（ms，从 `decode` 开始到全部块交出）

| 样张 | 尺寸 | OpcodeList3 | 单 Worker | 分带（6 带） | 倍数 |
|---|---|---|---:|---:|---:|
| iPhone 8 色卡 | 4032×3024 | 暗角校正 | 1551 | 445 | 3.5 |
| sigedits 街拍 01 | 3024×4032 | 暗角校正 | 1340 | 514 | 2.6 |
| sigedits 街拍 02 | 3024×4032 | 暗角校正 | 1417 | 536 | 2.6 |
| sigedits 街拍 03 | 3024×4032 | 暗角校正 | 1182 | 457 | 2.6 |
| sigedits 街拍 04 | 3024×4032 | 暗角校正 | 1196 | 466 | 2.6 |
| 大疆 Mavic Pro | 3992×2992 | 暗角校正 | 985 | 354 | 2.8 |
| 华为（色轮） | 3824×5104 | 空列表 | 1761 | 725 | 2.4 |
| realme | 4640×3480 | 空列表 | 2202 | 808 | 2.7 |
| Pixel 2 XL | 4016×3008 | 空列表 | 1290 | 562 | 2.3 |
| moto g7 | 4192×3104 | 空列表 | 1078 | 476 | 2.3 |

## 仍然慢的

- **OpcodeList3 有畸变校正的**仍走单 Worker：徕卡 SL2（8368×5584）解码约 11.0 s。要分带，每带得按畸变系数算出最远要读到相邻带的多少行；或按归档设计稿第 6 节让带 Worker 只交回去马赛克结果、拼整图后再做 OpcodeList3。
- **解包是串行的**：压缩 DNG 的无损 JPEG 解压只在协调 Worker 上做，徕卡 M10（24 MP）分带总共 1.76 s 里解包占 0.72 s。DNG 的图块彼此独立，可以分给多个 Worker 解。
- LinearRaw（sigedits 人像那批经 Lightroom 合成的 DNG、三星 S22 Ultra）不去马赛克，第一版仍不分带。
