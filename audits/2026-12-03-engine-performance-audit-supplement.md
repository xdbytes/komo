# 胶片引擎性能审计补充报告（独立复核与落地补强）

- 日期：2026-12-03
- 对应主报告：[2026-12-03-engine-performance-audit.md](2026-12-03-engine-performance-audit.md)
- 复核基线：`main` 的 `e8a13f3`（与主报告基线 `1fc1a57` 之间仅增改审计文档，引擎与编解码源码逐字节一致）。
- 复核范围与方法：对照当前仓库源码、书面规格（`docs/specs/film-model.md`）、决定记录（`docs/decisions.md`）、需求与架构文档、依赖库源码（`naga 30.0.2`、`tiff 0.11.3`），以及 `共享笔记/2026-12-03-perf-audit/` 中的原型补丁（`prototype-core.diff`、`prototype-photo-encode.diff`、`patch_c.py`）与全部 `raw/` 原始计时输出，逐项做静态源码审计、数值交叉核对与边界风险审查。仓库代码未改动。

---

## 总评

**主报告整体质量扎实，瓶颈定位准确，4 条核心提速建议（第 1–4 条）全部成立、实测数据高度可信，第五节 4 条否决方向与既有决定一致。**

本次独立复核额外得出三类结论：

1. **一项超出主报告预期的跨平台收益**：`naga 30.0.2` 的单线程工作组内存清零不仅影响 macOS/iOS（MSL），在 **Windows（DX12 / HLSL）与 Linux/Android（Vulkan / SPIR-V Polyfill）** 同样存在；且原始日志显示关闭清零后除 `grain-synthesize` 省约 30 ms 外，`grain-sat-rows` / `grain-sat-cols` / `grain-calib-reduce` 同步再省约 4.5 ms，彩色颗粒瓦片整套建表（11 个通道）合计从约 47 ms 降至 8–10 ms。
2. **若干原型未覆盖的落地补强点**：
   - 第 1 条：`round_to_f16` 在改用 `pack2x16float` 后**必须保留**；需补改两份被漏列的文档（`requirements.md`、`decisions.md`）并修正测试变更清单；
   - 第 2 条：无条件拆分竖向 pass 在小半径（如黑白/中画幅 `r = 1..4`）收益微弱甚至可能退化，落地应设半径门槛；`identity_conv` 应静态初始化一次而非每帧重写；须补足非对齐尺寸、满半径 `r = 64` 与双路径逐位对比单测；
   - 第 3 条：不宜在通用 `film/gpu.rs::make_compute` 中静默硬编码关闭清零（防止未来新增共享内存着色器踩未初始化 UB），应显式声明；且应顺手补上主报告改法中漏列的 `histogram/gpu.rs`；
   - 第 4 条：补充评估无颗粒平滑图下的压缩体积取舍及 Web 端 `encode_tiff16_bytes` 的缓冲扩容问题。
3. **三处次要的方法学与表述瑕疵**：第 7 条混入了预热冷帧、第 6 条 `film-hal` 实际已在单 pass 内、联合测试 `D-base/D-combo` 仅跑一轮且 `neg` 循环中点命中一次预热缓存——均不影响主报告核心结论。

---

## 一、主报告数据与核心发现的交叉核验

### 1.1 单项与联合实测的正交性核验

核对 `共享笔记/2026-12-03-perf-audit/raw/` 原始输出，主报告表格中的每一项数字均与 `B3-*`、`C-*`、`D-*`、`E-*` 原始日志一一对应。以最重的 **Portra 400 松手补全 `2560×1600`** 为例检验可加性：

| 来源 | 改前 | 改后 | 实测减幅 |
|---|---:|---:|---:|
| 第 1 条单项（`C-base` vs `C-grainc`） | 18.91 ms | 16.98 ms | −1.93 ms |
| 第 2 条单项（`B3-base` vs `B3-splitsmem`） | 18.94 ms | 16.36 ms | −2.58 ms |
| 两项理论叠加 | 19.00 ms | 14.49 ms | **−4.51 ms** |
| 联合实测（`D-base` vs `D-combo`） | 19.00 ms | 14.41 ms | **−4.59 ms** |

理论叠加与联合实测偏差仅 `0.08 ms`（< 0.5%），确认两项优化正交、数据可信度高。

