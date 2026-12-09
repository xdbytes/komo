#!/usr/bin/env python3
"""Komo 桌面端打包脚本（配合 Velopack `vpk` CLI，支持 macOS Apple Silicon、Windows x64 与 Linux x86_64）。

仅使用 Python 3 标准库，供本地构建与 `.github/workflows/release.yml` 共用：
- 自动装入 `data/films/` 下全部生成的胶片包（严格排除手写清单 `stocks.toml`）；
- 自动随包附带项目 GPL-3.0 许可证与 `rawler` 的 LGPL-2.1 许可证（D-20）；
- 支持为 Velopack 准备干净的 staging 目录（`stage-macos` / `stage-windows` / `stage-linux`）、
  从 Velopack 产出的签名公证 `.app` 封装拖拽安装 `.dmg`（`macos-dmg-from-velopack`）、
  筛选本次发版资产（`collect-velopack`）以及统一汇总主安装包 `SHA256SUMS.txt`（`write-checksums`）；
- 同时保留不依赖 `vpk` 的本地直出测试包命令（`macos` / `windows` / `linux`）。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import plistlib
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

# 强制 stdout/stderr 使用 UTF-8（Windows CI 默认代码页为 cp1252，直接打印中文会抛 UnicodeEncodeError）。
for _stream in (sys.stdout, sys.stderr):
    if hasattr(_stream, "reconfigure"):
        _stream.reconfigure(encoding="utf-8", errors="replace")

REPO_ROOT = Path(__file__).resolve().parent.parent
FILMS_DIR = REPO_ROOT / "data" / "films"
LOGO_DIR = REPO_ROOT / "assets" / "logo"
ROOT_LICENSE = REPO_ROOT / "LICENSE"
RAWLER_LICENSE = REPO_ROOT / "vendor" / "rawler-0.8.0" / "LICENSE"

BUNDLE_ID = "com.komocam.desktop"
APP_NAME = "Komo"
MIN_MACOS_VERSION = "14.0"

WINDOWS_README = """Komo — Spectral Film Simulation Darkroom
=============================================

[中文]
1. 推荐使用安装版（Komo-win-Setup.exe），安装后支持应用内自动增量更新；
   如果使用便携压缩包，请先完整解压到任意目录，保留同级 films 文件夹，再双击 Komo.exe。
2. 当前版本尚未进行 Windows 代码签名。首次运行时如果弹出 Windows Defender
   SmartScreen 提示“Windows 已保护你的电脑”，请点击“更多信息” -> “仍要运行”。
3. 您的设置、预设、日志与附属文件保存在 %LocalAppData%\\Komo，不会写入程序目录。
4. 系统要求：Windows 10 22H2 / Windows 11（x64），支持 DirectX 12 或 Vulkan 的显卡。

[English]
1. We recommend Komo-win-Setup.exe for automatic delta updates.
   If using the portable archive, extract all files first (keeping the adjacent `films`
   folder intact), then double-click Komo.exe.
2. This build is not yet Windows code-signed. If Windows Defender SmartScreen displays
   "Windows protected your PC", click "More info" -> "Run anyway".
3. Settings, presets, logs, and fallback sidecars are stored in %LocalAppData%\\Komo.
4. Requirements: Windows 10 22H2 / Windows 11 (x64) with a DirectX 12 or Vulkan GPU.

Website: https://komocam.com
Source:  https://github.com/xdbytes/komo
License: GPL-3.0-or-later (see licenses/ directory, including rawler LGPL-2.1)
"""

LINUX_README = """Komo — Spectral Film Simulation Darkroom
=============================================

[中文]
1. 推荐使用 Velopack AppImage（Komo.AppImage），下载后赋予执行权限直接运行，支持应用内自动增量更新：
   chmod +x Komo.AppImage
   ./Komo.AppImage
   若系统未预装 FUSE 2（例如 Ubuntu 22.04 / 24.04），请先安装 libfuse2，或附带 --appimage-extract-and-run 运行。
   如使用便携压缩包（.tar.gz），请完整解压并保留同级 films 目录，再运行 ./Komo。
2. 您的设置、预设、日志与附属文件保存在 $XDG_DATA_HOME/komo（默认 ~/.local/share/komo），不会写入程序目录。
3. 系统要求：x86_64 Linux（glibc 2.35+，兼容 Ubuntu 22.04+、Debian 12+、Fedora、Arch 等主流发行版），支持 Vulkan 的显卡驱动（Wayland / X11）。

