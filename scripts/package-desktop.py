#!/usr/bin/env python3
"""Spektrum 桌面端打包脚本（macOS Apple Silicon .dmg / Windows x64 便携 .zip）。

仅使用 Python 3 标准库，供本地构建与 `.github/workflows/release.yml` 共用：
- 自动打包 `data/films/` 下全部生成的胶片包（严格排除 `stocks.toml`）；
- 自动随包附带项目 GPL-3.0 许可证与 `rawler` 的 LGPL-2.1 许可证（D-20）；
- macOS 支持可选的 Developer ID 签名与 Apple 公证（notarytool + stapler）；
- 生成各产物的 `.sha256` 校验文件。

用法示例：
  python3 scripts/package-desktop.py macos \
      --binary target/release/Spektrum \
      --output-dir dist/

  python3 scripts/package-desktop.py windows \
      --binary target/release/Spektrum.exe \
      --output-dir dist/
"""

from __future__ import annotations

import argparse
import hashlib
import os
import plistlib
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
FILMS_DIR = REPO_ROOT / "data" / "films"
LOGO_DIR = REPO_ROOT / "assets" / "logo"
ROOT_LICENSE = REPO_ROOT / "LICENSE"
RAWLER_LICENSE = REPO_ROOT / "vendor" / "rawler-0.8.0" / "LICENSE"

BUNDLE_ID = "cam.spektrum.desktop"
APP_NAME = "Spektrum"
MIN_MACOS_VERSION = "14.0"