### 1.2 `naga 30.0.2` 三后端清零代码实证（超出主报告的跨平台价值）

查阅 `Cargo.lock` 锁定的 `naga 30.0.2` 三个原生后端源码，确认工作组内存默认清零行为如下：

| 后端 | 目标平台 | `naga 30.0.2` 实现位置与行为 | 受影响程度 |
|---|---|---|---|
| **MSL** | macOS / iOS / macOS Firefox | `src/back/msl/writer.rs:8451`：`if (local_invocation_index == 0u) { ... = {}; }` + `threadgroup_barrier` | 串行单线程清零，实测 12 KiB 慢 ~100×、`wg_crystals` 多花 ~30 ms |
| **HLSL** | Windows DX12 | `src/back/hlsl/writer.rs:1831, 2009`：`if (local_invocation_index == 0) { var = (T)0; }` + `GroupMemoryBarrierWithGroupSync` | 同样为单线程清零，第 3 条直接惠及 Windows |
| **SPIR-V** | Linux Vulkan / Android / 鸿蒙 | `src/back/spv/writer.rs:2855`（无 `VK_KHR_zero_initialize_workgroup_memory` 时走 Polyfill）：同样由 0 号线程 `OpStore` 整数组清零 | 老旧/部分 Vulkan 驱动同样触发单线程清零，第 3 条直接惠及 |

同时确认三后端均以 `!fun_info[handle].is_empty()` 过滤，**同一 WGSL 模块内未静态引用 `var<workgroup>` 的其他入口点不会分配共享内存、也不会注入清零代码**。因此第 2 条把 `smem` 写在 `spatial.wgsl` 不会波及 `convolve_h`、`halation_*` 等已有入口。

### 1.3 第 3 条对全部 11 个颗粒建表通道的实际收益

主报告第 3 条重点列出 `grain-synthesize`（Portra 400 `34.0 / 36.1 ms → 3.2 / 6.3 ms`）。复核 `raw/E-nozi0-14605.txt` 与 `raw/E-nozi1-5489.txt` 发现，其余引用 `wg_f32` / `wg_i32` / `wg_v4` 的建表通道同样大幅提速（Portra 400 单轮对照）：

| 通道 | 共享变量 | 改前（清零开） | 改后（清零关） | 变化 |
|---|---|---:|---:|---:|
| `grain-synthesize` | `wg_crystals[300]`（9.6 KiB） | 36.05 ms | 3.2–6.3 ms | 约 −30 ms |
| `grain-sat-rows` | `wg_i32[256]`（1 KiB） | 1.74 ms | 0.50 ms | −1.24 ms |
| `grain-sat-cols` | `wg_i32[256]`（1 KiB） | 3.56 ms | 1.41 ms | −2.15 ms |
| `grain-calib-reduce` | `wg_v4[256]`（4 KiB） | 1.29 ms | 0.05 ms | −1.24 ms（快 26×） |
| 其余 6 个建表通道合计 | `wg_f32` / `wg_i32` / 无 | ~4.1 ms | ~2.3 ms | −1.8 ms |

整套彩色颗粒瓦片建表合计从约 **47 ms** 降至约 **8–10 ms**，换卷体验改善比主报告所写更加明显。

---

## 二、4 条核心建议的逐项复核与落地补强清单

### 第 1 条：颗粒预烘焙纹理改 `R32Uint` + `pack2x16float`（推荐落地）

**复核确认：**
- **为什么不是 `Rg16Float`**：WebGPU 核心规范中 `rg16float` 不支持 `STORAGE_BINDING`，无法作为 `texture_storage_2d_array<..., write>` 写入；`r32uint` 是 WebGPU 核心支持的最小 32 位存储纹理格式，配合 WGSL 1.0 核心内置函数 `pack2x16float` / `unpack2x16float`（不依赖 `shader-f16` 扩展），可在 Metal、Vulkan、DX12、WebGPU、lavapipe、WARP 全后端无扩展运行。
- **显存计算核对无误**：彩色 `256² × 48 层 × 4 B = 12.0 MiB`（`128² = 3.0 MiB`、`64² = 0.75 MiB`），2 槽峰值 `24.0 MiB`（原 `18.0 MiB`）；黑白为 1/3（单槽 `4.0 / 1.0 / 0.25 MiB`，峰值 `8.0 MiB`）。
- **加速机理合理**：虽然总池大小增 33%，但单次 `textureLoad` 字节减半（8 B → 4 B）、单个密度层的工作集减半（512 KiB → 256 KiB），同一 L1 缓存行可容纳两倍相邻纹元，因此在像素间距紧密的 45 MP 出图与 100% 满分辨率下，末遍颗粒部分几乎实现接近 2× 的吞吐提升。

