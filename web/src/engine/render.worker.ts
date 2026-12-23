/**
 * 常驻 Render Worker（komo-web-render.wasm ONLY，严禁引入 komo-web-raw）：
 * - 在 OffscreenCanvas 上零拷贝驱动 WebGPU Surface；
 * - 严格按 self.requestAnimationFrame 节拍合并提交渲染帧，绝不每帧同步 await onSubmittedWorkDone()；
 * - 缩略图持久复用独立 Scheduler，逐张提交、逐张让路主图 rAF 与切图指令（冷建查找表在切卷预算内，不落盘缓存）；
 * - Worker 内复用单张 OffscreenCanvas 异步导出轻量 JPEG Blob，主线程零 canvas / toDataURL 开销。
 */

import { RAW_DENOISER_WARM_DELAY_MS, thumbnailsMustWait } from './types';
import { renderWasmUrls } from './wasmUrls';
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
  strip_state_for_style_copy_json: (stateJson: string) => string;
  apply_style_json: (currentJson: string, styleJson: string) => string;
  crop_info_json: (sourceW: number, sourceH: number, compJson: string) => string;
  crop_apply_drag_json: (
    sourceW: number,
    sourceH: number,
    compJson: string,
    handle: string,
    du: number,
    dv: number,
  ) => string;
  crop_apply_zoom_json: (
    sourceW: number,
    sourceH: number,
    compJson: string,
    factor: number,
    anchorX: number,
    anchorY: number,
  ) => string;
  crop_set_aspect_json: (
    sourceW: number,
    sourceH: number,
    compJson: string,
    presetId: string,
  ) => string;
  crop_set_orientation_json: (
    sourceW: number,
    sourceH: number,
    compJson: string,
    wantLandscape: boolean,
  ) => string;
  crop_rotate_json: (
    sourceW: number,
    sourceH: number,
    compJson: string,
    clockwise: boolean,
  ) => string;
  crop_toggle_mirror_json: (sourceW: number, sourceH: number, compJson: string) => string;
  effective_canvas_size_json: (sourceW: number, sourceH: number, stateJson: string) => string;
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

interface WasmThumbnailBatchResult {
  readonly width: number;
  readonly height: number;
  indices_json: () => string;
  take_rgba: () => Uint8Array;
  free: () => void;
}

interface WasmThumbnailBatchReadback {
  read_all: () => Promise<WasmThumbnailBatchResult>;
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
  set_stage_backdrop: (r: number, g: number, b: number, fitPadding: number) => void;
  open_regular_photo: (bytes: Uint8Array) => string;
  open_embedded_preview: (bytes: Uint8Array) => string | undefined;
  open_raw_decoded: (pixels: Uint8Array, metaJson: string) => string;
  begin_raw_photo: (metaJson: string) => void;
  upload_raw_block: (x: number, y: number, w: number, h: number, pixels: Uint8Array) => void;
  commit_raw_photo: (recoveredPixels: number) => string;
  abort_raw_photo: () => void;
  warm_raw_denoiser: () => void;
  get_history_snapshot_json: () => string;
  set_paper_locked: (locked: boolean) => void;
  preview_state_json: (json: string) => void;
  commit_state_json: (json: string) => string;
  undo: () => string;
  redo: () => string;
  reset_history: (stateJson: string, paperLocked: boolean) => string;
  reset_all: () => string;
  export_toml: () => string;
  import_toml: (text: string) => string;
  take_device_lost_monitor: () => WasmDeviceLostMonitor | undefined;
  render_frame: (
    phase: string,
    zoomMode: string,
    scale: number,
    panX: number,
    panY: number,
    compareOriginal: boolean,
  ) => string;
  render_crop_frame: (
    phase: string,
    viewU0: number,
    viewV0: number,
    viewU1: number,
    viewV1: number,
  ) => string;
  take_histogram_readback: () => WasmHistogramReadback | undefined;
  present_fade: () => boolean;
  create_auto_exposure_task: () => WasmAutoExposureTask;
  prepare_thumbnails: (maxSide: number, paperLocked: boolean) => string;
  render_thumbnail_batch: (indices: Uint32Array) => WasmThumbnailBatchReadback | undefined;
  create_export_task: (
    format: string,
    space: string,
    jpegQuality: number,
    tileSize: number,
  ) => WasmExportTask;
  release_caches: () => void;
  trim_caches: () => void;
  free: () => void;
}

