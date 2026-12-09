# Spektrum 桌面端打包与发布指南（Velopack）

> 适用范围：macOS（Apple Silicon，macOS 14+）、Windows（x64，Windows 10 22H2 / Windows 11）与 Linux（x86_64 AppImage，基于 `ubuntu-22.04` / glibc 2.35 基线构建）。

---

## 1. 自动更新与产物结构

桌面端已接入 **Velopack**（`velopack` Rust SDK，MIT 许可，仅进 `spektrum-desktop`），采用 **自有静态源为主 + GitHub Releases 自动回退** 的双源架构（`PRV-01`、`D-08`）：
- **主更新源（Cloudflare R2）**：`https://updates.spektrum.cam`（正式版读 `stable/`、预发布版读 `beta/`），面向中国大陆与全球加速，避免直接访问 `api.github.com`（匿名限流 60 次/小时）与 `*.githubusercontent.com` 造成的超时与慢速；
- **备用更新源（GitHub Releases）**：固定指向 `https://github.com/xdbytes/spektrum`（`GithubSource`），当主源清单检查超过 8 秒、不可达或个别历史差分包缺失时，自动无缝回退，确保老版本永不失联；
- **隐私合规（`PRV-01`）**：客户端使用自定义无追踪 `StaticHttpSource`（不采用 Velopack 内置 `HttpSource`），请求纯静态路径、**零查询参数、不附带 `stagingId` 等任何设备标识**；启动后延迟 3 秒在后台静默检查更新，用户可在「设置 → 自动检查更新」中一键关闭，关闭后零网络请求；
- **跨版本增量更新**：CI 在打包前通过 `vpk download github` 自动拉取上一版历史包，生成 Delta 增量补丁（`-delta.nupkg`）；正式版同时同步到 R2 的 `stable/` 与 `beta/`（让预发布用户顺滑升回正式版），预发布版仅同步到 `beta/`。

由 [scripts/package-desktop.py](../scripts/package-desktop.py)、[scripts/sync-r2-updates.py](../scripts/sync-r2-updates.py) 与 `vpk` CLI 在 [.github/workflows/release.yml](../.github/workflows/release.yml) 中生成并同步：

| 平台 | 用户下载入口 | 自动更新元数据（随 Release 一并上传） | 签名状态 |
|---|---|---|---|
| **macOS**（Apple Silicon） | `Spektrum-<version>-macos-arm64.dmg`（内含 Velopack 注入更新引擎的 `Spektrum.app` + `Applications` 快捷方式） | `releases.osx.json`、`Spektrum-<version>-osx-full.nupkg`（及 `-delta.nupkg`）、`Spektrum-osx-Portable.zip` | 填入 6 个 Apple Secrets 后自动执行 Developer ID 签名与 Apple 公证（仅需 `Developer ID Application` 证书，无需单独的 Installer 证书）；未填时自动产出未签名测试包 |
| **Windows**（x64） | `Spektrum-win-Setup.exe`（安装版，推荐）与 `Spektrum-win-Portable.zip`（便携版） | `releases.win.json`、`RELEASES`、`Spektrum-<version>-full.nupkg`（及 `-delta.nupkg`，Windows 频道文件名不带 `win`） | 现阶段暂不签名（首次运行在 SmartScreen 选「更多信息 → 仍要运行」）；1.0 正式版按 D-08 接入 Certum 开源证书 |
| **Linux**（x86_64） | `Spektrum.AppImage`（在 `ubuntu-22.04` / glibc 2.35 基线构建，含应用内自更新与桌面菜单图标） | `releases.linux.json`、`Spektrum-<version>-linux-full.nupkg`（及 `-delta.nupkg`） | 无需平台签名；需 Vulkan 驱动，如系统无 FUSE 2 请安装 `libfuse2` 或附加 `--appimage-extract-and-run` |