**落地必须注意的 4 处细节：**
1. **切勿移除 `round_to_f16`**：WGSL 规范允许 `pack2x16float` 实现自行选用 RTNE 或 RTZ。原型在 `grain_bake.wgsl` 中写作 `pack2x16float(vec2<f32>(round_to_f16(v0), round_to_f16(v1)))` 是**必需的**；若误删 `round_to_f16`，不同后端写出的 binary16 会在舍入分界上漂移。
2. **跨后端逐字节措辞**：`negative.wgsl` 从 `dot(vec4, vec4)` 改为 `dot(vec2, vec2)` 省去了两项 `* 0.0`。Metal 上原型已验证输出逐字节一致；但在 Vulkan / DX12 / lavapipe 上因编译器 FMA 调度差异，理论上允许存在 0–1 ULP（f32）差异（远低于 `4e-4` 阈值且不影响金样图）。规格文档中宜表述为“半精度存储值逐位相同、Metal 实测输出逐字节相同”。
3. **烘焙算力说明**：每纹元 `bake_level` 调用从 66 次（6 层 × 4 − 2）增至 96 次（16 层 × 2，+45%），但单线程寄存器压力减小，实测烘焙仍为 0.5–1.6 ms 且仅在缩放改变 `pt` 时触发一次，不构成瓶颈。
4. **修正并补全落地文件清单**：
   - 测试侧：主报告提及“以及读烘焙纹理的测试辅助”，经核对仓库中无此类辅助函数，唯一受影响的测试代码仅 [crates/spektrum-core/src/film/tests/gpu.rs](../crates/spektrum-core/src/film/tests/gpu.rs) 第 932 行（`TextureSampleType::Float { filterable: false }` → `TextureSampleType::Uint`）。
   - 文档侧：除主报告列出的 `docs/specs/film-model.md` §26.4–§26.5 与 `docs/architecture.md`（第 75、115 行）外，还必须同步更新：
     - [docs/product/requirements.md](../docs/product/requirements.md) 第 57 行（SIM-04 写有“半精度 `Rgba16Float` 预烘焙”）；
     - [docs/decisions.md](../docs/decisions.md) 的 **D-35 补充十**（追加打包格式更新说明）与 **D-38 补充二**（Tier 2 峰值 `18 → 24 MiB`）；
   - 命名与注释：同步更新 `crates/spektrum-core/src/film/grain.rs`、`gpu.rs`、`grain_bake.wgsl`、`negative.wgsl` 中 `GRAIN_BAKED_GROUPS` 及多处“步长-3 `Rgba16Float`”旧注释（可改为 `GRAIN_BAKED_PAIRS` 或更新注释，消除误导）。

---

### 第 2 条：DIR 直接卷积改共享内存、竖向独立一遍（推荐落地，须补强 3 处）

**复核确认无正确性 Bug：**
- **富士 4 卷第 4 青感层 `.w` 安全**：核对 `crates/spektrum-core/src/film/negative.wgsl:504-512`，`develop` 中第 4 青感层 `r_all.w` 直接取局域 `c0_v.w`（`tex_b`），不经过 DIR 化学扩散 `r_bar`；因此 `convolve_v_smem` 只算 `.rgb` 并写 `1.0` 到 `.w` 与现有 `convolve_v` / `convolve_v_tex_c` 完全等价。
- **纹理复用生命周期安全**：核对 `crates/spektrum-core/src/film/gpu.rs:1607-1737`，`scratch.e_scat_h` 在 `film-scatter-v` 完成后不再被读取，尺寸（`tex_size`）、格式（`rgba32float`）及 `STORAGE_BINDING | TEXTURE_BINDING` 用途均满足要求，复用作 `film-dir-v` 输出零额外显存分配。
- **边界与统一控制流安全**：`convolve_h_smem` / `convolve_v_smem` 在 `workgroupBarrier()` 前对越界线程用 `min(y, max_y)` / `min(x, max_x)` 合法夹取、不提前 `return`；最大半径 `r = 64` 时 `span = 64 + 128 = 192 = SMEM_STRIDE` 不越界；共享内存占用 `768 × 16 B = 12 KiB ≤ 16 KiB`（WebGPU 默认上限），工作组 256 线程在默认上限内。