interface ThumbPlan {
  width: number;
  height: number;
  items: Array<{ index: number }>;
}

const ctx = self as unknown as DedicatedWorkerGlobalScope;

let wasmMod: RenderWasmModule | null = null;
let engine: WasmWebEngine | null = null;

// 视口与 rAF 节拍合并状态（承接 W0 结论：永不每帧同步等 GPU）
let zoomMode: ZoomMode = 'fit';
let viewScale = 1;
let stageBackdrop: [number, number, number, number] | null = null;
let panX = 0;
let panY = 0;
let compareOriginal = false;
let cropMode = false;
let cropViewRect: [number, number, number, number] | null = null;
let pendingPhase: RenderPhase | null = null;
let rafScheduled = false;
/** 最近一次拖动帧的请求时刻；松手补全时清掉。拖动期间缩略图整批暂停，见 `thumbnailsMustWait`。 */
let lastInteractiveTs = Number.NEGATIVE_INFINITY;
/** 换图淡入的帧循环（只重画 Blit，不跑流水线）与最近一次正式渲染所在帧的时间戳。 */
let fadeRafScheduled = false;
let lastRenderFrameTs = -1;
let histogramInFlight = false;

let activeThumbRunId = 0;
let thumbChain: Promise<void> = Promise.resolve();
let activeExportRunId = 0;
let activeExportCancelled = false;
let isDisposing = false;

// 复用单张 OffscreenCanvas 做缩略图 JPEG 编码，避免主线程每张创建 <canvas> 与 toDataURL
let thumbEncodeCanvas: OffscreenCanvas | null = null;
let thumbEncodeCtx: OffscreenCanvasRenderingContext2D | null = null;
const supportsWorkerBlobEncode =
  typeof OffscreenCanvas !== 'undefined' &&
  typeof OffscreenCanvas.prototype.convertToBlob === 'function';

function yieldToEventLoop(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

async function encodeThumbBatchBlobs(
  indices: number[],
  width: number,
  height: number,
  rgbaAll: Uint8Array,
): Promise<Array<{ index: number; width: number; height: number; blob: Blob }> | null> {
  if (!supportsWorkerBlobEncode) return null;
  if (!thumbEncodeCanvas || thumbEncodeCanvas.width !== width || thumbEncodeCanvas.height !== height) {
    thumbEncodeCanvas = new OffscreenCanvas(width, height);
    thumbEncodeCtx = thumbEncodeCanvas.getContext('2d');
  }
  const c2d = thumbEncodeCtx;
  if (!c2d || !thumbEncodeCanvas) return null;

  const frameBytes = width * height * 4;
  const out: Array<{ index: number; width: number; height: number; blob: Blob }> = [];
  for (let i = 0; i < indices.length; i++) {
    const slice = new Uint8ClampedArray(
      rgbaAll.buffer as ArrayBuffer,
      rgbaAll.byteOffset + i * frameBytes,
      frameBytes,
    );
    c2d.putImageData(new ImageData(slice, width, height), 0, 0);
    const blob = await thumbEncodeCanvas.convertToBlob({ type: 'image/jpeg', quality: 0.85 });
    out.push({ index: indices[i], width, height, blob });
  }
  return out;
}

/** 异步读回一份直方图；读的时候又有新帧统计好了，读完接着取，保证最后一帧的一定送到。 */
function readHistogram() {
  if (histogramInFlight) return;
  const readback = engine?.take_histogram_readback();
  if (!readback) return;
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
      readHistogram();
    });
}

