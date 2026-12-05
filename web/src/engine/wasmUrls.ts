/**
 * 两个 WASM 的加载地址（WEB-06、D-42）：都带内容版本号 `?v=`，部署后 HTTP 缓存和 Service Worker
 * 都不会再给旧胶水或旧 wasm（版本号怎么算见 scripts/wasm-version.mjs）。
 */

export interface WasmUrls {
  js: string;
  wasm: string;
}

function urls(wasmBaseUrl: string, crateDir: string, crateName: string): WasmUrls {
  const base = wasmBaseUrl.replace(/\/?$/, '/');
  const v = `?v=${__SPEKTRUM_WASM_VERSION__}`;
  return {
    js: `${base}wasm/${crateDir}/${crateName}.js${v}`,
    wasm: `${base}wasm/${crateDir}/${crateName}_bg.wasm${v}`,
  };
}

export const renderWasmUrls = (wasmBaseUrl: string) =>
  urls(wasmBaseUrl, 'render', 'spektrum_web_render');

export const rawWasmUrls = (wasmBaseUrl: string) => urls(wasmBaseUrl, 'raw', 'spektrum_web_raw');
