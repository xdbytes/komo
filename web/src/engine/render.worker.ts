/**
 * 常驻 Render Worker（spektrum-web-render.wasm ONLY，严禁引入 spektrum-web-raw）：
 * - 在 OffscreenCanvas 上零拷贝驱动 WebGPU Surface；
 * - 严格按 self.requestAnimationFrame 节拍合并提交渲染帧，绝不每帧同步 await onSubmittedWorkDone()；
 * - GpuHistogram 每帧仅异步回读 1,040 B，与 rAF 完全并发解耦；
 * - 缩略图与分块导出均逐项/逐块 yield 回事件循环，支持瞬时取消。
 */

import type {
  EditState,
  ExportFormat,
  ExportSpace,
  RenderPhase,
  ZoomMode,
} from './types';

interface RenderWasmModule {
  default: (moduleOrPath?: string | URL) => Promise<unknown>;
  is_raw_file: (header: Uint8Array, fileName: string) => boolean;
  param_specs_json: () => string;
  parse_toml_json: (text: string) => string;
  state_to_toml: (stateJson: string) => string;
  validate_state_json: (stateJson: string) => string;
  WebEngine: {
    create_offscreen: (
      canvas: OffscreenCanvas,
      width: number,
      height: number,
      preferDisplayP3: boolean,
      filmTomls: string[],
    ) => Promise<WasmWebEngine>;
  };
}

interface WasmDeviceLostMonitor {
  wait: () => Promise<string>;
}

interface WasmHistogramReadback {
  read_json: () => Promise<string>;
}

interface WasmAutoExposureTask {
  run: () => Promise<number>;
}

interface WasmThumbnailFrame {
  readonly index: number;
  readonly width: number;
  readonly height: number;
  take_rgba: () => Uint8Array;
  free: () => void;
}

interface WasmThumbnailTask {
  readonly count: number;
  cancel: () => void;
  render_next: () => Promise<WasmThumbnailFrame | undefined>;
  free: () => void;
}

interface WasmExportTask {
  readonly total_tiles: number;
  readonly completed_tiles: number;
  readonly cancelled: boolean;
  cancel: () => void;
  step_tile: () => Promise<boolean>;
  finish_bytes: () => Uint8Array;
  free: () => void;
}

interface WasmWebEngine {
  engine_info_json: () => string;
  add_film_stocks: (tomls: string[]) => number;
  get_stock_gallery_json: () => string;
  get_recommended_paper: (stockId: string) => string;
  resize: (width: number, height: number) => void;
  open_regular_photo: (bytes: Uint8Array) => string;
  open_embedded_preview: (bytes: Uint8Array) => string | undefined;
  open_raw_decoded: (pixels: Uint8Array, metaJson: string) => string;
  get_history_snapshot_json: () => string;
  set_paper_locked: (locked: boolean) => void;
  preview_state_json: (json: string) => void;
  commit_state_json: (json: string) => string;
  undo: () => string;
  redo: () => string;
  reset_history: (stateJson: string, paperLocked: boolean) => string;
  reset_all: (baseline: number) => string;
  export_toml: () => string;
  import_toml: (text: string) => string;
  take_device_lost_monitor: () => WasmDeviceLostMonitor | undefined;
  render_frame: (
    phase: string,
    zoomMode: string,
    panX: number,
    panY: number,
    compareOriginal: boolean,
  ) => string;
  take_histogram_readback: () => WasmHistogramReadback | undefined;
  create_auto_exposure_task: () => WasmAutoExposureTask;
  create_thumbnail_task: (maxSide: number, paperLocked: boolean) => WasmThumbnailTask;
  create_export_task: (format: string, space: string, tileSize: number) => WasmExportTask;
  release_caches: () => void;
  trim_caches: () => void;
  free: () => void;
}

const ctx = self as unknown as DedicatedWorkerGlobalScope;

let wasmMod: RenderWasmModule | null = null;
let engine: WasmWebEngine | null = null;

