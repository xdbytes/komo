/**
 * 按需懒加载 RAW Worker（spektrum-web-raw.wasm ONLY，D-20 / D-42 / D-42 补充三）：
 * - 由 RawDecodePool 创建，`init` 时收到主线程编译好的 `WebAssembly.Module`（收不到就按 URL 加载）；
 * - 同一份脚本有三种用法：
 *   · 单 Worker：`decode` 整图解码（含高光恢复）；
 *   · 协调：`prepare` 解包、线性化 → `split` 切带交出各带输入（或 `develop` 整图解完）；
 *   · 带：`band` 去马赛克 + 裁切量化 → `moments`（第一道汇合）→ `finish`（第二道汇合、恢复、转向）；
 *   两道汇合的直方图、二阶矩都是 Rust 读写的不透明字节，这里只转发；
 *   · 照片条缩略图：`thumbnail` 读入整个文件，取内嵌预览或从原始数据出小图（RawThumbnailer 管）；
 * - 像素都以 Transferable ArrayBuffer 零拷贝交出；用完由主线程 terminate() 归还全部线性内存；
 * - 若畸形 RAW 触发 panic = "abort"，故障完全隔离在本 Worker 内，主渲染器 WebGPU 毫发无伤。
 */

interface RawWasmResult {
  readonly width: number;
  readonly height: number;
  readonly meta_json: string;
  take_pixels: () => Uint8Array;
  free: () => void;
}

interface RawWasmPrepared {
  readonly bandable: boolean;
  readonly pixel_count: number;
  band_meta_json: () => string;
  plan_bands: (bands: number) => Uint32Array;
  band_input: (start: number, end: number) => Uint8Array;
  develop: () => RawWasmResult;
  free: () => void;
}

interface RawWasmBandResult {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
  readonly recovered_pixels: number;
  readonly recovery_white_ev: number;
  take_pixels: () => Uint8Array;
  free: () => void;
}

interface RawWasmBand {
  histogram: () => Uint8Array;
  moments: (histograms: Uint8Array[]) => Uint8Array | undefined;
  finish: (moments?: Uint8Array[]) => RawWasmBandResult;
  free: () => void;
}

interface RawWasmThumbnail {
  readonly width: number;
  readonly height: number;
  take_pixels: () => Uint8Array;
  free: () => void;
}

interface RawWasmModule {
  default: (init?: { module_or_path: WebAssembly.Module | string | URL }) => Promise<unknown>;
  decode_raw: (bytes: Uint8Array, fileName: string, maxDimension: number) => RawWasmResult;
  prepare_raw: (bytes: Uint8Array, fileName: string, maxDimension: number) => RawWasmPrepared;
  RawBand: new (input: Uint8Array) => RawWasmBand;
  filmstrip_thumbnail: (
    bytes: Uint8Array,
    fileName: string,
    longSide: number,
  ) => RawWasmThumbnail | undefined;
}

const ctx = self as unknown as DedicatedWorkerGlobalScope;

let modPromise: Promise<RawWasmModule> | null = null;
let prepared: RawWasmPrepared | null = null;
let band: RawWasmBand | null = null;

function load(module: WebAssembly.Module | null, wasmBaseUrl: string): Promise<RawWasmModule> {
  if (!modPromise) {
    const base = wasmBaseUrl.replace(/\/?$/, '/');
    const jsUrl = `${base}wasm/raw/spektrum_web_raw.js`;
    const wasmUrl = `${base}wasm/raw/spektrum_web_raw_bg.wasm`;
    modPromise = (async () => {
      const mod = (await import(/* @vite-ignore */ jsUrl)) as RawWasmModule;
      await mod.default({ module_or_path: module ?? wasmUrl });
      return mod;
    })();
  }
  return modPromise;
}

function requireMod(): Promise<RawWasmModule> {
  if (!modPromise) throw new Error('RAW Worker 尚未初始化');
  return modPromise;
}

function wholeReply(id: number, result: RawWasmResult, extra: Record<string, unknown>) {
  const width = result.width;
  const height = result.height;
  const metaJson = result.meta_json;
  const pixels = result.take_pixels();
  result.free();
  ctx.postMessage(
    { id, ok: true, width, height, metaJson, pixelsBuffer: pixels.buffer, ...extra },
    [pixels.buffer],
  );
}

