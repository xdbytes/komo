import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { defineConfig } from 'vite';
import type { Plugin } from 'vite';

/**
 * 构建期原生 Service Worker 清单与版本哈希注入插件（零外部 Workbox 依赖，WEB-06）：
 * - 仅在生产构建（closeBundle）重写 dist/sw.js 中的构建哈希与外壳/常驻 WASM 预缓存清单；
 * - 严禁预缓存 spektrum-web-raw（遵守 D-42 按需懒加载原则，待首次打开 RAW 时由 SW 动态缓存）。
 */
function spektrumServiceWorkerPlugin(): Plugin {
  let outDir = resolve(__dirname, 'dist');
  return {
    name: 'spektrum-sw-manifest',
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
        './',
        './index.html',
        './wasm/render/spektrum_web_render.js',
        './wasm/render/spektrum_web_render_bg.wasm',
        './films/manifest.json',
        './films/kodak-portra-400.toml',
        './films/kodak-supra-endura.toml',
      ];

      const assetsDir = join(outDir, 'assets');
      try {
        for (const name of readdirSync(assetsDir).sort()) {
          precache.push(`./assets/${name}`);
        }
      } catch {
        // ignore missing assets dir
      }

      const hash = createHash('sha256');
      for (const rel of precache) {
        const full = join(outDir, rel.replace(/^\.\//, ''));
        try {
          hash.update(rel);
          hash.update(readFileSync(full));
        } catch {
          hash.update(rel);
        }
      }
      const version = hash.digest('hex').slice(0, 12);

      const injected = source
        .replace('__SPEKTRUM_SW_VERSION__', version)
        .replace('__SPEKTRUM_PRECACHE_URLS__', JSON.stringify(precache));
      writeFileSync(swPath, injected, 'utf8');
    },
  };
}

export default defineConfig({
  plugins: [spektrumServiceWorkerPlugin()],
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
      // PRV-01 严格本地自托管 CSP（零第三方 CDN 外链）
      'Content-Security-Policy':
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; worker-src 'self' blob:; connect-src 'self';",
    },
  },
  preview: {
    host: '127.0.0.1',
    port: 4173,
    headers: {
      'Content-Security-Policy':
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; worker-src 'self' blob:; connect-src 'self';",
    },
  },
  build: {
    target: 'es2022',
    sourcemap: false,
  },
});
