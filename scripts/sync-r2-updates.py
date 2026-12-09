#!/usr/bin/env python3
"""将 Spektrum 桌面端 Release 资产同步到 Cloudflare R2（仅使用 Python 3 标准库）。

特性：
- 使用标准 AWS Signature Version 4 对接 Cloudflare R2 S3 兼容接口（region=auto），零第三方依赖；
- 严格分两阶段上传：先传全部 `.nupkg` 与安装包，最后覆盖上传 `releases.*.json` / `RELEASES`，
  避免发版窗口期客户端读到新清单却 404 下载不到包；
- 按文件名区分缓存策略：带版本号的不可变资产设 1 年 `immutable` 强缓存，清单与固定名主包设 5 分钟短缓存；
- 若同时提供 `CF_ZONE_ID` 与 `CF_CACHE_PURGE_TOKEN`，上传完成后自动刷新可变文件在 Cloudflare 边缘的缓存。
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import hmac
import http.client
import json
import mimetypes
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

for _stream in (sys.stdout, sys.stderr):
    if hasattr(_stream, "reconfigure"):
        _stream.reconfigure(encoding="utf-8", errors="replace")

CHUNK_SIZE = 1024 * 1024  # 1 MiB 流式读写块
DEFAULT_PUBLIC_BASE_URL = "https://updates.spektrum.cam"

# 文件名中包含版本号（如 Spektrum-0.2.0-macos-arm64.dmg）的不可变资产模式。
VERSIONED_ASSET_RE = re.compile(r"-\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:[-.])")
MACOS_DMG_VERSIONED_RE = re.compile(
    r"^Spektrum-\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?-macos-arm64\.dmg$"
)


def stable_alias_for(name: str) -> str | None:
    """为带版本号的 macOS 安装包生成固定文件名别名，供官网直链永久指向最新版。"""
    if MACOS_DMG_VERSIONED_RE.match(name):
        return "Spektrum-macos-arm64.dmg"
    return None


def is_feed_file(name: str) -> bool:
    """判断是否为 Velopack 更新清单文件（必须最后上传）。"""
    lower = name.lower()
    return (lower.startswith("releases.") and lower.endswith(".json")) or name == "RELEASES"


def is_immutable_asset(name: str) -> bool:
    """判断资产内容是否不可变（文件名锁定版本号，适合长缓存）。"""
    lower = name.lower()
    if is_feed_file(name) or name == "SHA256SUMS.txt":
        return False
    if lower.endswith(".nupkg"):
        return True
    stem = name[:-7] if lower.endswith(".sha256") else name
    return bool(VERSIONED_ASSET_RE.search(stem))


def cache_control_for(name: str) -> str:
    if is_immutable_asset(name):
        return "public, max-age=31536000, immutable"
    return "public, max-age=300"


def content_type_for(name: str) -> str:
    lower = name.lower()
    if lower.endswith(".json"):
        return "application/json; charset=utf-8"
    if lower.endswith(".txt") or lower.endswith(".sha256") or name == "RELEASES":
        return "text/plain; charset=utf-8"
    if lower.endswith(".nupkg") or lower.endswith(".zip"):
        return "application/zip"
    if lower.endswith(".dmg"):
        return "application/x-apple-diskimage"
    if lower.endswith(".exe"):
        return "application/vnd.microsoft.portable-executable"
    if lower.endswith(".appimage"):
        return "application/octet-stream"
    guessed, _ = mimetypes.guess_type(name)
    return guessed or "application/octet-stream"


def order_upload_files(files: list[Path]) -> tuple[list[Path], list[Path]]:
    """拆分为（第一阶段普通资产，第二阶段更新清单），保证清单最后覆盖。"""
    assets: list[Path] = []
    feeds: list[Path] = []
    for path in sorted(files, key=lambda p: p.name.lower()):
        if not path.is_file():
            continue
        if is_feed_file(path.name):
            feeds.append(path)
        else:
            assets.append(path)
    return assets, feeds


def sha256_file(path: Path) -> tuple[str, int]:
    digest = hashlib.sha256()
    total = 0
    with path.open("rb") as fh:
        while True:
            chunk = fh.read(CHUNK_SIZE)
            if not chunk:
                break
            digest.update(chunk)
            total += len(chunk)
    return digest.hexdigest(), total


def _hmac_sha256(key: bytes, message: str) -> bytes:
    return hmac.new(key, message.encode("utf-8"), hashlib.sha256).digest()


def _sigv4_signing_key(secret_key: str, date_stamp: str, region: str, service: str) -> bytes:
    k_date = _hmac_sha256(("AWS4" + secret_key).encode("utf-8"), date_stamp)
    k_region = _hmac_sha256(k_date, region)
    k_service = _hmac_sha256(k_region, service)
    return _hmac_sha256(k_service, "aws4_request")


def build_sigv4_put_headers(
    *,
    host: str,
    canonical_uri: str,
    payload_sha256: str,
    content_length: int,
    content_type: str,
    cache_control: str,
    access_key: str,
    secret_key: str,
    region: str = "auto",
    service: str = "s3",
    now: datetime.datetime | None = None,
) -> dict[str, str]:
    """生成 S3 / Cloudflare R2 PUT Object 所需的 AWS SigV4 请求头。"""
    if now is None:
        now = datetime.datetime.now(datetime.timezone.utc)
    amz_date = now.strftime("%Y%m%dT%H%M%SZ")
    date_stamp = now.strftime("%Y%m%d")

    signed_map = {
        "cache-control": cache_control,
        "content-type": content_type,
        "host": host,
        "x-amz-content-sha256": payload_sha256,
        "x-amz-date": amz_date,
    }
    sorted_keys = sorted(signed_map.keys())
    canonical_headers = "".join(f"{k}:{signed_map[k]}\n" for k in sorted_keys)
    signed_headers = ";".join(sorted_keys)

    canonical_request = "\n".join(
        [
            "PUT",
            canonical_uri,
            "",
            canonical_headers,
            signed_headers,
            payload_sha256,
        ]
    )
    credential_scope = f"{date_stamp}/{region}/{service}/aws4_request"
    string_to_sign = "\n".join(
        [
            "AWS4-HMAC-SHA256",
            amz_date,
            credential_scope,
            hashlib.sha256(canonical_request.encode("utf-8")).hexdigest(),
        ]
    )
    signing_key = _sigv4_signing_key(secret_key, date_stamp, region, service)
    signature = hmac.new(
        signing_key, string_to_sign.encode("utf-8"), hashlib.sha256
    ).hexdigest()

    authorization = (
        f"AWS4-HMAC-SHA256 Credential={access_key}/{credential_scope}, "
        f"SignedHeaders={signed_headers}, Signature={signature}"
    )

    return {
        "Host": host,
        "Content-Length": str(content_length),
        "Content-Type": content_type,
        "Cache-Control": cache_control,
        "x-amz-content-sha256": payload_sha256,
        "x-amz-date": amz_date,
        "Authorization": authorization,
    }


def upload_file_to_r2(
    *,
    account_id: str,
    bucket: str,
    access_key: str,
    secret_key: str,
    object_key: str,
    file_path: Path,
    retries: int = 3,
) -> None:
    host = f"{account_id}.r2.cloudflarestorage.com"
    encoded_key = urllib.parse.quote(object_key.lstrip("/"), safe="/-_.~")
    encoded_bucket = urllib.parse.quote(bucket, safe="-_.~")
    canonical_uri = f"/{encoded_bucket}/{encoded_key}"

    payload_sha256, content_length = sha256_file(file_path)
    object_name = object_key.rsplit("/", 1)[-1]
    content_type = content_type_for(object_name)
    cache_control = cache_control_for(object_name)

    last_error: Exception | None = None
    for attempt in range(1, retries + 1):
        headers = build_sigv4_put_headers(
            host=host,
            canonical_uri=canonical_uri,
            payload_sha256=payload_sha256,
            content_length=content_length,
            content_type=content_type,
            cache_control=cache_control,
            access_key=access_key,
            secret_key=secret_key,
        )
        conn = http.client.HTTPSConnection(host, timeout=120)
        try:
            conn.putrequest("PUT", canonical_uri, skip_host=True, skip_accept_encoding=True)
            for k, v in headers.items():
                conn.putheader(k, v)
            conn.endheaders()

            with file_path.open("rb") as fh:
                while True:
                    chunk = fh.read(CHUNK_SIZE)
                    if not chunk:
                        break
                    conn.send(chunk)

            resp = conn.getresponse()
            body = resp.read().decode("utf-8", errors="replace")
            if 200 <= resp.status < 300:
                size_mb = content_length / (1024 * 1024)
                print(
                    f"  [OK] {object_key} ({size_mb:.2f} MiB, {cache_control})",
                    flush=True,
                )
                return
            raise RuntimeError(f"R2 PUT {object_key} 返回 HTTP {resp.status}：{body[:300]}")
        except Exception as exc:
            last_error = exc
            if attempt < retries:
                wait_s = 2 ** (attempt - 1)
                print(
                    f"  [RETRY {attempt}/{retries}] {object_key} 失败：{exc}，{wait_s}s 后重试",
                    file=sys.stderr,
                    flush=True,
                )
                time.sleep(wait_s)
        finally:
            conn.close()

    raise RuntimeError(f"上传 {object_key} 连续 {retries} 次失败：{last_error}")


def purge_cloudflare_cache(
    *,
    zone_id: str,
    urls: list[str],
    api_token: str | None = None,
    auth_email: str | None = None,
    auth_key: str | None = None,
) -> None:
    if not urls:
        return
    headers = {"Content-Type": "application/json"}
    if api_token:
        headers["Authorization"] = f"Bearer {api_token}"
    elif auth_email and auth_key:
        headers["X-Auth-Email"] = auth_email
        headers["X-Auth-Key"] = auth_key
    else:
        return

    # Cloudflare purge_cache 单次上限 30 个 URL，分批提交。
    endpoint = f"https://api.cloudflare.com/client/v4/zones/{zone_id}/purge_cache"
    for offset in range(0, len(urls), 30):
        batch = urls[offset : offset + 30]
        payload = json.dumps({"files": batch}).encode("utf-8")
        req = urllib.request.Request(endpoint, data=payload, headers=headers, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                data = json.loads(resp.read().decode("utf-8"))
                if not data.get("success"):
                    raise RuntimeError(f"Cloudflare 缓存刷新失败：{data}")
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"Cloudflare 缓存刷新返回 HTTP {exc.code}：{detail[:300]}") from exc
    print(f"已刷新 Cloudflare 边缘缓存（共 {len(urls)} 个可变 URL）。", flush=True)


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="将桌面端 Release 产物按两阶段安全顺序同步到 Cloudflare R2"
    )
    parser.add_argument(
        "--dir",
        required=True,
        help="包含本次 Release 全部产物与 releases.*.json 的目录",
    )
    parser.add_argument(
        "--tracks",
        nargs="+",
        required=True,
        help="要同步的目标轨道前缀列表（如 `stable beta` 或 `beta`）",
    )
    parser.add_argument(
        "--bucket",
        default=os.environ.get("R2_BUCKET", ""),
        help="R2 存储桶名称（默认读取环境变量 R2_BUCKET）",
    )
    parser.add_argument(
        "--account-id",
        default=os.environ.get("R2_ACCOUNT_ID", ""),
        help="Cloudflare Account ID（默认读取环境变量 R2_ACCOUNT_ID）",
    )
    parser.add_argument(
        "--purge-base-url",
        default=os.environ.get("R2_PUBLIC_BASE_URL", DEFAULT_PUBLIC_BASE_URL),
        help="用于缓存刷新的公开域名基地址（默认 https://updates.spektrum.cam）",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="仅打印上传顺序与缓存头，不执行网络请求",
    )
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    source_dir = Path(args.dir).resolve()
    if not source_dir.is_dir():
        raise RuntimeError(f"找不到待同步目录：{source_dir}")

    all_files = [p for p in source_dir.iterdir() if p.is_file()]
    assets, feeds = order_upload_files(all_files)
    if not assets and not feeds:
        raise RuntimeError(f"目录 {source_dir} 中没有任何可上传文件")

    tracks = [t.strip().strip("/") for t in args.tracks if t.strip().strip("/")]
    if not tracks:
        raise RuntimeError("至少需要指定一个有效轨道（如 stable 或 beta）")

    if args.dry_run:
        print(f"[DRY-RUN] 轨道：{', '.join(tracks)}")
        for track in tracks:
            print(f"轨道 {track}/（第一阶段：资产 {len(assets)} 个；第二阶段：清单 {len(feeds)} 个）")
            for path in assets:
                print(
                    f"  -> {track}/{path.name} | {content_type_for(path.name)} | {cache_control_for(path.name)}"
                )
                alias = stable_alias_for(path.name)
                if alias:
                    print(
                        f"  -> {track}/{alias} | {content_type_for(alias)} | {cache_control_for(alias)} (固定别名)"
                    )
            for path in feeds:
                print(
                    f"  -> {track}/{path.name} | {content_type_for(path.name)} | {cache_control_for(path.name)}"
                )
        return 0

    account_id = args.account_id.strip()
    bucket = args.bucket.strip()
    access_key = os.environ.get("R2_ACCESS_KEY_ID", "").strip()
    secret_key = os.environ.get("R2_SECRET_ACCESS_KEY", "").strip()
    if not (account_id and bucket and access_key and secret_key):
        raise RuntimeError(
            "缺少 R2 凭据：请配置 R2_ACCOUNT_ID、R2_BUCKET、R2_ACCESS_KEY_ID、R2_SECRET_ACCESS_KEY"
        )

    purge_urls: list[str] = []
    public_base = args.purge_base_url.rstrip("/")

    for track in tracks:
        print(
            f"开始同步轨道 {track}/ 到 R2 桶 {bucket}（资产 {len(assets)} 个，清单 {len(feeds)} 个）...",
            flush=True,
        )
        # 第一阶段：先上传所有数据包与主安装包，确保清单切换时目标文件已全部就绪。
        for path in assets:
            key = f"{track}/{path.name}"
            upload_file_to_r2(
                account_id=account_id,
                bucket=bucket,
                access_key=access_key,
                secret_key=secret_key,
                object_key=key,
                file_path=path,
            )
            if not is_immutable_asset(path.name):
                purge_urls.append(f"{public_base}/{key}")

            alias = stable_alias_for(path.name)
            if alias:
                alias_key = f"{track}/{alias}"
                upload_file_to_r2(
                    account_id=account_id,
                    bucket=bucket,
                    access_key=access_key,
                    secret_key=secret_key,
                    object_key=alias_key,
                    file_path=path,
                )
                purge_urls.append(f"{public_base}/{alias_key}")

        # 第二阶段：最后覆盖上传 releases.*.json 与 RELEASES。
        for path in feeds:
            key = f"{track}/{path.name}"
            upload_file_to_r2(
                account_id=account_id,
                bucket=bucket,
                access_key=access_key,
                secret_key=secret_key,
                object_key=key,
                file_path=path,
            )
            purge_urls.append(f"{public_base}/{key}")

    zone_id = os.environ.get("CF_ZONE_ID", "").strip()
    purge_token = os.environ.get("CF_CACHE_PURGE_TOKEN", "").strip()
    if zone_id and purge_token:
        purge_cloudflare_cache(zone_id=zone_id, urls=purge_urls, api_token=purge_token)
    else:
        print(
            "未配置 CF_ZONE_ID / CF_CACHE_PURGE_TOKEN，跳过主动缓存刷新（可变文件将在 5 分钟内自然过期）。",
            flush=True,
        )

    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except Exception as exc:
        print(f"R2 同步失败：{exc}", file=sys.stderr)
        raise SystemExit(1)