**落地前必须补强的 3 处工程项：**
1. **增加小半径门槛，避免低半径场景负收益**：
   - 原型对所有 `step == 1` 直接卷积无条件拆出 `film-dir-v`，这会引入一次整图 `rgba32float`（16 B/px）写回 + 末遍重读 + pass 边界。
   - 核查 `D-base` / `D-combo` 中 `Tri-X 400` 的 `1536×960`（135 画幅下 `r = 4`）：`film-dir-v` 单独耗时 `0.274 ms`，第 1、2 条叠加后 `dir-h + dir-v + dir-grain` 总计仅从 `1.560 ms` 降到 `1.418 ms`（含第 1 条颗粒收益）；而在 6×7 / 6×9 中画幅或低分辨率预览下，很多胶片 `r = 1..3`，拆出竖向 pass 反而可能略慢于合在末遍里直接读 3–7 个 L1 命中纹素。
   - **建议**：落地时以 `max_r` 做实测分界（例如 `max_r >= 4` 横向用 `smem`、`max_r >= 5` 或 `6` 才拆 `convolve_v_smem`，小半径走原有路径），既防退化，又使非 `smem` 路径在原生测试中保持活跃覆盖。
2. **`identity_conv` 改为静态只读初始化**：
   - 原型 `prototype-core.diff:546` 在每帧渲染中重复执行 `gpu.queue.write_buffer(&self.identity_conv, ...)` 写入恒定的单位核。
   - 落地应改为在 `NegativeStage::new` 中用 `create_buffer_init` 一次性初始化（并在 `blur.is_none()` 时同样绑定它，同时省去原代码第 1700 行的每帧写 `dir_conv`）。
3. **补足奇异尺寸、满半径与双路径逐位一致回归测试**：
   - 原型 `prof_dump_negative` 仅验证了 3 款三层片在 `2560×1600` / `1536×960`（均为 `64` 和 `4` 的整数倍）上的输出，未覆盖非对齐尺寸、富士第 4 层与 `r = 64` 满半径。
   - 若 Web 端按方案甲保留非 `smem` 路径，则本地原生测试默认不会覆盖 Web 端大半径所走的旧路径。建议在 `crates/spektrum-core/src/film/tests/gpu.rs` 新增专项测试，在 `r ∈ {0, 1, 12, 64}` 及奇异尺寸（如 `13×19`、`2559×1597`）下直接对比 `convolve_h_smem` / `convolve_v_smem` 与 `convolve_h` / `convolve_v` 输出**逐位相同**。

---

### 第 3 条：原生端关闭已有共享内存管线的清零（强烈建议立做，注意 2 处工程细节）

**4 处现有 `var<workgroup>` 着色器逐行安全核验结果（全部 100% 满足先写后读）：**

| 着色器与入口 | 共享变量 | 安全核验结论 |
|---|---|---|
| `film/grain_tile.wgsl`：`grain_synthesize` | `wg_crystals[300]` | 64 线程步进循环写入全部 300 项完整结构体（含 `idx >= cell_n` 分支），无早期 return，过 `workgroupBarrier()` 后读取。安全 |
| `film/grain_tile.wgsl`：`grain_mean_*` / `grain_max_*` / `grain_quantize_*` / `grain_sat_*` / `grain_calib_reduce` | `wg_f32[256]`、`wg_i32[256]`、`wg_v4[256]` | 均 `@workgroup_size(256)`，无早期 return，256 线程全写满对应下标并过屏障后归约/扫描（`grain_calib_reduce` 两轮间已有屏障）。安全 |
| `input_transform/input_transform.wgsl` & `input_transform_float.wgsl`：`halation_stats` | `stats_min/max/hi/lo[64]` | `@workgroup_size(64)`，无早期 return；即使极小图 `count < 64`，空闲线程仍写入局部变量初值（`±3e38` / `0`）并过屏障。安全 |
| `histogram/histogram.wgsl`：`compute_histogram` | `local_bins[259]` | 着色器第 25–29 行已由 256 线程并行 `atomicStore` 清零全部 259 项并过屏障。安全 |