WINDOWS_README = """Spektrum — Spectral Film Simulation Darkroom
=============================================

[中文]
1. 请先将本压缩包完整解压到任意目录，再双击运行 Spektrum.exe。
   （请保留同级目录中的 films 文件夹，程序启动时需要读取其中的胶片数据。）
2. 当前版本尚未进行 Windows 代码签名。首次运行时如果弹出 Windows Defender
   SmartScreen 提示“Windows 已保护你的电脑”，请点击“更多信息” -> “仍要运行”。
3. 您的设置、预设、日志与附属文件保存在 %LocalAppData%\\Spektrum，不会写入程序目录。
4. 系统要求：Windows 10 22H2 / Windows 11（x64），支持 DirectX 12 或 Vulkan 的显卡。

[English]
1. Extract the entire archive first, then double-click Spektrum.exe.
   (Keep the adjacent `films` folder intact; Spektrum loads film packs from it on startup.)
2. This build is not yet Windows code-signed. If Windows Defender SmartScreen displays
   "Windows protected your PC", click "More info" -> "Run anyway".
3. Settings, presets, logs, and fallback sidecars are stored in %LocalAppData%\\Spektrum.
4. Requirements: Windows 10 22H2 / Windows 11 (x64) with a DirectX 12 or Vulkan GPU.

Website: https://spektrum.cam
Source:  https://github.com/xdbytes/spektrum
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


def package_macos(args: argparse.Namespace) -> None:
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"找不到 macOS 可执行文件：{binary}")

    icns_src = LOGO_DIR / f"{APP_NAME}.icns"
    if not icns_src.is_file():
        raise RuntimeError(f"找不到 macOS 图标：{icns_src}")

    version = normalize_version(args.version)
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    sign_identity = (args.sign_identity or os.environ.get("APPLE_SIGNING_IDENTITY", "")).strip()
    notarize = bool(args.notarize)
    if notarize and not sign_identity:
        raise RuntimeError("启用 Apple 公证（--notarize）前必须先提供签名身份（--sign-identity）")

    dmg_path = output_dir / f"{APP_NAME}-{version}-macos-arm64.dmg"

    with tempfile.TemporaryDirectory(prefix="spektrum-macos-") as tmp:
        tmp_dir = Path(tmp)
        app_dir = tmp_dir / f"{APP_NAME}.app"
        contents_dir = app_dir / "Contents"
        macos_dir = contents_dir / "MacOS"
        resources_dir = contents_dir / "Resources"
        macos_dir.mkdir(parents=True, exist_ok=True)
        resources_dir.mkdir(parents=True, exist_ok=True)

        # 1. Info.plist、二进制、图标、胶片包与许可证
        (contents_dir / "Info.plist").write_bytes(build_macos_plist(version))
        exe_dst = macos_dir / APP_NAME
        shutil.copy2(binary, exe_dst)
        exe_dst.chmod(exe_dst.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        shutil.copy2(icns_src, resources_dir / f"{APP_NAME}.icns")

        pack_count = copy_films_and_licenses(
            resources_dir / "films",
            resources_dir / "licenses",
        )
        print(f"已装入 {pack_count} 份胶片包与 2 份许可证到 {app_dir.name}", flush=True)

        # 清除可能带入的扩展属性，防止 codesign 报 detritus 错误。
        run_cmd(["xattr", "-cr", str(app_dir)])

        # 2. 可选 Developer ID 代码签名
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

        # 若需要同时保留 .app 供本地调试，可传 --keep-app。
        if args.keep_app:
            kept_app = output_dir / f"{APP_NAME}.app"
            if kept_app.exists():
                shutil.rmtree(kept_app)
            run_cmd(["ditto", str(app_dir), str(kept_app)])

        # 3. 打包标准拖拽安装 .dmg（含 /Applications 符号链接）
        stage_dir = tmp_dir / "dmg-stage"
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

    # 4. 可选对 .dmg 签名与 Apple 公证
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
        notarize_macos_dmg(dmg_path, args)

    checksum_path = write_sha256(dmg_path)
    print(f"macOS 打包完成：{dmg_path}", flush=True)
    print(f"SHA-256 校验：{checksum_path}", flush=True)


def notarize_macos_dmg(dmg_path: Path, args: argparse.Namespace) -> None:
    profile = (args.notary_profile or os.environ.get("APPLE_NOTARY_PROFILE", "")).strip()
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


def package_windows(args: argparse.Namespace) -> None:
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"找不到 Windows 可执行文件：{binary}")

    version = normalize_version(args.version)
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    zip_path = output_dir / f"{APP_NAME}-{version}-windows-x64.zip"

    with tempfile.TemporaryDirectory(prefix="spektrum-windows-") as tmp:
        root_dir = Path(tmp) / APP_NAME
        root_dir.mkdir(parents=True, exist_ok=True)

        shutil.copy2(binary, root_dir / f"{APP_NAME}.exe")
        pack_count = copy_films_and_licenses(
            root_dir / "films",
            root_dir / "licenses",
        )
        # Windows 记事本友好：使用 CRLF 换行。
        (root_dir / "README.txt").write_bytes(
            WINDOWS_README.replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-8")
        )
        print(f"已装入 {pack_count} 份胶片包与 2 份许可证到 {APP_NAME}/", flush=True)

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

    checksum_path = write_sha256(zip_path)
    print(f"Windows 打包完成：{zip_path}", flush=True)
    print(f"SHA-256 校验：{checksum_path}", flush=True)


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Spektrum 桌面端打包工具（macOS / Windows）")
    sub = parser.add_subparsers(dest="platform", required=True)

    mac = sub.add_parser("macos", help="组装 Spektrum.app 并打包 macOS Apple Silicon .dmg")
    mac.add_argument("--binary", required=True, help="编译好的 Spektrum 可执行文件路径")
    mac.add_argument("--output-dir", required=True, help="输出目录")
    mac.add_argument("--version", help="覆盖版本号（默认从 Cargo.toml 读取）")
    mac.add_argument("--sign-identity", help="Developer ID Application 签名身份（也可由环境变量提供）")
    mac.add_argument("--notarize", action="store_true", help="对 .dmg 执行 Apple 公证并钉入票据")
    mac.add_argument("--notary-profile", help="xcrun notarytool 的钥匙串配置名")
    mac.add_argument("--keep-app", action="store_true", help="在输出目录保留一份 Spektrum.app 便于本地测试")

    win = sub.add_parser("windows", help="组装并打包 Windows x64 便携 .zip")
    win.add_argument("--binary", required=True, help="编译好的 Spektrum.exe 路径")
    win.add_argument("--output-dir", required=True, help="输出目录")
    win.add_argument("--version", help="覆盖版本号（默认从 Cargo.toml 读取）")

    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    if args.platform == "macos":
        package_macos(args)
    elif args.platform == "windows":
        package_windows(args)
    else:
        raise RuntimeError(f"不支持的平台：{args.platform}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except Exception as exc:
        print(f"打包失败：{exc}", file=sys.stderr)
        raise SystemExit(1)