[English]
1. We recommend the Velopack AppImage (Komo.AppImage) for automatic delta updates:
   chmod +x Komo.AppImage
   ./Komo.AppImage
   On distributions without FUSE 2 (e.g., Ubuntu 22.04 / 24.04), install libfuse2 or run with --appimage-extract-and-run.
   If using the portable .tar.gz archive, extract all files keeping the adjacent `films` folder intact, then run ./Komo.
2. Settings, presets, logs, and fallback sidecars are stored in $XDG_DATA_HOME/komo (default ~/.local/share/komo).
3. Requirements: x86_64 Linux (glibc 2.35+, compatible with Ubuntu 22.04+, Debian 12+, Fedora, Arch, etc.) with Vulkan GPU drivers (Wayland / X11).

Website: https://komocam.com
Source:  https://github.com/xdbytes/komo
License: GPL-3.0-or-later (see licenses/ directory, including rawler LGPL-2.1)
"""


def read_workspace_version() -> str:
    """从根目录 Cargo.toml 的 [workspace.package] 读取版本号。"""
    cargo_toml = (REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
    in_ws_pkg = False
    for line in cargo_toml.splitlines():
        stripped = line.strip()
        if stripped.startswith("["):
            in_ws_pkg = stripped == "[workspace.package]"
            continue
        if in_ws_pkg:
            match = re.match(r'^version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    raise RuntimeError("无法从 Cargo.toml 读取 [workspace.package].version")


def normalize_version(raw: str | None) -> str:
    version = (raw or read_workspace_version()).strip()
    if version.startswith("v") and len(version) > 1 and version[1].isdigit():
        version = version[1:]
    if not version:
        raise RuntimeError("版本号不能为空")
    return version


def numeric_bundle_version(version: str) -> str:
    """提取适合 macOS CFBundleVersion 的纯数字点分版本号（Apple 公证要求）。"""
    match = re.match(r"^(\d+(?:\.\d+){0,2})", version)
    if not match:
        raise RuntimeError(f"版本号 {version!r} 无法提取有效的 CFBundleVersion")
    return match.group(1)


def collect_film_packs() -> list[Path]:
    """收集所有生成的胶片包（排除手写清单 stocks.toml）。"""
    if not FILMS_DIR.is_dir():
        raise RuntimeError(f"找不到胶片目录：{FILMS_DIR}")
    packs = sorted(
        path
        for path in FILMS_DIR.iterdir()
        if path.is_file() and path.suffix == ".toml" and path.name != "stocks.toml"
    )
    if not packs:
        raise RuntimeError(f"胶片目录 {FILMS_DIR} 中没有找到任何胶片包")
    return packs


def copy_films_and_licenses(films_dst: Path, licenses_dst: Path) -> int:
    films_dst.mkdir(parents=True, exist_ok=True)
    licenses_dst.mkdir(parents=True, exist_ok=True)

    packs = collect_film_packs()
    for pack in packs:
        shutil.copy2(pack, films_dst / pack.name)

    if not ROOT_LICENSE.is_file():
        raise RuntimeError(f"找不到项目许可证文件：{ROOT_LICENSE}")
    if not RAWLER_LICENSE.is_file():
        raise RuntimeError(f"找不到 rawler LGPL-2.1 许可证文件：{RAWLER_LICENSE}")

    shutil.copy2(ROOT_LICENSE, licenses_dst / "LICENSE")
    shutil.copy2(RAWLER_LICENSE, licenses_dst / "LICENSE-rawler-LGPL-2.1.txt")
    return len(packs)


def write_sha256(artifact: Path) -> Path:
    digest = hashlib.sha256()
    with artifact.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    checksum_path = artifact.with_name(f"{artifact.name}.sha256")
    checksum_path.write_text(f"{digest.hexdigest()}  {artifact.name}\n", encoding="utf-8")
    return checksum_path


def run_cmd(cmd: list[str], *, redact_indices: set[int] | None = None) -> None:
    printable = [
        "***" if redact_indices and i in redact_indices else arg for i, arg in enumerate(cmd)
    ]
    print(f"+ {' '.join(printable)}", flush=True)
    subprocess.run(cmd, check=True)


def build_macos_plist(version: str) -> bytes:
    plist = {
        "CFBundleDevelopmentRegion": "zh_CN",
        "CFBundleDisplayName": APP_NAME,
        "CFBundleExecutable": APP_NAME,
        "CFBundleIconFile": f"{APP_NAME}.icns",
        "CFBundleIdentifier": BUNDLE_ID,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleLocalizations": ["zh_CN", "en", "ko", "ru", "de", "es", "ja"],
        "CFBundleName": APP_NAME,
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": numeric_bundle_version(version),
        "LSApplicationCategoryType": "public.app-category.photography",
        "LSMinimumSystemVersion": MIN_MACOS_VERSION,
        "NSHighResolutionCapable": True,
        "NSHumanReadableCopyright": "GPL-3.0-or-later",
        "NSSupportsAutomaticGraphicsSwitching": True,
    }
    return plistlib.dumps(plist, fmt=plistlib.FMT_XML, sort_keys=True)


def assemble_macos_app(binary: Path, app_dir: Path, version: str) -> None:
    icns_src = LOGO_DIR / f"{APP_NAME}.icns"
    if not icns_src.is_file():
        # 品牌图标尚未重新生成前，回退使用既有原稿图标文件。
        fallback_icns = LOGO_DIR / "Spektrum.icns"
        if fallback_icns.is_file():
            icns_src = fallback_icns
        else:
            raise RuntimeError(f"找不到 macOS 图标：{icns_src}")

    if app_dir.exists():
        shutil.rmtree(app_dir)

    contents_dir = app_dir / "Contents"
    macos_dir = contents_dir / "MacOS"
    resources_dir = contents_dir / "Resources"
    macos_dir.mkdir(parents=True, exist_ok=True)
    resources_dir.mkdir(parents=True, exist_ok=True)

    (contents_dir / "Info.plist").write_bytes(build_macos_plist(version))
    exe_dst = macos_dir / APP_NAME
    shutil.copy2(binary, exe_dst)
    exe_dst.chmod(exe_dst.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    shutil.copy2(icns_src, resources_dir / f"{APP_NAME}.icns")

    pack_count = copy_films_and_licenses(
        resources_dir / "films",
        resources_dir / "licenses",
    )
    print(f"已装入 {pack_count} 份胶片包与 2 份许可证到 {app_dir}", flush=True)
    run_cmd(["xattr", "-cr", str(app_dir)])


def create_dmg_from_app(
    app_dir: Path,
    dmg_path: Path,
    sign_identity: str,
    notarize: bool,
    notary_profile: str,
) -> None:
    if not app_dir.is_dir():
        raise RuntimeError(f"找不到 Komo.app：{app_dir}")
    if notarize and not sign_identity:
        raise RuntimeError("启用 Apple 公证前必须先提供签名身份")

    with tempfile.TemporaryDirectory(prefix="komo-dmg-") as tmp:
        stage_dir = Path(tmp) / "dmg-stage"
        stage_dir.mkdir()
        run_cmd(["ditto", str(app_dir), str(stage_dir / f"{APP_NAME}.app")])
        (stage_dir / "Applications").symlink_to("/Applications")

        if dmg_path.exists():
            dmg_path.unlink()
        run_cmd(
            [
                "hdiutil",
                "create",
                "-volname",
                APP_NAME,
                "-srcfolder",
                str(stage_dir),
                "-ov",
                "-format",
                "UDZO",
                str(dmg_path),
            ]
        )

    if sign_identity:
        run_cmd(
            [
                "codesign",
                "--force",
                "--timestamp",
                "--sign",
                sign_identity,
                str(dmg_path),
            ]
        )
        run_cmd(["codesign", "--verify", "--verbose=2", str(dmg_path)])

    if notarize:
        notarize_macos_dmg(dmg_path, notary_profile)


def notarize_macos_dmg(dmg_path: Path, notary_profile: str) -> None:
    profile = (notary_profile or os.environ.get("APPLE_NOTARY_PROFILE", "")).strip()
    if profile:
        run_cmd(
            [
                "xcrun",
                "notarytool",
                "submit",
                str(dmg_path),
                "--keychain-profile",
                profile,
                "--wait",
            ]
        )
    else:
        apple_id = os.environ.get("APPLE_ID", "").strip()
        team_id = os.environ.get("APPLE_TEAM_ID", "").strip()
        password = os.environ.get("APPLE_APP_SPECIFIC_PASSWORD", "").strip()
        if not (apple_id and team_id and password):
            raise RuntimeError(
                "启用 --notarize 需要 --notary-profile，或设置环境变量 "
                "APPLE_ID、APPLE_TEAM_ID、APPLE_APP_SPECIFIC_PASSWORD"
            )
        cmd = [
            "xcrun",
            "notarytool",
            "submit",
            str(dmg_path),
            "--apple-id",
            apple_id,
            "--team-id",
            team_id,
            "--password",
            password,
            "--wait",
        ]
        run_cmd(cmd, redact_indices={cmd.index(password)})

    run_cmd(["xcrun", "stapler", "staple", str(dmg_path)])
    run_cmd(["xcrun", "stapler", "validate", str(dmg_path)])


def cmd_stage_macos(args: argparse.Namespace) -> None:
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"找不到 macOS 可执行文件：{binary}")
    version = normalize_version(args.version)
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    app_dir = output_dir / f"{APP_NAME}.app"
    assemble_macos_app(binary, app_dir, version)
    print(f"macOS staging 完成：{app_dir}", flush=True)


def cmd_macos_dmg_from_velopack(args: argparse.Namespace) -> None:
    if args.portable_zip:
        portable_zip = Path(args.portable_zip).resolve()
    elif args.dist_dir:
        dist_dir = Path(args.dist_dir).resolve()
        candidates = sorted(
            p
            for p in dist_dir.iterdir()
            if p.is_file() and p.name.lower().endswith("portable.zip")
        )
        if not candidates:
            raise RuntimeError(f"在 {dist_dir} 中未找到 Velopack macOS *Portable.zip")
        portable_zip = candidates[0]
    else:
        raise RuntimeError("请提供 --portable-zip 或 --dist-dir")

    if not portable_zip.is_file():
        raise RuntimeError(f"找不到 Velopack macOS 便携包：{portable_zip}")

    version = normalize_version(args.version)
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    dmg_path = output_dir / f"{APP_NAME}-{version}-macos-arm64.dmg"

    sign_identity = (args.sign_identity or os.environ.get("APPLE_SIGNING_IDENTITY", "")).strip()
    notary_profile = (args.notary_profile or os.environ.get("APPLE_NOTARY_PROFILE", "")).strip()

    with tempfile.TemporaryDirectory(prefix="komo-vpk-dmg-") as tmp:
        unpack_dir = Path(tmp) / "unpacked"
        unpack_dir.mkdir()
        # 使用 ditto -xk 完整保留 Velopack 注入的 UpdateMac 可执行位、签名与公证票据。
        run_cmd(["ditto", "-xk", str(portable_zip), str(unpack_dir)])
        apps = sorted(unpack_dir.rglob("*.app"))
        if not apps:
            raise RuntimeError(f"{portable_zip} 中未找到 .app 程序包")
        create_dmg_from_app(
            apps[0],
            dmg_path,
            sign_identity=sign_identity,
            notarize=bool(args.notarize),
            notary_profile=notary_profile,
        )

    print(f"macOS Velopack .dmg 打包完成：{dmg_path}", flush=True)


def cmd_macos_direct(args: argparse.Namespace) -> None:
    """不依赖 vpk 的本地直出测试 .dmg（不含自动更新引擎）。"""
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"找不到 macOS 可执行文件：{binary}")

    version = normalize_version(args.version)
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    sign_identity = (args.sign_identity or os.environ.get("APPLE_SIGNING_IDENTITY", "")).strip()
    notary_profile = (args.notary_profile or os.environ.get("APPLE_NOTARY_PROFILE", "")).strip()
    dmg_path = output_dir / f"{APP_NAME}-{version}-macos-arm64.dmg"

    with tempfile.TemporaryDirectory(prefix="komo-macos-") as tmp:
        app_dir = Path(tmp) / f"{APP_NAME}.app"
        assemble_macos_app(binary, app_dir, version)

        if sign_identity:
            run_cmd(
                [
                    "codesign",
                    "--force",
                    "--options",
                    "runtime",
                    "--timestamp",
                    "--sign",
                    sign_identity,
                    str(app_dir),
                ]
            )
            run_cmd(["codesign", "--verify", "--deep", "--strict", "--verbose=2", str(app_dir)])
        else:
            print("未指定签名身份，本次产出未签名 macOS 测试包。", flush=True)

        if args.keep_app:
            kept_app = output_dir / f"{APP_NAME}.app"
            if kept_app.exists():
                shutil.rmtree(kept_app)
            run_cmd(["ditto", str(app_dir), str(kept_app)])

        create_dmg_from_app(
            app_dir,
            dmg_path,
            sign_identity=sign_identity,
            notarize=bool(args.notarize),
            notary_profile=notary_profile,
        )

    checksum = write_sha256(dmg_path)
    print(f"macOS 本地打包完成：{dmg_path}", flush=True)
    print(f"SHA-256 校验：{checksum}", flush=True)


def assemble_windows_dir(binary: Path, target_dir: Path) -> None:
    if target_dir.exists():
        shutil.rmtree(target_dir)
    target_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(binary, target_dir / f"{APP_NAME}.exe")
    pack_count = copy_films_and_licenses(
        target_dir / "films",
        target_dir / "licenses",
    )
    (target_dir / "README.txt").write_bytes(
        WINDOWS_README.replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8")
    )
    print(f"已装入 {pack_count} 份胶片包与 2 份许可证到 {target_dir}", flush=True)


def cmd_stage_windows(args: argparse.Namespace) -> None:
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"找不到 Windows 可执行文件：{binary}")
    output_dir = Path(args.output_dir).resolve()
    target_dir = output_dir / APP_NAME
    assemble_windows_dir(binary, target_dir)
    print(f"Windows staging 完成：{target_dir}", flush=True)


def cmd_windows_direct(args: argparse.Namespace) -> None:
    """不依赖 vpk 的本地直出便携 .zip（不含自动更新引擎）。"""
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"找不到 Windows 可执行文件：{binary}")

    version = normalize_version(args.version)
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    zip_path = output_dir / f"{APP_NAME}-{version}-windows-x64.zip"

    with tempfile.TemporaryDirectory(prefix="komo-windows-") as tmp:
        root_dir = Path(tmp) / APP_NAME
        assemble_windows_dir(binary, root_dir)

        if zip_path.exists():
            zip_path.unlink()
        with zipfile.ZipFile(
            zip_path,
            mode="w",
            compression=zipfile.ZIP_DEFLATED,
            compresslevel=9,
        ) as archive:
            for file_path in sorted(root_dir.rglob("*")):
                if file_path.is_file():
                    arcname = file_path.relative_to(root_dir.parent).as_posix()
                    archive.write(file_path, arcname=arcname)

    checksum = write_sha256(zip_path)
    print(f"Windows 本地打包完成：{zip_path}", flush=True)
    print(f"SHA-256 校验：{checksum}", flush=True)


def assemble_linux_dir(binary: Path, target_dir: Path) -> None:
    if target_dir.exists():
        shutil.rmtree(target_dir)
    target_dir.mkdir(parents=True, exist_ok=True)
    exe_dst = target_dir / APP_NAME
    shutil.copy2(binary, exe_dst)
    exe_dst.chmod(exe_dst.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    pack_count = copy_films_and_licenses(
        target_dir / "films",
        target_dir / "licenses",
    )
    (target_dir / "README.txt").write_text(
        LINUX_README.replace("\r\n", "\n"),
        encoding="utf-8",
    )
    print(f"已装入 {pack_count} 份胶片包与 2 份许可证到 {target_dir}", flush=True)


def cmd_stage_linux(args: argparse.Namespace) -> None:
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"找不到 Linux 可执行文件：{binary}")
    output_dir = Path(args.output_dir).resolve()
    target_dir = output_dir / APP_NAME
    assemble_linux_dir(binary, target_dir)
    print(f"Linux staging 完成：{target_dir}", flush=True)


def cmd_linux_direct(args: argparse.Namespace) -> None:
    """不依赖 vpk 的本地直出便携 .tar.gz（不含自动更新引擎）。"""
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"找不到 Linux 可执行文件：{binary}")

    version = normalize_version(args.version)
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    tar_path = output_dir / f"{APP_NAME}-{version}-linux-x64.tar.gz"

    with tempfile.TemporaryDirectory(prefix="komo-linux-") as tmp:
        root_dir = Path(tmp) / APP_NAME
        assemble_linux_dir(binary, root_dir)

        if tar_path.exists():
            tar_path.unlink()
        with tarfile.open(tar_path, mode="w:gz", compresslevel=9) as archive:
            for file_path in sorted(root_dir.rglob("*")):
                if file_path.is_file():
                    arcname = file_path.relative_to(root_dir.parent).as_posix()
                    archive.add(file_path, arcname=arcname)

    checksum = write_sha256(tar_path)
    print(f"Linux 本地打包完成：{tar_path}", flush=True)
    print(f"SHA-256 校验：{checksum}", flush=True)


def _ci_get(mapping: dict, key: str):
    """不区分大小写地读取 JSON 对象字段。"""
    target = key.lower()
    for k, v in mapping.items():
        if isinstance(k, str) and k.lower() == target:
            return v
    return None


def is_primary_installer_name(name: str, *, channel: str | None = None) -> bool:
    """判断是否为面向用户下载的主安装包（macOS 排除打包中间产物 *Portable.zip）。"""
    lower = name.lower()
    if lower.endswith("portable.zip") and (
        (channel is not None and channel.lower() == "osx") or "-osx-" in lower
    ):
        return False
    return lower.endswith(("setup.exe", "portable.zip", ".dmg", ".pkg", ".appimage"))


def cmd_collect_velopack(args: argparse.Namespace) -> None:
    """从 Velopack 输出目录筛选本次发版资产（精准解析 releases.<channel>.json，排除旧版历史 .nupkg 与 macOS 中间便携包）。"""
    dist_dir = Path(args.dist_dir).resolve()
    if not dist_dir.is_dir():
        raise RuntimeError(f"找不到 Velopack 输出目录：{dist_dir}")

    version = normalize_version(args.version)
    channel = args.channel.strip()
    manifest_out = Path(args.manifest_out).resolve()

    all_files = sorted(entry for entry in dist_dir.iterdir() if entry.is_file())
    print(f"扫描 {dist_dir}（共 {len(all_files)} 个文件）：", flush=True)
    for entry in all_files:
        print(f"  * {entry.name}", flush=True)

    feed_path = dist_dir / f"releases.{channel}.json"
    if not feed_path.is_file():
        raise RuntimeError(f"在 {dist_dir} 中未找到 Velopack 更新清单 {feed_path.name}")

    # 从 releases.<channel>.json 精确提取当前版本的全部 .nupkg 文件名，避免依赖命名规律猜测。
    feed_data = json.loads(feed_path.read_text(encoding="utf-8-sig"))
    assets = _ci_get(feed_data, "Assets") if isinstance(feed_data, dict) else None
    current_feed_files: set[str] = set()
    if isinstance(assets, list):
        for item in assets:
            if not isinstance(item, dict):
                continue
            item_ver = str(_ci_get(item, "Version") or "").strip()
            item_name = str(_ci_get(item, "FileName") or "").strip()
            if item_ver == version and item_name:
                current_feed_files.add(item_name.lower())

    selected: list[Path] = []

    for entry in all_files:
        name = entry.name
        lower = name.lower()
        if lower.endswith(".sha256") or lower.startswith("assets.") or lower.endswith(".pdb"):
            continue

        is_feed = lower == f"releases.{channel.lower()}.json" or name == "RELEASES"
        is_current_nupkg = (
            lower in current_feed_files
            or (lower.endswith(".nupkg") and f"-{version.lower()}-" in lower)
        )
        is_primary_installer = is_primary_installer_name(name, channel=channel)

        if is_feed or is_current_nupkg or is_primary_installer:
            selected.append(entry)

    if not any(p.name.lower().endswith(".nupkg") for p in selected):
        raise RuntimeError(f"在 {dist_dir} 中未找到版本 {version} 对应的 .nupkg 包")

    manifest_out.parent.mkdir(parents=True, exist_ok=True)
    manifest_out.write_text(
        "\n".join(str(path) for path in selected) + "\n",
        encoding="utf-8",
    )
    print(f"已筛选 {len(selected)} 个待上传资产写入 {manifest_out}：", flush=True)
    for path in selected:
        print(f"  - {path.name}", flush=True)


def cmd_write_checksums(args: argparse.Namespace) -> None:
    """对目录中的全部主安装包计算 SHA-256 并汇总写入单一 SHA256SUMS.txt。"""
    target_dir = Path(args.dir).resolve()
    if not target_dir.is_dir():
        raise RuntimeError(f"找不到资产目录：{target_dir}")

    out_path = Path(args.out).resolve()
    targets = sorted(
        (p for p in target_dir.iterdir() if p.is_file() and is_primary_installer_name(p.name)),
        key=lambda p: p.name,
    )
    if not targets:
        raise RuntimeError(f"在 {target_dir} 中未找到任何主安装包")

    lines: list[str] = []
    for artifact in targets:
        digest = hashlib.sha256()
        with artifact.open("rb") as fh:
            for chunk in iter(lambda: fh.read(1024 * 1024), b""):
                digest.update(chunk)
        lines.append(f"{digest.hexdigest()}  {artifact.name}")

    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"已写入 {len(lines)} 条主安装包校验和到 {out_path}：", flush=True)
    for line in lines:
        print(f"  {line}", flush=True)


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Komo 桌面端打包工具（Velopack / macOS / Windows / Linux）"
    )
    sub = parser.add_subparsers(dest="command", required=True)

    stage_mac = sub.add_parser("stage-macos", help="组装 Komo.app 供 Velopack `vpk pack` 使用")
    stage_mac.add_argument("--binary", required=True)
    stage_mac.add_argument("--output-dir", required=True)
    stage_mac.add_argument("--version")

    vpk_dmg = sub.add_parser(
        "macos-dmg-from-velopack",
        help="将 Velopack 产出的 macOS *Portable.zip 封装为拖拽安装 .dmg",
    )
    vpk_dmg.add_argument("--portable-zip", help="显式指定 Portable.zip 路径")
    vpk_dmg.add_argument("--dist-dir", help="或指定 Velopack 输出目录自动查找 *Portable.zip")
    vpk_dmg.add_argument("--output-dir", required=True)
    vpk_dmg.add_argument("--version")
    vpk_dmg.add_argument("--sign-identity")
    vpk_dmg.add_argument("--notarize", action="store_true")
    vpk_dmg.add_argument("--notary-profile")

    mac = sub.add_parser("macos", help="本地直出 macOS .dmg 测试包（不经 vpk）")
    mac.add_argument("--binary", required=True)
    mac.add_argument("--output-dir", required=True)
    mac.add_argument("--version")
    mac.add_argument("--sign-identity")
    mac.add_argument("--notarize", action="store_true")
    mac.add_argument("--notary-profile")
    mac.add_argument("--keep-app", action="store_true")

    stage_win = sub.add_parser("stage-windows", help="组装 Windows 目录供 Velopack `vpk pack` 使用")
    stage_win.add_argument("--binary", required=True)
    stage_win.add_argument("--output-dir", required=True)

    win = sub.add_parser("windows", help="本地直出 Windows 便携 .zip 测试包（不经 vpk）")
    win.add_argument("--binary", required=True)
    win.add_argument("--output-dir", required=True)
    win.add_argument("--version")

    stage_linux = sub.add_parser("stage-linux", help="组装 Linux 目录供 Velopack `vpk pack` 使用")
    stage_linux.add_argument("--binary", required=True)
    stage_linux.add_argument("--output-dir", required=True)

    linux = sub.add_parser("linux", help="本地直出 Linux 便携 .tar.gz 测试包（不经 vpk）")
    linux.add_argument("--binary", required=True)
    linux.add_argument("--output-dir", required=True)
    linux.add_argument("--version")

    collect = sub.add_parser(
        "collect-velopack",
        help="筛选本次发版的 Velopack 产物（不含散装 .sha256 与 macOS 中间便携包）",
    )
    collect.add_argument("--dist-dir", required=True)
    collect.add_argument("--channel", required=True)
    collect.add_argument("--version")
    collect.add_argument("--manifest-out", required=True)

    checksums = sub.add_parser(
        "write-checksums",
        help="汇总目录中全部主安装包的 SHA-256 到单一 SHA256SUMS.txt",
    )
    checksums.add_argument("--dir", required=True)
    checksums.add_argument("--out", required=True)

    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    dispatch = {
        "stage-macos": cmd_stage_macos,
        "macos-dmg-from-velopack": cmd_macos_dmg_from_velopack,
        "macos": cmd_macos_direct,
        "stage-windows": cmd_stage_windows,
        "windows": cmd_windows_direct,
        "stage-linux": cmd_stage_linux,
        "linux": cmd_linux_direct,
        "collect-velopack": cmd_collect_velopack,
        "write-checksums": cmd_write_checksums,
    }
    dispatch[args.command](args)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except Exception as exc:
        print(f"打包失败：{exc}", file=sys.stderr)
        raise SystemExit(1)
