/**
 * 独立按需懒加载 RAW Worker（spektrum-web-raw.wasm ONLY，D-20 / D-42）：
 * - 仅在首次打开 DNG / 6 品牌 RAW 时由 RawWorkerManager 创建并拉取 spektrum-web-raw.wasm；
 * - 解码 + recover_highlights 完成后，以 Transferable ArrayBuffer 零拷贝交出 RGBA16 像素；
 * - 主线程可在 15 s 空闲超时或切新图时直接 terminate() 本 Worker，将 1.2 GB 线性内存 100% 归还 OS；
 * - 若畸形 RAW 触发 panic = "abort"，故障完全隔离在本 Worker 内，主渲染器 WebGPU 毫发无伤。
 */

interface RawWasmResult {
  readonly width: number;
  readonly height: number;
  readonly meta_json: string;
  take_pixels: () => Uint8Array;
  free: () => void;
}

interface RawWasmModule {
  default: (moduleOrPath?: string | URL) => Promise<unknown>;
  decode_raw: (bytes: Uint8Array, fileName: string, maxDimension: number) => RawWasmResult;
}

const ctx = self as unknown as DedicatedWorkerGlobalScope;

let rawModPromise: Promise<RawWasmModule> | null = null;

async function ensureRawWasm(wasmBaseUrl: string): Promise<RawWasmModule> {
  if (!rawModPromise) {
    const base = wasmBaseUrl.replace(/\/?$/, '/');
    const jsUrl = `${base}wasm/raw/spektrum_web_raw.js`;
    const wasmUrl = `${base}wasm/raw/spektrum_web_raw_bg.wasm`;
    rawModPromise = (async () => {
      const mod = (await import(/* @vite-ignore */ jsUrl)) as RawWasmModule;
      await mod.default(wasmUrl);
      return mod;
    })();
  }
  return rawModPromise;
}

ctx.onmessage = async (ev: MessageEvent) => {
  const { id, wasmBaseUrl, fileName, maxDimension, buffer } = ev.data as {
    id: number;
    wasmBaseUrl: string;
    fileName: string;
    maxDimension: number;
    buffer: ArrayBuffer;
  };
  try {
    const t0 = performance.now();
    const mod = await ensureRawWasm(wasmBaseUrl);
    const tLoad = performance.now();
    const result = mod.decode_raw(new Uint8Array(buffer), fileName, maxDimension);
    const width = result.width;
    const height = result.height;
    const metaJson = result.meta_json;
    const pixels = result.take_pixels();
    result.free();
    const tDone = performance.now();

    ctx.postMessage(
      {
        id,
        ok: true,
        width,
        height,
        metaJson,
        wasmLoadMs: tLoad - t0,
        decodeMs: tDone - tLoad,
        pixelsBuffer: pixels.buffer,
      },
      [pixels.buffer],
    );
  } catch (err) {
    ctx.postMessage({
      id,
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    });
  }
};