function executeRenderFrame(phaseToRun: RenderPhase) {
  if (!engine) return;
  try {
    const json = cropMode
      ? engine.render_crop_frame(
          phaseToRun,
          cropViewRect ? cropViewRect[0] : Number.NaN,
          cropViewRect ? cropViewRect[1] : Number.NaN,
          cropViewRect ? cropViewRect[2] : Number.NaN,
          cropViewRect ? cropViewRect[3] : Number.NaN,
        )
      : engine.render_frame(phaseToRun, zoomMode, viewScale, panX, panY, compareOriginal);
    const metrics = JSON.parse(json);
    ctx.postMessage({ type: 'frame', metrics });
    if (metrics.fading) scheduleFade();
    if (metrics.hasHistogram) readHistogram();
  } catch (err) {
    ctx.postMessage({ type: 'renderError', error: String(err) });
  }
}

/** 淡入进行中且这一帧没有正式渲染时，只把结果与旧画面快照按透明度重画上屏。 */
function scheduleFade() {
  if (fadeRafScheduled) return;
  fadeRafScheduled = true;
  ctx.requestAnimationFrame((ts) => {
    fadeRafScheduled = false;
    if (!engine) return;
    // 这一帧已有（或将有）正式渲染：它会自己叠淡入层，下一帧再接着淡
    if (rafScheduled || ts === lastRenderFrameTs) {
      scheduleFade();
      return;
    }
    try {
      if (engine.present_fade()) scheduleFade();
    } catch {
      // 淡入只是过渡效果，出错就停在新画面
    }
  });
}

