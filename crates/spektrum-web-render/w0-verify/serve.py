#!/usr/bin/env python3
"""Spektrum W0 零外链本地静态验证服务器（仅监听 127.0.0.1）。

路由：
- `/` 及静态文件 -> `crates/spektrum-web-render/w0-verify/`
- `/data/films/<file>` -> `data/films/<file>`
- `/testdata/golden/<file>` -> `crates/spektrum-core/testdata/golden/<file>`
- `POST /api/report` -> 将浏览器 JSON 报告落盘到 `bench-out/w0-reports/` 便于汇总记录
"""

import http.server
import json
import os
import pathlib
import re
import sys
import time
from urllib.parse import unquote

ROOT = pathlib.Path(__file__).resolve().parents[3]
VERIFY_DIR = ROOT / "crates" / "spektrum-web-render" / "w0-verify"
FILMS_DIR = ROOT / "data" / "films"
GOLDEN_DIR = ROOT / "crates" / "spektrum-core" / "testdata" / "golden"
REPORT_DIR = ROOT / "bench-out" / "w0-reports"


class W0Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {
        **http.server.SimpleHTTPRequestHandler.extensions_map,
        ".wasm": "application/wasm",
        ".js": "application/javascript; charset=utf-8",
        ".mjs": "application/javascript; charset=utf-8",
        ".toml": "text/plain; charset=utf-8",
        ".png": "image/png",
        ".html": "text/html; charset=utf-8",
        ".css": "text/css; charset=utf-8",
    }

    def end_headers(self):
        # 严格同源 CSP，零第三方 CDN（PRV-01）
        self.send_header(
            "Content-Security-Policy",
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; connect-src 'self'",
        )
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def translate_path(self, path):
        clean = unquote(path.split("?", 1)[0].split("#", 1)[0])
        if clean == "/":
            return str(VERIFY_DIR / "index.html")
        if clean.startswith("/data/films/"):
            rel = clean[len("/data/films/") :]
            target = (FILMS_DIR / rel).resolve()
            if target.is_relative_to(FILMS_DIR):
                return str(target)
            return str(VERIFY_DIR / "__forbidden__")
        if clean.startswith("/testdata/golden/"):
            rel = clean[len("/testdata/golden/") :]
            target = (GOLDEN_DIR / rel).resolve()
            if target.is_relative_to(GOLDEN_DIR):
                return str(target)
            return str(VERIFY_DIR / "__forbidden__")
        rel = clean.lstrip("/")
        target = (VERIFY_DIR / rel).resolve()
        if target.is_relative_to(VERIFY_DIR):
            return str(target)
        return str(VERIFY_DIR / "__forbidden__")

    def do_POST(self):
        if self.path != "/api/report":
            self.send_error(404)
            return
        length = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(length)
        try:
            payload = json.loads(body.decode("utf-8"))
        except Exception as exc:
            self.send_error(400, f"Invalid JSON: {exc}")
            return
        REPORT_DIR.mkdir(parents=True, exist_ok=True)
        browser = re.sub(r"[^a-zA-Z0-9._-]+", "_", str(payload.get("browserTag", "browser")))
        ts = time.strftime("%Y%m%d-%H%M%S")
        out_path = REPORT_DIR / f"w0-{browser}-{ts}.json"
        out_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")
        print(f"[W0 REPORT SAVED] {out_path}", flush=True)
        resp = json.dumps({"saved": str(out_path)}).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(resp)))
        self.end_headers()
        self.wfile.write(resp)


def main():
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8765
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), W0Handler)
    print(f"Spektrum W0 verify server listening on http://127.0.0.1:{port}/", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