// 视口与 rAF 节拍合并状态（承接 W0 结论：永不每帧同步等 GPU）
let zoomMode: ZoomMode = 'fit';
let panX = 0;
let panY = 0;
let compareOriginal = false;
let pendingPhase: RenderPhase | null = null;
let rafScheduled = false;
let histogramInFlight = false;

let activeThumbRunId = 0;
let thumbChain: Promise<void> = Promise.resolve();
let activeExportRunId = 0;
let activeExportCancelled = false;
let isDisposing = false;

function scheduleRender(phase: RenderPhase) {
  // 若已有待渲染请求，Settled 优先于 Interactive（防止松手补全被覆盖）
  if (pendingPhase === null || phase === 'settled') {
    pendingPhase = phase;
  }
  if (rafScheduled) return;
  rafScheduled = true;
  ctx.requestAnimationFrame(() => {
    rafScheduled = false;
    const phaseToRun = pendingPhase;
    pendingPhase = null;
    if (!engine || !phaseToRun) return;
    try {
      const json = engine.render_frame(phaseToRun, zoomMode, panX, panY, compareOriginal);
      const metrics = JSON.parse(json);
      ctx.postMessage({ type: 'frame', metrics });
      if (metrics.hasHistogram && !histogramInFlight) {
        const readback = engine.take_histogram_readback();
        if (readback) {
          histogramInFlight = true;
          readback
            .read_json()
            .then((histJson) => {
              ctx.postMessage({ type: 'histogram', data: JSON.parse(histJson) });
            })
            .catch(() => {
              // 忽略单帧直方图读取失败，下一帧自动补采
            })
            .finally(() => {
              histogramInFlight = false;
            });
        }
      }
    } catch (err) {
      ctx.postMessage({ type: 'renderError', error: String(err) });
    }
  });
}

function replyOk(id: number, data: unknown, transfer?: Transferable[]) {
  ctx.postMessage({ type: 'reply', id, ok: true, data }, transfer ?? []);
}

function replyErr(id: number, error: unknown) {
  ctx.postMessage({
    type: 'reply',
    id,
    ok: false,
    error: error instanceof Error ? error.message : String(error),
  });
}

function requireEngine(): WasmWebEngine {
  if (!engine) throw new Error('Render Worker 引擎尚未初始化');
  return engine;
}

