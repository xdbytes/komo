# vendor/

这里存放 28 个原样锁定版本的 GPUI 系依赖源码（零改动，取自 crates.io 原包），以及 1 个经项目所有者批准加了 2 行 `wasm32` 调试计时补丁的 `rawler-0.8.0`（详见下文）。

## 为什么放进仓库

gpui-kit、gpui-pre 及其子 crate 在 crates.io 上都只有一个所有者（huacnlee）。为了不依赖这一个账号持续发布、也不受它日后改动的影响，锁定版本的源码直接放在仓库里，构建只用这里的副本（根目录 `Cargo.toml` 的 `[patch.crates-io]`）。

只放这一批：其余 700 多个依赖来自 crates.io，有多人维护，由 `Cargo.lock` 的校验和锁定。`zed-font-kit`、`zed-scap`、`zed-xim` 归 Zed 团队维护，也不放。`gpui-fast` 和 `gpui-fast-macros` 不参与编译（gpui-kit 的可选依赖，没打开），但它们在 `Cargo.lock` 里，crates.io 上没了会让依赖解析失败，所以一起放进来。

## 规则

- **不要手改这里的文件。** 要修 GPUI 的问题，先和项目所有者商量；确实要改，另开目录或用补丁说明，不要悄悄改原样副本。
- 这些 crate 是本地路径依赖，编译时会显示它们自己的警告（crates.io 依赖的警告默认被屏蔽）。目前只有 `gpui-pre` 的 1 条：Rust 1.100 弃用了 `fetch_update`。不影响使用，不要为消警告去改源码。
- 规范文档 `.claude/skills/` 和这里的版本要一致。

## 来源

2026-11-21 从本机 cargo 缓存里的 `.crate` 原包解压，每个原包的 sha256 都和 crates.io 记录的校验和（下表，取自改用本地副本前的 `Cargo.lock`）核对过。gpui-pre 0.3.12 是 zed@d2a4fb6 的快照；gpui-kit 0.10.0 对应 longbridge/gpui-kit 的 v0.10.0 标签（f697c3133d55）。

| crate | 版本 | crates.io sha256 |
|---|---|---|
| `gpui-base` | 0.10.0 | `4f4e5aff50636223b268a687ad5788ec54fa77c8e57ca9e53d158f19e0425d95` |
| `gpui-component` | 0.10.0 | `607c90f6985ac2b96e54102338994eaea143aff521375c6f9e7fc7ecb3ba3646` |
| `gpui-component-macros` | 0.10.0 | `510a438db463e4fcaec876a0cf76c3bfd900bc407207b0bc8c6076f91c09591b` |
| `gpui-fast` | 0.1.17 | `4481f1c7729d23de02a516384278293a4f95a3bdd4b735fc474076675fed9634` |
| `gpui-fast-macros` | 0.1.17 | `a6cb3d6ba41781dad8ea9f4b73e0eb122916e31dc9137c5af80eb06a5e750691` |
| `gpui-kit` | 0.10.0 | `228cc61c0a71c4908af2e903807a81d2deabc03ec0be7f22189d43cf552af098` |
| `gpui-kit-assets` | 0.10.0 | `655474e0a0069db561d7d4029f84de59e41c0f1afff2301b23e00329968d3148` |
| `gpui-pre` | 0.3.12 | `29db89613527079737f53752eab27fb65c9a7dd94979256c65a0e590c9fd34d8` |
| `gpui-pre-apple` | 0.3.12 | `a460605ec4e8cbcc9b213462a84b1d6cc3efe4ed8f0e18669659f07b2d5c6aec` |
| `gpui-pre-collections` | 0.3.12 | `cb60ece401b399fd5ec13911915b407b0c6efa1f6c9a9f66201aaac56c7ec39d` |
| `gpui-pre-derive-refineable` | 0.3.12 | `aeb2a3f5e6c9f300f432ae7989a81b262953ccfb3f9385be51cdc3303aef8858` |
| `gpui-pre-http-client` | 0.3.12 | `55245de7e3b6e219596fd98bb29555d6e3fe44c055d025960affeb11b894c048` |
| `gpui-pre-ios` | 0.3.12 | `10656f6db4bbedb60bd7fcbb8a70f7c7eeee45bc4582fb8933ca807d2ddf52ad` |
| `gpui-pre-linux` | 0.3.12 | `54bab418d0b7c027af9495f278619b46887362b3bd6446e246c87c5b0fa167df` |
| `gpui-pre-macos` | 0.3.12 | `2de7d3f4ad51ac387e822495db363fcc1188d349793365731d054444c4cb06ee` |
| `gpui-pre-macros` | 0.3.12 | `1c7f67904eced61ed42ae3320a9b4b388aed893f8547fffe9161ec425ad162eb` |
| `gpui-pre-platform` | 0.3.12 | `d2b785bdcbd229f762096aebf4f9ae913bdaa9db49794907cabaf516eb55227b` |
| `gpui-pre-refineable` | 0.3.12 | `4d197569e3b1fd84170f574bb866e95ecbc2625e7ae9443c877150eaf7d53374` |
| `gpui-pre-reqwest` | 0.12.15 | `05be23908e707966824f8c51a609904b7f30739e8d915e120a53c1b995ba964c` |
| `gpui-pre-scheduler` | 0.3.12 | `b1d3fa97eeb4ea233635b756684affe96db9e29fc2af8cdc269268bd7ff649fc` |
| `gpui-pre-shared-string` | 0.3.12 | `63c2ed1e44195079d4461b83a99845aa9a52ce8fcf1516410816670a03d32d94` |
| `gpui-pre-sum-tree` | 0.3.12 | `6085e61458366decd21491396b0b90b3adf928f2ec27e170c4d3c9fba455d536` |
| `gpui-pre-util` | 0.3.12 | `52ead57ff96b5a34e71d64758080347066d667e0c4bd4ff71e85f3a50643fa3e` |
| `gpui-pre-web` | 0.3.12 | `a85e775c6874257c63f9cf51d99f0aba13b3bc615ed8d47e7d5338e3b5941f6a` |
| `gpui-pre-wgpu` | 0.3.12 | `dc76608d385f6d0dcbad44504b1bf669dac3b7d7ffa2885acdb7c1c358caf852` |
| `gpui-pre-windows` | 0.3.12 | `7201762420222d5b5ce5bdf0056996199212a3349bfb2457a3a0238c688681f3` |
| `gpui-pre-ztracing` | 0.3.12 | `1043bbe8d711baf03e774b03bae6521155f017450b866dcaa987a07d978d660a` |
| `gpui-pre-ztracing-macro` | 0.3.12 | `85701631a9bbecf47e6d19f145e85e57767e7c50f7192d5b1bf65b5ef43cb373` |