- **Linux 包体积**：Linux 发行构建设 `CARGO_PROFILE_RELEASE_STRIP=debuginfo` 剥掉 DWARF（v0.1.3 实测主程序 422 MB 里 `.debug_*` 占 338 MB，剥掉后约 85 MB、压缩约 27 MB），保留符号表；macOS / Windows 的调试信息本来就不进发行包。Velopack 在 Linux 上把整个 AppImage 当一个文件做差分，压缩后的 squashfs 差分几乎无效（v0.1.3 增量包 91.7 MB / 完整包 97.2 MB），所以 Linux 用户每次更新基本等于下载完整包。
- **CI 令牌**：所有 `actions/checkout` 设 `persist-credentials: false`，可写 Release 的令牌只经 `GH_TOKEN` 交给建 Release、拉历史包、上传和发布这几步，构建时依赖的构建脚本读不到。

所有发行包自动排除手写的 `data/films/stocks.toml`，装入生成的 34 份胶片包，并按 D-20 随包附带根目录 `LICENSE`（GPL-3.0-or-later）与 `vendor/rawler-0.8.0/LICENSE`（LGPL-2.1）。

---

## 2. 配置 Cloudflare R2 自动更新源（一次性）

面向中国大陆与全球加速，无需 ICP 备案且享受 R2 免费额度（10 GB 存储、零出站流量费）：

1. **启用 R2 并创建存储桶**：
   - 登录 Cloudflare Dashboard → 左侧 **R2 Object Storage** → 完成 R2 开通（免费层不扣费）。
   - 新建存储桶，命名为 `spektrum-updates`（Location 选 `Automatic` 或 `APAC`）。
2. **绑定自定义域名**：
   - 进入 `spektrum-updates` → **Settings** → **Public Access** → **Custom Domains** → 添加 `updates.spektrum.cam`（Cloudflare 会自动在 `spektrum.cam` 区域下创建对应 DNS 记录与证书）。
3. **创建最小权限 R2 API Token**：
   - 进入 **R2** → **Manage R2 API Tokens** → **Create API Token**，权限选择 **Object Read & Write**，作用域仅限 `spektrum-updates` 桶，记下生成的 **Access Key ID** 与 **Secret Access Key**。
4. **在 GitHub 仓库配置 R2 Secrets**（`https://github.com/xdbytes/spektrum/settings/secrets/actions`）：

   | Secret 名称 | 必填 | 内容说明 |
   |---|---|---|
   | `R2_ACCOUNT_ID` | 是 | Cloudflare Account ID |
   | `R2_BUCKET` | 是 | R2 存储桶名称，例如 `spektrum-updates` |
   | `R2_ACCESS_KEY_ID` | 是 | 第 3 步生成的 R2 Access Key ID |
   | `R2_SECRET_ACCESS_KEY` | 是 | 第 3 步生成的 R2 Secret Access Key |
   | `CF_ZONE_ID` | 否 | `spektrum.cam` 的 Cloudflare Zone ID（配合下方 Token 实现发版即刻刷新清单缓存） |
   | `CF_CACHE_PURGE_TOKEN` | 否 | 仅授予 `Zone.Cache Purge` 权限的 Cloudflare API Token（未填时清单最多 5 分钟自然过期） |

   > 未配置上述 4 个必填 Secrets 时，`Desktop Release` 会跳过 R2 同步而不阻塞 GitHub Release，客户端会自动回退至 GitHub Releases。
5. **本地补传既有版本（可选）**：
   首次启用 R2 后，可将最新已发布的 GitHub Release 一次性同步到 R2：
   ```sh
   mkdir -p /tmp/spektrum-sync && gh release download v0.1.4 --dir /tmp/spektrum-sync --clobber
   R2_ACCOUNT_ID=... R2_BUCKET=spektrum-updates R2_ACCESS_KEY_ID=... R2_SECRET_ACCESS_KEY=... \
     python3 scripts/sync-r2-updates.py --dir /tmp/spektrum-sync --tracks stable beta
   ```

---

## 3. 配置 macOS 签名与 Apple 公证（一次性）

购买 **Apple Developer Program** 账号过审后，按下面 3 步完成配置：

