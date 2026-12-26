import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { defineConfig } from 'vite';
import type { Plugin } from 'vite';
import { wasmVersion } from './scripts/wasm-version.mjs';

/** 两个 WASM 的内容版本号：加载地址和预缓存清单都带 `?v=`（见 scripts/wasm-version.mjs）。 */
const WASM_VERSION = wasmVersion(resolve(__dirname, 'public', 'wasm'));

/**
 * 与 Cloudflare Pages (`web/public/_headers`) 及 Vercel (`web/vercel.json`) 完全对齐的严格自托管 CSP（PRV-01 / WEB-06）：
 * - 零第三方 CDN，禁止外部脚本/样式/字体/图片/连接；
 * - 允许 WebAssembly 编译 (`'wasm-unsafe-eval'`) 与 Worker / Blob 图片导出。
 */
const STRICT_PREVIEW_CSP =
  "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; font-src 'self'; worker-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none';";

/**
 * 构建期原生 Service Worker 清单与版本哈希注入插件（零外部 Workbox 依赖，WEB-06）：
 * - 全量采用根绝对路径（`/`、`/assets/...`、`/wasm/...`、`/films/...`），确保 `/zh/` 等多级路径绝不 404；
 * - 严禁预缓存 `komo-web-raw` 或全部 76 个 HTML（遵守 D-42 按需懒加载原则）；
 * - 若随后运行 `scripts/prerender.mjs`，预渲染脚本会在最终 `dist/index.html` 落盘后再同步刷新一次哈希。
 */
function komoServiceWorkerPlugin(): Plugin {
  let outDir = resolve(__dirname, 'dist');
  return {
    name: 'komo-sw-manifest',
    apply: 'build',
    configResolved(cfg) {
      outDir = resolve(cfg.root, cfg.build.outDir);
    },
    closeBundle() {
      const swPath = join(outDir, 'sw.js');
      let source: string;
      try {
        source = readFileSync(swPath, 'utf8');
      } catch {
        return;
      }

      const precache: string[] = [
        '/',
        '/index.html',
        '/favicon.svg',
        '/lockup-light.svg',
        '/lockup-dark.svg',
        `/wasm/render/komo_web_render.js?v=${WASM_VERSION}`,
        `/wasm/render/komo_web_render_bg.wasm?v=${WASM_VERSION}`,
        '/films/manifest.json',
        '/films/kodak-portra-400.toml',
        '/films/kodak-portra-endura.toml',
      ];

      const assetsDir = join(outDir, 'assets');
      try {
        for (const name of readdirSync(assetsDir).sort()) {
          precache.push(`/assets/${name}`);
        }
      } catch {
        // ignore missing assets dir
      }

      const hash = createHash('sha256');
      for (const url of precache) {
        const rel = url === '/' ? 'index.html' : url.replace(/^\/+/, '').replace(/\?.*$/, '');
        const full = join(outDir, rel);
        try {
          hash.update(url);
          hash.update(readFileSync(full));
        } catch {
          hash.update(url);
        }
      }
      const version = hash.digest('hex').slice(0, 12);

      const injected = source
        .replace('__KOMO_SW_VERSION__', version)
        .replace('__KOMO_PRECACHE_URLS__', JSON.stringify(precache));
      writeFileSync(swPath, injected, 'utf8');
    },
  };
}

export default defineConfig({
  base: '/',
  plugins: [komoServiceWorkerPlugin()],
  define: {
    __KOMO_WASM_VERSION__: JSON.stringify(WASM_VERSION),
  },
  esbuild: {
    jsx: 'automatic',
  },
  resolve: {
    alias: {
      '@repo-assets': resolve(__dirname, '..', 'assets'),
    },
  },
  worker: {
    format: 'es',
  },
  server: {
    host: '127.0.0.1',
    port: 5173,
    fs: {
      allow: [resolve(__dirname, '..')],
    },
    headers: {
      // PRV-01 严格本地自托管 CSP（dev 模式额外允许 Vite HMR inline script）
      'Content-Security-Policy':
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; font-src 'self'; worker-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none';",
    },
  },
  preview: {
    host: '127.0.0.1',
    port: 4173,
    headers: {
      'Content-Security-Policy': STRICT_PREVIEW_CSP,
      'X-Content-Type-Options': 'nosniff',
      'Referrer-Policy': 'no-referrer',
      'Permissions-Policy': 'camera=(), microphone=(), geolocation=(), payment=(), usb=()',
      'X-Frame-Options': 'DENY',
    },
  },
  build: {
    target: 'es2022',
    sourcemap: false,
  },
});