function scheduleRender(phase: RenderPhase) {
  lastInteractiveTs = phase === 'interactive' ? performance.now() : Number.NEGATIVE_INFINITY;
  // 若已有待渲染请求，Settled 优先于 Interactive（防止松手补全被覆盖）
  if (pendingPhase === null || phase === 'settled') {
    pendingPhase = phase;
  }
  if (rafScheduled) return;
  rafScheduled = true;
  ctx.requestAnimationFrame((ts) => {
    rafScheduled = false;
    lastRenderFrameTs = ts;
    const phaseToRun = pendingPhase;
    pendingPhase = null;
    if (!engine || !phaseToRun) return;
    executeRenderFrame(phaseToRun);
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

/** 缩略图出图顺序：优先槽位（当前选中胶片/相纸 + 首屏可见区）在前，其余按自然目录顺序。 */
function buildOrderedIndices(plan: ThumbPlan, priorityIndices?: number[]): number[] {
  const total = plan.items.length;
  const seen = new Set<number>();
  const ordered: number[] = [];
  for (const idx of priorityIndices ?? []) {
    if (idx >= 0 && idx < total && !seen.has(idx)) {
      seen.add(idx);
      ordered.push(idx);
    }
  }
  for (const item of plan.items) {
    if (!seen.has(item.index)) {
      seen.add(item.index);
      ordered.push(item.index);
    }
  }
  return ordered;
}

ctx.onmessage = async (ev: MessageEvent) => {
  const msg = ev.data;
  const id: number | undefined = msg.id;

  try {
    switch (msg.type) {
      case 'init': {
        const urls = renderWasmUrls(String(msg.wasmBaseUrl));
        const mod = (await import(/* @vite-ignore */ urls.js)) as RenderWasmModule;
        await mod.default(urls.wasm);
        wasmMod = mod;
        engine = await mod.WebEngine.create_offscreen(
          msg.canvas as OffscreenCanvas,
          msg.width,
          msg.height,
          Boolean(msg.preferDisplayP3),
          msg.initialFilmTomls as string[],
        );
        if (stageBackdrop) engine.set_stage_backdrop(...stageBackdrop);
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

      case 'setStageBackdrop': {
        stageBackdrop = [Number(msg.r), Number(msg.g), Number(msg.b), Number(msg.fitPadding)];
        if (engine) {
          engine.set_stage_backdrop(...stageBackdrop);
          scheduleRender('settled');
        }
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
        setTimeout(() => engine?.warm_raw_denoiser(), RAW_DENOISER_WARM_DELAY_MS);
        break;
      }

      case 'openRawDecoded': {
        const eng = requireEngine();
        // 经单块 32 MiB 复用缓冲流式写入 GPU 纹理，绝不向常驻 Worker WASM 堆拷贝整张数百 MiB 像素
        const pixels = new Uint8Array(msg.pixelsBuffer as ArrayBuffer);
        const meta = JSON.parse(eng.open_raw_decoded(pixels, msg.metaJson as string));
        if (!msg.deferRender) {
          scheduleRender('settled');
        }
        replyOk(id!, meta);
        break;
      }

      // 分带解码（D-42 补充三）：建待提交纹理 → 各块按矩形写入（32 MiB 复用缓冲）→ 到齐后安装
      case 'rawBegin': {
        const eng = requireEngine();
        eng.begin_raw_photo(msg.metaJson as string);
        replyOk(id!, null);
        break;
      }

      case 'rawBlock': {
        const eng = requireEngine();
        const pixels = new Uint8Array(msg.pixelsBuffer as ArrayBuffer);
        eng.upload_raw_block(
          msg.x as number,
          msg.y as number,
          msg.width as number,
          msg.height as number,
          pixels,
        );
        replyOk(id!, null);
        break;
      }

      case 'rawCommit': {
        const eng = requireEngine();
        const meta = JSON.parse(eng.commit_raw_photo(msg.recoveredPixels as number));
        if (!msg.deferRender) {
          scheduleRender('settled');
        }
        replyOk(id!, meta);
        break;
      }

      case 'rawAbort': {
        engine?.abort_raw_photo();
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
        const snap = JSON.parse(eng.reset_all());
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

      case 'stripStateForStyleCopy': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(wasmMod.strip_state_for_style_copy_json(JSON.stringify(msg.state as EditState))),
        );
        break;
      }

      case 'applyStyle': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.apply_style_json(
              JSON.stringify(msg.current as EditState),
              JSON.stringify(msg.style as EditState),
            ),
          ),
        );
        break;
      }

      case 'setCropMode': {
        cropMode = Boolean(msg.active);
        if (!cropMode) cropViewRect = null;
        if (cropMode) compareOriginal = false;
        scheduleRender('settled');
        break;
      }

      case 'setCropViewRect': {
        const rect = msg.rect as [number, number, number, number] | null;
        cropViewRect = Array.isArray(rect) && rect.length === 4 ? rect : null;
        if (cropMode) {
          scheduleRender('interactive');
        }
        break;
      }

      case 'cropInfo': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.crop_info_json(
              Number(msg.sourceW),
              Number(msg.sourceH),
              JSON.stringify(msg.comp),
            ),
          ),
        );
        break;
      }

      case 'cropApplyDrag': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.crop_apply_drag_json(
              Number(msg.sourceW),
              Number(msg.sourceH),
              JSON.stringify(msg.comp),
              String(msg.handle),
              Number(msg.du),
              Number(msg.dv),
            ),
          ),
        );
        break;
      }

      case 'cropApplyZoom': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.crop_apply_zoom_json(
              Number(msg.sourceW),
              Number(msg.sourceH),
              JSON.stringify(msg.comp),
              Number(msg.factor),
              Number(msg.anchorX),
              Number(msg.anchorY),
            ),
          ),
        );
        break;
      }

      case 'cropSetAspect': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.crop_set_aspect_json(
              Number(msg.sourceW),
              Number(msg.sourceH),
              JSON.stringify(msg.comp),
              String(msg.preset),
            ),
          ),
        );
        break;
      }

      case 'cropSetOrientation': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.crop_set_orientation_json(
              Number(msg.sourceW),
              Number(msg.sourceH),
              JSON.stringify(msg.comp),
              Boolean(msg.wantLandscape),
            ),
          ),
        );
        break;
      }

      case 'cropRotate': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.crop_rotate_json(
              Number(msg.sourceW),
              Number(msg.sourceH),
              JSON.stringify(msg.comp),
              Boolean(msg.clockwise),
            ),
          ),
        );
        break;
      }

      case 'cropToggleMirror': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.crop_toggle_mirror_json(
              Number(msg.sourceW),
              Number(msg.sourceH),
              JSON.stringify(msg.comp),
            ),
          ),
        );
        break;
      }

      case 'effectiveCanvasSize': {
        if (!wasmMod) throw new Error('WASM 尚未加载');
        replyOk(
          id!,
          JSON.parse(
            wasmMod.effective_canvas_size_json(
              Number(msg.sourceW),
              Number(msg.sourceH),
              JSON.stringify(msg.state as EditState),
            ),
          ),
        );
        break;
      }

      case 'setViewport': {
        zoomMode = msg.zoomMode as ZoomMode;
        viewScale = Number(msg.scale ?? 1);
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
        activeThumbRunId++;
        break;
      }

      case 'renderThumbnails': {
        const eng = requireEngine();
        const runId = ++activeThumbRunId;
        const maxSide = Number(msg.maxSide);
        const paperLocked = Boolean(msg.paperLocked);
        const priorityIndices = Array.isArray(msg.priorityIndices)
          ? (msg.priorityIndices as number[])
          : undefined;
        const reqId = id!;

        thumbChain = thumbChain
          .catch(() => {})
          .then(async () => {
            if (runId !== activeThumbRunId || !engine || engine !== eng) {
              replyOk(reqId, { completed: false });
              return;
            }

            try {
              const plan = JSON.parse(eng.prepare_thumbnails(maxSide, paperLocked)) as ThumbPlan;
              const queue = buildOrderedIndices(plan, priorityIndices);
              let cursor = 0;

              while (cursor < queue.length && runId === activeThumbRunId && engine === eng) {
                if (thumbnailsMustWait(pendingPhase !== null || rafScheduled, lastInteractiveTs)) {
                  await yieldToEventLoop();
                  continue;
                }

                // 逐张提交：遇到要冷建查找表的槽位也只占一张的时间，随后立即让路
                const idx = queue[cursor++];
                const readback = eng.render_thumbnail_batch(new Uint32Array([idx]));
                if (!readback) continue;

                const result = await readback.read_all();
                if (runId !== activeThumbRunId || engine !== eng) {
                  result.free();
                  break;
                }

                const indices = JSON.parse(result.indices_json()) as number[];
                const width = result.width;
                const height = result.height;
                const rgbaAll = result.take_rgba();
                result.free();

                const blobs = await encodeThumbBatchBlobs(indices, width, height, rgbaAll);
                if (runId !== activeThumbRunId || engine !== eng) break;

                if (blobs) {
                  ctx.postMessage({
                    type: 'thumbBatch',
                    reqId,
                    frames: blobs,
                  });
                } else {
                  ctx.postMessage(
                    {
                      type: 'thumbBatchRaw',
                      reqId,
                      indices,
                      width,
                      height,
                      rgbaBuffer: rgbaAll.buffer,
                    },
                    [rgbaAll.buffer],
                  );
                }

                // 每张主动让出一个宏任务，保证切图/parseToml/renderFrame 随时插队
                await yieldToEventLoop();
              }

              replyOk(reqId, { completed: runId === activeThumbRunId });
            } catch (err) {
              replyErr(reqId, err);
            }
          });
        break;
      }

      case 'cancelExport': {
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
          Number(msg.jpegQuality ?? 95),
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