1. **创建并导出 `Developer ID Application` 证书（`.p12`）**：
   - 在 [developer.apple.com](https://developer.apple.com) → **Certificates, Identifiers & Profiles** → **Certificates** → 新建 **Developer ID Application** 证书并下载安装到本机「钥匙串访问」。
   - 在「钥匙串访问」→「登录」→「我的证书」中选中 `Developer ID Application: <你的名称> (<TeamID>)`，右键导出为 `.p12` 文件并设置导出密码。
   - 在终端将 `.p12` 转为 Base64（复制输出内容，不含换行）：
     ```sh
     base64 -i DeveloperID.p12 | tr -d '\n' | pbcopy
     ```
2. **生成 App 专用密码**：
   - 登录 [appleid.apple.com](https://appleid.apple.com) → **登录与安全** → **App 专用密码**，为 `Spektrum Notarization` 生成一个专用密码。
3. **在 GitHub 仓库配置 6 个 Secrets**：
   打开 `https://github.com/xdbytes/spektrum/settings/secrets/actions`，新增以下 Repository Secrets：

   | Secret 名称 | 内容说明 |
   |---|---|
   | `APPLE_CERTIFICATE_P12_BASE64` | 第 1 步生成的 `.p12` Base64 字符串 |
   | `APPLE_CERTIFICATE_PASSWORD` | 导出 `.p12` 时设置的密码 |
   | `APPLE_SIGNING_IDENTITY` | 证书完整通用名，例如 `Developer ID Application: Your Name (ABCDE12345)` |
   | `APPLE_ID` | Apple Developer 账号邮箱 |
   | `APPLE_TEAM_ID` | 10 位 Apple Team ID（可在 developer.apple.com 右上角 Membership 中查看） |
   | `APPLE_APP_SPECIFIC_PASSWORD` | 第 2 步生成的 App 专用密码 |

---

## 4. 触发发布

### 方式 A：手动触发（支持单平台发版与草稿试跑）
在 GitHub 仓库 → **Actions** → **Desktop Release** → **Run workflow**，按需选择：
- `platforms`：`all` / `macos` / `windows` / `linux`（例如可先单独发 `windows` 或 `linux`，等 macOS 证书过审后再补发 `macos`）；
- `release_mode`：
  - `none`：仅验证编译与 Velopack 打包，不创建 Release；
  - `draft`：创建仅仓库成员可见的 Draft Release 并上传产物；
  - `publish`：构建打包完毕后直接公开发布 GitHub Release。

### 方式 B：正式 / 预发版本发布（打 Tag 自动发布）
1. 更新根目录 `Cargo.toml` 的 `[workspace.package].version`（版本号只有这一处真实来源），再跑一次 `cargo metadata --format-version 1 >/dev/null`（同步 `Cargo.lock`）和 `pnpm -C web run build:catalog`（重新生成 `web/src/data/catalog.generated.ts` 里的 `APP_VERSION`），把这三个文件一起提交。
2. 推送版本 tag（带 `-beta.1` / `-rc.1` 等后缀会自动标记为 GitHub Pre-release）：
   ```sh
   git tag v0.2.0-beta.1
   git push origin v0.2.0-beta.1
   ```
3. `Desktop Release` 会先创建草稿 Release，待 macOS、Windows 与 Linux 均完成 Velopack 打包上传并汇总 `SHA256SUMS.txt` 后，自动转为公开发布。

> **版本号核对**：流水线第一步核对 tag（或手动触发时填的版本号）与 `Cargo.toml` 的 `[workspace.package].version`，对不上直接失败、不开始构建。程序的关于页、附属文件、导出元数据与预发布判断都读 `Cargo.toml`，更新包的版本号取自 tag，两者不一致会让预发布用户收不到后续预发布、关于页显示错版本。所以 tag 一定打在改过版本号的那次提交上；手动触发时版本号留空即可。

---

## 5. 本地打包命令（调试用）

不依赖 `vpk` 的本地直出测试包（仅验证包结构与启动，不含自动更新引擎）：
```sh
# macOS
cargo build --release -p spektrum-desktop --locked
python3 scripts/package-desktop.py macos \
  --binary target/release/Spektrum \
  --output-dir bench-out/dist \
  --keep-app
```
```powershell
# Windows
cargo build --release -p spektrum-desktop --locked
python scripts/package-desktop.py windows `
  --binary target/release/Spektrum.exe `
  --output-dir bench-out/dist
```
```sh
# Linux（本地直出便携 .tar.gz，不依赖 vpk）
cargo build --release -p spektrum-desktop --locked
python3 scripts/package-desktop.py linux \
  --binary target/release/Spektrum \
  --output-dir bench-out/dist
```