ctx.onmessage = async (ev: MessageEvent) => {
  const msg = ev.data as { id: number; type: string } & Record<string, unknown>;
  const { id } = msg;
  try {
    switch (msg.type) {
      case 'init': {
        const t0 = performance.now();
        await load((msg.module as WebAssembly.Module | null) ?? null, String(msg.wasmBaseUrl));
        ctx.postMessage({ id, ok: true, wasmLoadMs: performance.now() - t0 });
        break;
      }

      // 单 Worker：整图解码（含高光恢复）
      case 'decode': {
        const mod = await requireMod();
        const t0 = performance.now();
        const result = mod.decode_raw(
          new Uint8Array(msg.buffer as ArrayBuffer),
          String(msg.fileName),
          Number(msg.maxDimension),
        );
        wholeReply(id, result, { decodeMs: performance.now() - t0 });
        break;
      }

      // 协调：解包、线性化（不能分带的在这里整图解完）
      case 'prepare': {
        const mod = await requireMod();
        prepared = mod.prepare_raw(
          new Uint8Array(msg.buffer as ArrayBuffer),
          String(msg.fileName),
          Number(msg.maxDimension),
        );
        ctx.postMessage({
          id,
          ok: true,
          bandable: prepared.bandable,
          pixelCount: prepared.pixel_count,
        });
        break;
      }

      // 协调：不分带，整图解完
      case 'develop': {
        if (!prepared) throw new Error('没有准备好的 RAW');
        const result = prepared.develop();
        prepared.free();
        prepared = null;
        wholeReply(id, result, {});
        break;
      }

      // 协调：切带，交出各带输入（每块一个独立 ArrayBuffer，Transfer）
      case 'split': {
        if (!prepared) throw new Error('没有准备好的 RAW');
        const cores = prepared.plan_bands(Number(msg.bands));
        const metaJson = prepared.band_meta_json();
        const meta = JSON.parse(metaJson) as { width: number; height: number };
        const buffers: ArrayBuffer[] = [];
        for (let i = 0; i + 1 < cores.length; i += 2) {
          buffers.push(prepared.band_input(cores[i], cores[i + 1]).buffer as ArrayBuffer);
        }
        prepared.free();
        prepared = null;
        ctx.postMessage(
          { id, ok: true, metaJson, width: meta.width, height: meta.height, buffers },
          buffers,
        );
        break;
      }

      // 带：去马赛克 + 裁切量化，交出核心行的直方图
      case 'band': {
        const mod = await requireMod();
        band = new mod.RawBand(new Uint8Array(msg.buffer as ArrayBuffer));
        const histogram = band.histogram();
        ctx.postMessage({ id, ok: true, histogram: histogram.buffer }, [histogram.buffer]);
        break;
      }

      // 带：第一道汇合（全部直方图）→ 本带二阶矩；null 是全图都不用恢复
      case 'moments': {
        if (!band) throw new Error('没有这一带');
        const parts = (msg.histograms as ArrayBuffer[]).map((b) => new Uint8Array(b));
        const moments = band.moments(parts);
        if (moments) {
          ctx.postMessage({ id, ok: true, moments: moments.buffer }, [moments.buffer]);
        } else {
          ctx.postMessage({ id, ok: true, moments: null });
        }
        break;
      }

      // 带：第二道汇合（全部二阶矩，或 null）→ 恢复 → 转向，交出输出空间里的矩形
      case 'finish': {
        if (!band) throw new Error('没有这一带');
        const all = msg.moments as ArrayBuffer[] | null;
        const result = band.finish(all ? all.map((b) => new Uint8Array(b)) : undefined);
        band.free();
        band = null;
        const pixels = result.take_pixels();
        const reply = {
          id,
          ok: true,
          x: result.x,
          y: result.y,
          width: result.width,
          height: result.height,
          recoveredPixels: result.recovered_pixels,
          recoveryWhiteEv: result.recovery_white_ev,
          pixelsBuffer: pixels.buffer,
        };
        result.free();
        ctx.postMessage(reply, [pixels.buffer]);
        break;
      }

      // 照片条缩略图：取不到时回 pixelsBuffer: null
      case 'thumbnail': {
        const mod = await requireMod();
        const file = msg.file as File;
        const bytes = new Uint8Array(await file.arrayBuffer());
        const thumb = mod.filmstrip_thumbnail(bytes, file.name, Number(msg.longSide));
        if (!thumb) {
          ctx.postMessage({ id, ok: true, pixelsBuffer: null });
          break;
        }
        const width = thumb.width;
        const height = thumb.height;
        const pixels = thumb.take_pixels();
        thumb.free();
        ctx.postMessage({ id, ok: true, width, height, pixelsBuffer: pixels.buffer }, [
          pixels.buffer,
        ]);
        break;
      }

      default:
        throw new Error(`RAW Worker 不认识的消息：${msg.type}`);
    }
  } catch (err) {
    ctx.postMessage({
      id,
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    });
  }
};