**落地必须注意的 2 处细节：**
1. **不要在通用 `film/gpu.rs::make_compute` 里默认硬编码 `zero_initialize_workgroup_memory: false`**：通用构造函数默认关清零会埋下静默安全隐患——未来若在 `film/` 下新增带 `var<workgroup>` 的着色器却忘记手写全量初始化，原生端将读到未初始化垃圾值且 Web 端无法复现。应改为显式传参（或拆分 `make_compute_uninit`），仅在人工核对并在 WGSL 头部写明“先写后读”不变量的管线处显式关闭。
2. **补上 `histogram/gpu.rs`**：主报告第 180 行指出了 `histogram.wgsl` 也在吃清零，但第 195 行“改法”漏掉了 `crates/spektrum-core/src/histogram/gpu.rs:76`。尽管收益在测量噪声内，既然着色器已显式清零，一并设为 `false` 可避免原生端重复清零。

---

### 第 4 条：16 位 TIFF Deflate 改 `DeflateLevel::Fast`（强烈建议立做）

**复核确认：**
- 查阅 `tiff 0.11.3`（`src/encoder/compression/deflate.rs`）：`DeflateLevel::Balanced = 6`、`DeflateLevel::Fast = 1`，均为标准无损 Deflate。
- 核对 `docs/decisions.md`（D-36 第 7 条）：仅约定“TIFF 16 位默认无损压缩（Deflate）”，未限定档位，**不触发决策推翻**。
- 核对调用方：桌面端（`crates/spektrum-desktop/src/export.rs:316`）与 Web 端（`crates/spektrum-web-render/src/web.rs:489`）均经 `crates/spektrum-photo/src/export.rs:200` 的 `encode_tiff16_to_writer` 写出，修改 1 行两端同时受益（Web 端单线程 WASM 受益更大）。

**补充评估与顺带改进：**
- **无颗粒平滑图的体积取舍**：主报告仅测了 `±512` 与 `±64` 噪声图（−1% 到 +4%）；对关闭颗粒（`grain = 0`）或极细腻平滑画面的 16 位图，`Fast` 体积可能比 `Balanced` 多约 5%–15%（仍完全无损），但换取 6–7× 编码提速（桌面 6–9 s → ~1 s、Web 端省十余秒）在产品体验上明显划算。
- **Web 端编码缓冲预留（可选小项）**：`crates/spektrum-photo/src/export.rs:235` 的 `encode_tiff16_bytes` 当前使用 `Cursor::new(Vec::new())`，编码 45 MP 16 位 TIFF 时会多次倍增扩容拷贝 ~200 MB 缓冲，在 32 位 WASM 内存空间中容易抬高峰值占用；落地时可按需评估预分配策略。

---

## 三、对主报告第三至五节的复核与细节澄清

