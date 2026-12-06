# Spektrum 桌面端打包与发布指南

> 适用范围：macOS（Apple Silicon，macOS 14+）与 Windows（x64，Windows 10 22H2 / Windows 11）。Linux 打包按当前排期暂缓，后续按需加入。

---

## 1. 产物清单与结构

由 [scripts/package-desktop.py](../scripts/package-desktop.py) 生成，本地与 GitHub Actions（[.github/workflows/release.yml](../.github/workflows/release.yml)）共用同一份逻辑：

| 平台 | 产物文件名 | 内部结构 | 签名状态 |
|---|---|---|---|
| **macOS**（Apple Silicon） | `Spektrum-<version>-macos-arm64.dmg` | `Spektrum.app`（`Contents/MacOS/Spektrum`、`Contents/Resources/Spektrum.icns`、`Contents/Resources/films/*.toml`、`Contents/Resources/licenses/`）+ `Applications` 快捷方式 | 填入 Secrets 后自动执行 Developer ID 签名与 Apple 公证；未填时自动产出未签名测试包 |
| **Windows**（x64） | `Spektrum-<version>-windows-x64.zip` | `Spektrum/`（`Spektrum.exe`、同级 `films/*.toml`、`licenses/`、`README.txt`） | 现阶段暂不签名（首次运行在 SmartScreen 选「更多信息 → 仍要运行」）；1.0 正式版按 D-08 接入 Certum 与 Velopack |

所有发行包自动排除手写的 `data/films/stocks.toml`，只装入生成的 34 份胶片包，并按 D-20 随包附带根目录 `LICENSE`（GPL-3.0-or-later）与 `vendor/rawler-0.8.0/LICENSE`（LGPL-2.1）。

---

## 2. 配置 macOS 签名与 Apple 公证（一次性）

购买 **Apple Developer Program** 账号过审后，按下面 4 步完成配置：

1. **创建并导出 `Developer ID Application` 证书（`.p12`）**：
   - 在 [developer.apple.com](https://developer.apple.com) → **Certificates, Identifiers & Profiles** → **Certificates** → 新建 **Developer ID Application** 证书并下载安装到本机「钥匙串访问」。
   - 在「钥匙串访问」→「登录」→「我的证书」中选中 `Developer ID Application: <你的名称> (<TeamID>)`，右键导出为 `.p12` 文件并设置一个导出密码。
   - 在终端将 `.p12` 转为 Base64（复制输出内容，不要带换行）：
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

## 3. 触发发布

### 方式 A：手动试跑（推荐首次先跑一次验证）
在 GitHub 仓库 → **Actions** → **Desktop Release** → **Run workflow**：
- 仅验证编译与打包：直接点运行（不勾 `create_draft_release`）。
- 产出仅自己可见的下载测试包：勾选 `create_draft_release`，流水线会在 GitHub Releases 创建一个 **Draft（草稿）** Release 并上传双平台包与 `SHA256SUMS.txt`，下载验证无误后可手动点击发布或删除。

### 方式 B：正式 / 预发版本发布（打 Tag 自动发布）
1. 更新根目录 `Cargo.toml` 的 `[workspace.package].version` 并提交。
2. 推送版本 tag（带 `-beta.1` / `-rc.1` 等后缀会自动标记为 GitHub Pre-release）：
   ```sh
   git tag v0.2.0-beta.1
   git push origin v0.2.0-beta.1
   ```
3. `Desktop Release` 会先创建草稿 Release，待 macOS 与 Windows 均打包上传并汇总 `SHA256SUMS.txt` 后，自动转为公开发布。

---

## 4. 本地打包命令（仅调试用）

macOS 本机直接生成未签名 `.dmg` 与 `.app`：
```sh
cargo build --release -p spektrum-desktop --locked
python3 scripts/package-desktop.py macos \
  --binary target/release/Spektrum \
  --output-dir bench-out/dist \
  --keep-app
```

Windows 本机直接生成便携 `.zip`：
```powershell
cargo build --release -p spektrum-desktop --locked
python scripts/package-desktop.py windows `
  --binary target/release/Spektrum.exe `
  --output-dir bench-out/dist
```