## `rawler-0.8.0`（2026-11-28 经项目所有者批准引入，D-42 补充；2026-12-13 批准移植上游 ARW6 解码器）

- **来源**：crates.io `rawler 0.8.0`（LGPL-2.1，按 LGPL-2.1 第 3 条在本开源仓库下按 GPL-3.0-or-later 使用，仍严禁进入 `komo-core` 与闭源移动端），原包 sha256：`51cb9d46a5b34946878eb236d1180adec0806eee260738ce299517b083a232e8`（与 `Cargo.lock` 一致）。
- **最小补丁**：
  1. `src/decompressors/crx/decoder.rs` 仅在 `#[cfg(not(target_arch = "wasm32"))]` 下保留 `std::time::Instant::now()` 调试日志计时。原版在 `wasm32-unknown-unknown` 上调用 `Instant::now()` 会直接 `panic!("time not implemented on this platform")`（表现为 WASM `unreachable`），导致全部 Canon `.cr3` 无法在 Web 端解码；该补丁对桌面端行为零变化。
  2. 2026-12-13 经项目所有者批准，从上游 `dnglab/dnglab` PR #825（提交 `41cc1e012222d2bebbaf7623bf771ae5f0c356a4`，同为 LGPL-2.1）最小移植 Sony ARW 6.0 解码器（`src/decompressors/arw6/` 与 `src/decoders/arw.rs` 的 3 处接入，零新增依赖且完全兼容 `wasm32`），用于支持索尼 A7M5（`ILCE-7M5`）等 ARW6 压缩 RAW；因上游主干另新增了 `libloading`/`dirs` 等不兼容 `wasm32` 的传递依赖，故暂按最小移植引入。
- **裁剪**：移除仅供 rawler 自身集成测试使用的 `data/testdata/`（32 MiB YAML 快照），完整保留 `LICENSE`、`data/cameras/`、`data/lenses/` 与全部 `src/`。
- **退出条件**：上游 `rawler` 发布包含 ARW6 解码且兼容 `wasm32` 的正式版后，升级并评估移除本目录与对应 `[patch.crates-io]`。

## 升级步骤

成套升级，一次只升 gpui-kit 这一组：

1. 删掉根目录 `Cargo.toml` 末尾的 `[patch.crates-io]` 整段，把 `gpui-kit` 的 `=` 版本改成新版本。
2. `cargo update -p gpui-kit`，再 `cargo fetch`。用 `cargo tree -i gpui-pre` 确认新版本锁定的 gpui-pre 快照；查 crates.io 上锁文件里每个 `gpui-*` crate 的所有者，有变化先告诉项目所有者。
3. 删掉 `vendor/` 下的旧目录，从 cargo 缓存解压新版本（每个 `gpui-*` crate 一次），并用 `shasum -a 256` 核对原包和 `Cargo.lock` 里的 checksum：
   ```sh
   C=$(ls -d ~/.cargo/registry/cache/index.crates.io-*/ | head -1)
   tar -xzf "$C/<名字>-<版本>.crate" -C vendor/
   ```
4. 在 `Cargo.toml` 末尾重新写 `[patch.crates-io]`，每个 crate 一行 `<名字> = { path = "vendor/<名字>-<版本>" }`；更新本文件的表格。
5. 从新版本标签重新下载 `.claude/skills/` 里的规范，改 AGENTS.md 里的版本号。
6. 跑 `cargo test --workspace --all-features` 和预览基准测试，和 `docs/measurements/` 里的记录对比后再提交。