| 节次 | 复核结论 | 补充说明 / 细化纠正 |
|---|---|---|
| **第 5 条**（桌面导出读回流水化） | 完全准确，P2 合理 | `crates/spektrum-desktop/src/export.rs:175-240` 确实每块新建 staging、两次 `poll` 阻塞且 `.to_vec()` 拷贝；因总耗时 350 ms 远优于 PERF-03（2 s），当前无需提前改 |
| **第 6 条**（光晕低频图重建） | 结论合理，**细节需纠正** | 主报告称“主要是调度间的空隙”；核查 `film/gpu.rs:2101-2123`，`film-hal` 的 6 次 dispatch **已在同一个 `ComputePass` 内**，开销来自 pass 内纹理读写依赖屏障，以及单通道标量 `H`（`.x`）仍以 `rgba32float`（16 B/px）读写。整体仅 0.6–0.7 ms，维持 P2 |
| **第 7 条**（打开照片一次性开销） | 方向准确，**数值混入冷帧** | 核查 `raw/E-nozi0` 与 `raw/D-base`：报告所列光晕源统计 `66 ms` 与 2560 输入转换 `50 ms` 来自预热第 1 帧（GPU 唤醒 + 冷缓存）；热态下光晕源统计为 `24 ms`（2026-12-01 基线实测为 `11–13 ms`），1536 输入转换为 `28 ms`。输入转换偏慢的根因是 45 MP 面积平均期间每源像素对 768 KiB `linear_table` 做 3 次随机查表冲刷缓存；相对 RAW 解码仍属次要，维持 P2 |
| **第 8–9 条**（印放合并、100% 平移复用） | 完全准确 | 收益/架构代价评估公允 |
| **第四节**（外壳侧读回） | 完全准确 | 核对 `crates/spektrum-desktop/src/preview/readback.rs:153`，确为每帧新分配 ~16 MB `Vec` 拷贝；按 D-02 留到 HDR 阶段统一重审正确 |
| **第五节**（4 条否决方向） | 全部核对属实 | D-21（级间 f16 差 0.54 码值）、规格 §19.5（Metal 截断 0.329 个 10 位码值 / 1.3%–2.4% 翻边）、规格 §26.4（硬件采样误差 `1.09e-3`、快 0–0.2 ms）均与文档原文一致 |
| **方法学备注** | 两处细微瑕疵，不影响结论 | ① `D-base` / `D-combo` 在 `raw/` 中仅保留 1 轮记录（单项 `B3` / `C` / `E` 均 ≥ 2 轮），但与单项可加性吻合到 `0.08 ms`；② `prof_engine_passes` 的 `neg` 循环在中点 `i = iters / 2` 时 `exposure == 0.0` 命中了预热负片缓存（导致 `film-l1` 等出现 `39/40` 帧），因统计取中位数未影响结论 |

---

## 四、对主报告第六节 3 个待定问题的复核建议

1. **第 1–4 条是否落地与实施顺序**
   - **建议全部落地**，同意主报告排序：**第 3、4 条 → 第 1 条 → 第 2 条**。
   - **验收清单在主报告基础上追加 4 项**：
     - 第 3 条：`make_compute` 不默认静默关清零，显式标注并覆盖 `histogram/gpu.rs`；
     - 第 1 条：同步更新 `requirements.md`（SIM-04）、`decisions.md`（D-35 补充十 / D-38 补充二）、`architecture.md`、`film-model.md` §26.4–§26.5；确认 `round_to_f16` 保留；
     - 第 2 条：按实测设定小半径门槛；`identity_conv` 静态初始化；新增 `convolve_*_smem` 对 `convolve_*` 在 `r ∈ {0, 1, 12, 64}` 与奇异尺寸（如 `13×19`、`2559×1597`）下的逐位一致单测；
     - 逐字节回归核对补充 1 款富士 4 层彩负（如 `Pro 400H`）与 1 个非对齐视口尺寸。

2. **第 2 条 Web 端策略（方案甲 vs 方案乙）**
   - **同意“先甲后乙”**。
   - **架构合规确认**：方案甲**不违背 D-04 与“每个处理环节只有一份实现”原则**——新旧卷积都在 `spektrum-core` 同一 `spatial.wgsl` 内、数学求和顺序与输出逐字节一致，且 `convolve_h`（用于乳剂散射）与 `convolve_v_tex_c`（用于 `blur.is_none()` 与小半径门槛）本就保留，并非为 Web 端另建平行副本。
   - 鉴于 Firefox 的 WebGPU 同样走 `wgpu` + `naga` 且浏览器强制清零无法关闭，在 W5 完成 Chrome / Safari / Firefox 三端真机实测前，绝不应贸然在 `wasm32` 启用 12 KiB 共享内存卷积。

3. **第 1 条移动端显存增幅（D-38：Tier 2 峰值 18 → 24 MiB）**
   - **建议接受**。增幅仅 `+6 MiB`（单实例颗粒池峰值约 `73 → 79 MiB`，+8.2%），且仅当两槽同时缓存彩色 `256²` 时达到（典型交互 `128² + 256²` 仅从 `11.25 → 15 MiB`），仍比 Phase 4A 初版 `36 MiB` 少 1/3。配合 D-38 既有的 `Scheduler::release_caches()`，对现代移动端完全可控；若未来极低内存旧机型吃紧，仅需在移动端将 `MAX_GPU_GRAIN_BAKED` 降为 1（单槽 `12 MiB`）即可，无需为此放弃第 1 条的全链路提速。