ctx.onmessage = async (ev: MessageEvent) => {
  const msg = ev.data;
  const id: number | undefined = msg.id;

  try {
    switch (msg.type) {
      case 'init': {
        const base = String(msg.wasmBaseUrl).replace(/\/?$/, '/');
        const jsUrl = `${base}wasm/render/spektrum_web_render.js`;
        const wasmUrl = `${base}wasm/render/spektrum_web_render_bg.wasm`;
        const mod = (await import(/* @vite-ignore */ jsUrl)) as RenderWasmModule;
        await mod.default(wasmUrl);
        wasmMod = mod;
        engine = await mod.WebEngine.create_offscreen(
          msg.canvas as OffscreenCanvas,
          msg.width,
          msg.height,
          Boolean(msg.preferDisplayP3),
          msg.initialFilmTomls as string[],
        );
        isDisposing = false;
        const lostMonitor = engine.take_device_lost_monitor();
        if (lostMonitor) {
          void lostMonitor
            .wait()
            .then((json) => {
              if (isDisposing) return;
              try {
                const parsed = JSON.parse(json) as { reason?: string; message?: string };
                if (parsed.reason === 'disposed') return;
                ctx.postMessage({
                  type: 'deviceLost',
                  reason: parsed.reason ?? 'unknown',
                  message: parsed.message ?? '',
                });
              } catch {
                ctx.postMessage({ type: 'deviceLost', reason: 'unknown', message: '' });
              }
            })
            .catch(() => {});
        }
        const info = {
          ...JSON.parse(engine.engine_info_json()),
          backendMode: 'offscreen-worker',
        };
        const paramSpecs = JSON.parse(mod.param_specs_json());
        const gallery = JSON.parse(engine.get_stock_gallery_json());
        const history = JSON.parse(engine.get_history_snapshot_json());
        replyOk(id!, { info, paramSpecs, gallery, history });
        break;
      }

      case 'addFilmStocks': {
        const eng = requireEngine();
        const count = eng.add_film_stocks(msg.filmTomls as string[]);
        const gallery = JSON.parse(eng.get_stock_gallery_json());
        replyOk(id!, { count, gallery });
        break;
      }

      case 'isRawFile': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        const isRaw = wasmMod.is_raw_file(new Uint8Array(msg.header as ArrayBuffer), msg.fileName);
        replyOk(id!, isRaw);
        break;
      }

      case 'resize': {
        if (engine) {
          engine.resize(msg.width, msg.height);
          scheduleRender('settled');
        }
        break;
      }

      case 'openRegularPhoto': {
        const eng = requireEngine();
        const bytes = new Uint8Array(msg.buffer as ArrayBuffer);
        const meta = JSON.parse(eng.open_regular_photo(bytes));
        scheduleRender('settled');
        replyOk(id!, meta);
        break;
      }

      case 'openEmbeddedPreview': {
        const eng = requireEngine();
        const bytes = new Uint8Array(msg.buffer as ArrayBuffer);
        const metaJson = eng.open_embedded_preview(bytes);
        if (metaJson) {
          scheduleRender('settled');
          replyOk(id!, JSON.parse(metaJson));
        } else {
          replyOk(id!, null);
        }
        break;
      }

      case 'openRawDecoded': {
        const eng = requireEngine();
        // 32 MiB 分块写入 GPU 纹理后立刻丢弃 pixels 引用，保持常驻 Worker 堆低水位
        const pixels = new Uint8Array(msg.pixelsBuffer as ArrayBuffer);
        const meta = JSON.parse(eng.open_raw_decoded(pixels, msg.metaJson as string));
        scheduleRender('settled');
        replyOk(id!, meta);
        break;
      }

      case 'previewState': {
        if (engine) {
          engine.preview_state_json(JSON.stringify(msg.state as EditState));
          scheduleRender('interactive');
        }
        break;
      }

      case 'commitState': {
        const eng = requireEngine();
        const snap = JSON.parse(eng.commit_state_json(JSON.stringify(msg.state as EditState)));
        scheduleRender('settled');
        replyOk(id!, snap);
        break;
      }

      case 'undo': {
        const eng = requireEngine();
        const snap = JSON.parse(eng.undo());
        scheduleRender('settled');
        replyOk(id!, snap);
        break;
      }

      case 'redo': {
        const eng = requireEngine();
        const snap = JSON.parse(eng.redo());
        scheduleRender('settled');
        replyOk(id!, snap);
        break;
      }

      case 'resetHistory': {
        const eng = requireEngine();
        const snap = JSON.parse(
          eng.reset_history(JSON.stringify(msg.state as EditState), Boolean(msg.paperLocked)),
        );
        scheduleRender('settled');
        replyOk(id!, snap);
        break;
      }

      case 'resetAll': {
        const eng = requireEngine();
        const snap = JSON.parse(eng.reset_all(Number(msg.exposureBaseline ?? 0)));
        scheduleRender('settled');
        replyOk(id!, snap);
        break;
      }

      case 'setPaperLocked': {
        if (engine) {
          engine.set_paper_locked(Boolean(msg.locked));
        }
        break;
      }

      case 'getRecommendedPaper': {
        const eng = requireEngine();
        replyOk(id!, eng.get_recommended_paper(String(msg.stockId)));
        break;
      }

      case 'exportToml': {
        const eng = requireEngine();
        replyOk(id!, eng.export_toml());
        break;
      }

      case 'importToml': {
        const eng = requireEngine();
        const res = JSON.parse(eng.import_toml(String(msg.text)));
        scheduleRender('settled');
        replyOk(id!, res);
        break;
      }

      case 'parseToml': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(id!, JSON.parse(wasmMod.parse_toml_json(String(msg.text))));
        break;
      }

      case 'stateToToml': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(id!, wasmMod.state_to_toml(JSON.stringify(msg.state as EditState)));
        break;
      }

      case 'validateState': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(id!, JSON.parse(wasmMod.validate_state_json(JSON.stringify(msg.state as EditState))));
        break;
      }

      case 'setViewport': {
        zoomMode = msg.zoomMode as ZoomMode;
        panX = Number(msg.panX ?? 0);
        panY = Number(msg.panY ?? 0);
        compareOriginal = Boolean(msg.compareOriginal);
        scheduleRender((msg.phase as RenderPhase) ?? 'settled');
        break;
      }

      case 'requestRender': {
        scheduleRender((msg.phase as RenderPhase) ?? 'settled');
        break;
      }

      case 'autoExposure': {
        const eng = requireEngine();
        const task = eng.create_auto_exposure_task();
        const ev = await task.run();
        replyOk(id!, ev);
        break;
      }

      case 'cancelThumbnails': {
        // 仅递增代数标记，让进行中的 await render_next() 自然退出并释放，严禁跨 await 重入 &mut self。
        activeThumbRunId++;
        break;
      }

      case 'renderThumbnails': {
        const eng = requireEngine();
        const runId = ++activeThumbRunId;
        const maxSide = Number(msg.maxSide);
        const paperLocked = Boolean(msg.paperLocked);
        const reqId = id!;

        // 串行等待上一个缩略图任务的最后一步 render_next() 归还控制权，再开启新任务
        thumbChain = thumbChain
          .catch(() => {})
          .then(async () => {
            if (runId !== activeThumbRunId || !engine) {
              replyOk(reqId, { completed: false });
              return;
            }
            const task = eng.create_thumbnail_task(maxSide, paperLocked);
            try {
              while (runId === activeThumbRunId && engine) {
                const frame = await task.render_next();
                if (!frame) break;
                if (runId !== activeThumbRunId) {
                  frame.free();
                  break;
                }
                const rgba = frame.take_rgba();
                const payload = {
                  type: 'thumbFrame',
                  reqId,
                  index: frame.index,
                  width: frame.width,
                  height: frame.height,
                  rgbaBuffer: rgba.buffer,
                };
                frame.free();
                ctx.postMessage(payload, [rgba.buffer]);
              }
              replyOk(reqId, { completed: runId === activeThumbRunId });
            } catch (err) {
              replyErr(reqId, err);
            } finally {
              task.free();
            }
          });
        break;
      }

      case 'cancelExport': {
        // 仅设 JS 取消标记，让进行中的 await step_tile() 完成后自然退出，避免跨 await 重入 &mut self。
        activeExportCancelled = true;
        activeExportRunId++;
        break;
      }

      case 'exportPhoto': {
        const eng = requireEngine();
        const exportRunId = ++activeExportRunId;
        activeExportCancelled = false;
        const task = eng.create_export_task(
          msg.format as ExportFormat,
          msg.space as ExportSpace,
          Number(msg.tileSize ?? 1024),
        );
        const totalTiles = task.total_tiles;
        try {
          let more = true;
          while (more && !activeExportCancelled && exportRunId === activeExportRunId) {
            more = await task.step_tile();
            if (activeExportCancelled || exportRunId !== activeExportRunId) break;
            ctx.postMessage({
              type: 'exportProgress',
              reqId: id,
              completedTiles: task.completed_tiles,
              totalTiles,
            });
          }
          if (activeExportCancelled || exportRunId !== activeExportRunId) {
            replyOk(id!, { cancelled: true });
          } else {
            const bytes = task.finish_bytes();
            replyOk(id!, { cancelled: false, buffer: bytes.buffer }, [bytes.buffer]);
          }
        } finally {
          task.free();
        }
        break;
      }

      case 'releaseCaches': {
        engine?.release_caches();
        break;
      }

      case 'trimCaches': {
        engine?.trim_caches();
        break;
      }

      case 'dispose': {
        isDisposing = true;
        activeThumbRunId++;
        activeExportCancelled = true;
        activeExportRunId++;
        engine?.free();
        engine = null;
        break;
      }

      default:
        if (id !== undefined) {
          replyErr(id, `未知 Render Worker 指令：${msg.type}`);
        }
    }
  } catch (err) {
    if (id !== undefined) {
      replyErr(id, err);
    } else {
      ctx.postMessage({ type: 'renderError', error: String(err) });
    }
  }
};
