/**
 * 两个 WASM（渲染、RAW）及其 wasm-bindgen 胶水的内容版本号（WEB-06、D-42）。
 *
 * `public/wasm/` 下的文件名是固定的，又按 `_headers` 缓存 7 天、被 Service Worker 缓存优先：
 * 部署后浏览器可能拿旧胶水配新的 `/assets/*.js`（例如旧胶水里没有 `filmstrip_thumbnail`，照片条全退回图标）。
 * 加载时在地址后带 `?v=<版本号>`，内容一变地址就变，两层缓存都不会再给旧文件。
 * vite.config.ts（注入 `__SPEKTRUM_WASM_VERSION__`、预缓存清单）和 prerender.mjs 共用这一份。
 */

import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const WASM_FILES = [
  'render/spektrum_web_render.js',
  'render/spektrum_web_render_bg.wasm',
  'raw/spektrum_web_raw.js',
  'raw/spektrum_web_raw_bg.wasm',
];

/** `wasmDir` 是 `public/wasm` 或 `dist/wasm`；还没跑过 build:wasm 时返回 `'missing'`。 */
export function wasmVersion(wasmDir) {
  const hash = createHash('sha256');
  try {
    for (const rel of WASM_FILES) {
      hash.update(rel);
      hash.update(readFileSync(join(wasmDir, rel)));
    }
  } catch {
    return 'missing';
  }
  return hash.digest('hex').slice(0, 12);
}
