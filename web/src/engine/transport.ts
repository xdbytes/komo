/**
 * Worker 渲染传输层 + 统一双 Worker 协调器（KomoEngine，D-42）：
 * - 优先走 Dedicated RenderWorker + OffscreenCanvas WebGPU；若环境不支持自动回退至主线程同一份 WASM；
 * - 结合懒加载 RawDecodePool：
 *   1. 打开 JPEG/PNG/8&16 位 TIFF：仅走 RenderWorker，浏览器零下载 komo-web-raw.wasm；
 *   2. 打开 DNG / 7 品牌 RAW：先经 RenderWorker < 50 ms 秒提内嵌预览上屏 → 协调 Worker 解包、按行带
 *      切开交给多个带 Worker（D-42 补充三，不能分带或像素少时单 Worker 整图解）→ 各块 Transferable
 *      零拷贝交给 RenderWorker 按矩形 32 MiB 分块写入 GPU 纹理 → 到齐后安装；全部 Worker 用完即
 *      terminate() 回收线性内存，切新图立即取消；
 * - 监听 visibilitychange 释放中间显存与裁剪 CPU 3D LUT 缓存。
 */

import { MainThreadRenderTransport } from './mainThreadTransport';
import { RawCancelledError, RawDecodePool, type RawBlockSink } from './rawManager';
import type {
  AspectPresetId,
  Composition,
  CropHandle,
  CropInfo,
  CropOpResult,
  DeviceLostEvent,
  EditState,
  EffectiveCanvasSize,
  EngineInfo,
  ExportFormat,
  ExportProgress,
  ExportSpace,
  FilmManifest,
  HistogramData,
  HistorySnapshot,
  OpenFileOutcome,
  ParamSpecs,
  PhotoMeta,
  RawWorkerStatus,
  RenderFrameMetrics,
  RenderPhase,
  RenderTransport,
  StockGallery,
  ThumbnailResult,
  TomlLoadResult,
  TomlParseOutcome,
  ZoomMode,
} from './types';

class WorkerRenderTransport implements RenderTransport {
  readonly mode = 'offscreen-worker' as const;

  private worker: Worker | null = null;
  private nextId = 1;
  private pending = new Map<
    number,
    { resolve: (v: unknown) => void; reject: (e: Error) => void }
  >();
  private thumbCallbacks = new Map<number, (frames: ThumbnailResult[]) => void>();
  private exportCallbacks = new Map<number, (p: ExportProgress) => void>();
  private histListeners = new Set<(h: HistogramData) => void>();
  private lastHistogram: HistogramData | null = null;
  private frameListeners = new Set<(m: RenderFrameMetrics) => void>();
  private deviceLostListeners = new Set<(ev: DeviceLostEvent) => void>();
  private isDisposed = false;

  private call<T>(
    payload: Record<string, unknown>,
    transfer?: Transferable[],
    reqIdOverride?: number,
  ): Promise<T> {
    if (!this.worker) return Promise.reject(new Error('Render Worker 已释放'));
    const id = reqIdOverride ?? this.nextId++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
      });
      this.worker!.postMessage({ ...payload, id }, transfer ?? []);
    });
  }

  async init(
    canvas: HTMLCanvasElement,
    width: number,
    height: number,
    preferDisplayP3: boolean,
    initialFilmTomls: string[],
    wasmBaseUrl: string,
  ) {
    if (typeof canvas.transferControlToOffscreen !== 'function') {
      throw new Error('当前浏览器不支持 OffscreenCanvas');
    }
    const offscreen = canvas.transferControlToOffscreen();
    const worker = new Worker(new URL('./render.worker.ts', import.meta.url), { type: 'module' });
    this.worker = worker;

    worker.onmessage = (ev: MessageEvent) => {
      const msg = ev.data;
      if (msg.type === 'reply') {
        const p = this.pending.get(msg.id);
        if (!p) return;
        this.pending.delete(msg.id);
        if (msg.ok) p.resolve(msg.data);
        else p.reject(new Error(String(msg.error)));
      } else if (msg.type === 'histogram') {
        const hist = msg.data as HistogramData;
        this.lastHistogram = hist;
        for (const cb of this.histListeners) cb(hist);
      } else if (msg.type === 'frame') {
        for (const cb of this.frameListeners) cb(msg.metrics as RenderFrameMetrics);
      } else if (msg.type === 'thumbBatch') {
        const cb = this.thumbCallbacks.get(msg.reqId);
        if (cb) {
          cb(msg.frames as ThumbnailResult[]);
        }
      } else if (msg.type === 'thumbBatchRaw') {
        const cb = this.thumbCallbacks.get(msg.reqId);
        if (cb) {
          const indices = msg.indices as number[];
          const width = msg.width as number;
          const height = msg.height as number;
          const allBuf = msg.rgbaBuffer as ArrayBuffer;
          const frameBytes = width * height * 4;
          const frames: ThumbnailResult[] = indices.map((index, i) => ({
            index,
            width,
            height,
            rgba: new Uint8ClampedArray(allBuf, i * frameBytes, frameBytes),
          }));
          cb(frames);
        }
      } else if (msg.type === 'exportProgress') {
        const cb = this.exportCallbacks.get(msg.reqId);
        if (cb) {
          cb({ completedTiles: msg.completedTiles, totalTiles: msg.totalTiles });
        }
      } else if (msg.type === 'deviceLost') {
        if (!this.isDisposed) {
          const ev: DeviceLostEvent = {
            reason: String(msg.reason ?? 'unknown'),
            message: String(msg.message ?? ''),
          };
          for (const cb of this.deviceLostListeners) cb(ev);
        }
      } else if (msg.type === 'renderError') {
        console.error('[RenderWorker Error]', msg.error);
      }
    };

    worker.onerror = (ev: ErrorEvent) => {
      const err = new Error(ev.message || 'Render Worker 发生未捕获异常');
      for (const [, p] of this.pending) p.reject(err);
      this.pending.clear();
      if (!this.isDisposed) {
        const lostEv: DeviceLostEvent = {
          reason: 'worker-error',
          message: err.message,
        };
        for (const cb of this.deviceLostListeners) cb(lostEv);
      }
    };

    return this.call<{
      info: EngineInfo;
      paramSpecs: ParamSpecs;
      gallery: StockGallery;
      history: HistorySnapshot;
    }>(
      {
        type: 'init',
        canvas: offscreen,
        width,
        height,
        preferDisplayP3,
        initialFilmTomls,
        wasmBaseUrl,
      },
      [offscreen],
    );
  }

  addFilmStocks(filmTomls: string[]) {
    return this.call<{ count: number; gallery: StockGallery }>({
      type: 'addFilmStocks',
      filmTomls,
    });
  }

  isRawFile(headerBytes: Uint8Array, fileName: string) {
    const copy = headerBytes.slice().buffer;
    return this.call<boolean>({ type: 'isRawFile', header: copy, fileName }, [copy]);
  }

  resize(width: number, height: number) {
    this.worker?.postMessage({ type: 'resize', width, height });
  }

  openRegularPhoto(buffer: ArrayBuffer) {
    return this.call<PhotoMeta>({ type: 'openRegularPhoto', buffer }, [buffer]);
  }

  openEmbeddedPreview(buffer: ArrayBuffer) {
    return this.call<PhotoMeta | null>({ type: 'openEmbeddedPreview', buffer }, [buffer]);
  }

  openRawDecoded(
    pixelsBuffer: ArrayBuffer,
    metaJson: string,
    opts?: { deferRender?: boolean },
  ) {
    return this.call<PhotoMeta>(
      {
        type: 'openRawDecoded',
        pixelsBuffer,
        metaJson,
        deferRender: Boolean(opts?.deferRender),
      },
      [pixelsBuffer],
    );
  }

  rawBegin(metaJson: string) {
    return this.call<void>({ type: 'rawBegin', metaJson });
  }

  rawBlock(x: number, y: number, width: number, height: number, pixelsBuffer: ArrayBuffer) {
    return this.call<void>(
      { type: 'rawBlock', x, y, width, height, pixelsBuffer },
      [pixelsBuffer],
    );
  }

  rawCommit(recoveredPixels: number, opts?: { deferRender?: boolean }) {
    return this.call<PhotoMeta>({
      type: 'rawCommit',
      recoveredPixels,
      deferRender: Boolean(opts?.deferRender),
    });
  }

  rawAbort() {
    this.worker?.postMessage({ type: 'rawAbort' });
  }

  previewState(state: EditState) {
    this.worker?.postMessage({ type: 'previewState', state });
  }

  commitState(state: EditState) {
    return this.call<HistorySnapshot>({ type: 'commitState', state });
  }

  undo() {
    return this.call<HistorySnapshot>({ type: 'undo' });
  }

  redo() {
    return this.call<HistorySnapshot>({ type: 'redo' });
  }

  resetHistory(state: EditState, paperLocked: boolean) {
    return this.call<HistorySnapshot>({ type: 'resetHistory', state, paperLocked });
  }

  resetAll() {
    return this.call<HistorySnapshot>({ type: 'resetAll' });
  }

  setPaperLocked(locked: boolean) {
    this.worker?.postMessage({ type: 'setPaperLocked', locked });
  }

  getRecommendedPaper(stockId: string) {
    return this.call<string>({ type: 'getRecommendedPaper', stockId });
  }

  exportToml() {
    return this.call<string>({ type: 'exportToml' });
  }

  importToml(text: string) {
    return this.call<TomlLoadResult>({ type: 'importToml', text });
  }

  parseToml(text: string) {
    return this.call<TomlParseOutcome>({ type: 'parseToml', text });
  }

  stateToToml(state: EditState) {
    return this.call<string>({ type: 'stateToToml', state });
  }

  validateState(state: EditState) {
    return this.call<EditState>({ type: 'validateState', state });
  }

  stripStateForStyleCopy(state: EditState) {
    return this.call<EditState>({ type: 'stripStateForStyleCopy', state });
  }

  applyStyle(current: EditState, style: EditState) {
    return this.call<EditState>({ type: 'applyStyle', current, style });
  }

  setCropMode(active: boolean) {
    this.worker?.postMessage({ type: 'setCropMode', active });
  }

  setCropViewRect(rect: [number, number, number, number] | null) {
    this.worker?.postMessage({ type: 'setCropViewRect', rect });
  }

  cropInfo(sourceW: number, sourceH: number, comp: Composition) {
    return this.call<CropInfo>({ type: 'cropInfo', sourceW, sourceH, comp });
  }

  cropApplyDrag(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    handle: CropHandle,
    du: number,
    dv: number,
  ) {
    return this.call<CropOpResult>({
      type: 'cropApplyDrag',
      sourceW,
      sourceH,
      comp,
      handle,
      du,
      dv,
    });
  }

  cropApplyZoom(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    factor: number,
    anchorX: number,
    anchorY: number,
  ) {
    return this.call<CropOpResult>({
      type: 'cropApplyZoom',
      sourceW,
      sourceH,
      comp,
      factor,
      anchorX,
      anchorY,
    });
  }

  cropSetAspect(sourceW: number, sourceH: number, comp: Composition, preset: AspectPresetId) {
    return this.call<CropOpResult>({ type: 'cropSetAspect', sourceW, sourceH, comp, preset });
  }

  cropSetOrientation(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    wantLandscape: boolean,
  ) {
    return this.call<CropOpResult>({
      type: 'cropSetOrientation',
      sourceW,
      sourceH,
      comp,
      wantLandscape,
    });
  }

  cropRotate(sourceW: number, sourceH: number, comp: Composition, clockwise: boolean) {
    return this.call<CropOpResult>({ type: 'cropRotate', sourceW, sourceH, comp, clockwise });
  }

  cropToggleMirror(sourceW: number, sourceH: number, comp: Composition) {
    return this.call<CropOpResult>({ type: 'cropToggleMirror', sourceW, sourceH, comp });
  }

  effectiveCanvasSize(sourceW: number, sourceH: number, state: EditState) {
    return this.call<EffectiveCanvasSize>({ type: 'effectiveCanvasSize', sourceW, sourceH, state });
  }

  setStageBackdrop(r: number, g: number, b: number, fitPadding: number) {
    this.worker?.postMessage({ type: 'setStageBackdrop', r, g, b, fitPadding });
  }

  setViewport(
    zoomMode: ZoomMode,
    scale: number,
    panX: number,
    panY: number,
    compareOriginal: boolean,
    phase: RenderPhase,
  ) {
    this.worker?.postMessage({
      type: 'setViewport',
      zoomMode,
      scale,
      panX,
      panY,
      compareOriginal,
      phase,
    });
  }

  requestRender(phase: RenderPhase) {
    this.worker?.postMessage({ type: 'requestRender', phase });
  }

  computeAutoExposure() {
    return this.call<number>({ type: 'autoExposure' });
  }

  async renderThumbnails(
    maxSide: number,
    paperLocked: boolean,
    onBatch: (frames: ThumbnailResult[]) => void,
    priorityIndices?: number[],
  ): Promise<void> {
    const reqId = this.nextId++;
    this.thumbCallbacks.set(reqId, onBatch);
    try {
      await this.call(
        { type: 'renderThumbnails', maxSide, paperLocked, priorityIndices },
        undefined,
        reqId,
      );
    } finally {
      this.thumbCallbacks.delete(reqId);
    }
  }

  cancelThumbnails() {
    this.worker?.postMessage({ type: 'cancelThumbnails' });
  }

  async exportPhoto(
    format: ExportFormat,
    space: ExportSpace,
    jpegQuality: number,
    tileSize: number,
    onProgress: (p: ExportProgress) => void,
  ): Promise<Uint8Array | null> {
    const reqId = this.nextId++;
    this.exportCallbacks.set(reqId, onProgress);
    try {
      const res = await this.call<{ cancelled: boolean; buffer?: ArrayBuffer }>(
        { type: 'exportPhoto', format, space, jpegQuality, tileSize },
        undefined,
        reqId,
      );
      if (res.cancelled || !res.buffer) return null;
      return new Uint8Array(res.buffer);
    } finally {
      this.exportCallbacks.delete(reqId);
    }
  }

  cancelExport() {
    this.worker?.postMessage({ type: 'cancelExport' });
  }

  releaseCaches() {
    this.worker?.postMessage({ type: 'releaseCaches' });
  }

  trimCaches() {
    this.worker?.postMessage({ type: 'trimCaches' });
  }

  onHistogram(cb: (hist: HistogramData) => void): () => void {
    this.histListeners.add(cb);
    if (this.lastHistogram) {
      cb(this.lastHistogram);
    }
    return () => this.histListeners.delete(cb);
  }

  onFrame(cb: (metrics: RenderFrameMetrics) => void): () => void {
    this.frameListeners.add(cb);
    return () => this.frameListeners.delete(cb);
  }

  onDeviceLost(cb: (ev: DeviceLostEvent) => void): () => void {
    this.deviceLostListeners.add(cb);
    return () => this.deviceLostListeners.delete(cb);
  }

  dispose() {
    this.isDisposed = true;
    this.worker?.postMessage({ type: 'dispose' });
    this.worker?.terminate();
    this.worker = null;
  }
}

export class KomoEngine {
  readonly transport: RenderTransport;
  readonly rawManager: RawDecodePool;
  readonly wasmBaseUrl: string;

  info!: EngineInfo;
  paramSpecs!: ParamSpecs;
  gallery!: StockGallery;
  history!: HistorySnapshot;
  manifest!: FilmManifest;

  private loadedFilmIds = new Set<string>();
  private openGeneration = 0;
  private visibilityHandler: (() => void) | null = null;

  private constructor(transport: RenderTransport, wasmBaseUrl: string) {
    this.transport = transport;
    this.wasmBaseUrl = wasmBaseUrl;
    this.rawManager = new RawDecodePool(wasmBaseUrl);
  }

  /**
   * 创建并初始化 KomoEngine：
   * - 优先启动 Dedicated RenderWorker + OffscreenCanvas；
   * - 若失败自动以克隆新画布回退至主线程同一份 komo-web-render.wasm；
   * - 首屏仅拉取默认胶片对（Portra 400 + Portra Endura），其余 27 款可按需动态注入。
   */
  static async create(
    canvasContainer: HTMLElement,
    width: number,
    height: number,
  ): Promise<{ engine: KomoEngine; canvas: HTMLCanvasElement }> {
    if (!('gpu' in navigator)) {
      throw new Error('当前浏览器未开启或不支持 WebGPU');
    }
    // 始终使用根绝对基址（`/`），确保 `/zh/` 等多级路径下加载 `/wasm/...` 与 `/films/...` 绝不 404（W4）
    const normalizedBase = (import.meta.env.BASE_URL || '/').startsWith('/')
      ? import.meta.env.BASE_URL || '/'
      : '/';
    const baseUrl = new URL(normalizedBase, window.location.origin).href;
    const manifestResp = await fetch(`${baseUrl}films/manifest.json`);
    if (!manifestResp.ok) {
      throw new Error(`加载胶片清单失败：HTTP ${manifestResp.status}`);
    }
    const manifest = (await manifestResp.json()) as FilmManifest;

    // 首次启动仅加载默认对（2 份小 TOML，加速首屏），其余按需动态注入
    const initialIds = manifest.defaultPair;
    const initialEntries = manifest.stocks.filter((s) => initialIds.includes(s.id));
    const initialTomls = await Promise.all(
      initialEntries.map(async (entry) => {
        const r = await fetch(`${baseUrl}films/${entry.file}`);
        if (!r.ok) throw new Error(`拉取胶片包 ${entry.file} 失败：HTTP ${r.status}`);
        return r.text();
      }),
    );

    const preferP3 = window.matchMedia('(color-gamut: p3)').matches;

    const makeCanvas = () => {
      canvasContainer.innerHTML = '';
      const c = document.createElement('canvas');
      c.width = Math.max(1, width);
      c.height = Math.max(1, height);
      c.style.width = '100%';
      c.style.height = '100%';
      c.style.display = 'block';
      canvasContainer.appendChild(c);
      return c;
    };

    let canvas = makeCanvas();
    let transport: RenderTransport = new WorkerRenderTransport();
    let initRes: Awaited<ReturnType<RenderTransport['init']>>;

    try {
      initRes = await transport.init(canvas, width, height, preferP3, initialTomls, baseUrl);
    } catch (workerErr) {
      console.warn('[Komo] OffscreenCanvas Worker 初始化失败，自动回退主线程：', workerErr);
      transport.dispose();
      // transferControlToOffscreen 后的画布不可复用，创建新画布走主线程回退
      canvas = makeCanvas();
      transport = new MainThreadRenderTransport();
      initRes = await transport.init(canvas, width, height, preferP3, initialTomls, baseUrl);
    }

    const eng = new KomoEngine(transport, baseUrl);
    eng.info = initRes.info;
    eng.paramSpecs = initRes.paramSpecs;
    eng.gallery = initRes.gallery;
    eng.history = initRes.history;
    eng.manifest = manifest;
    for (const entry of initialEntries) {
      eng.loadedFilmIds.add(entry.id);
    }

    eng.visibilityHandler = () => {
      if (document.visibilityState === 'hidden') {
        // 仅释放 GPU 临时显存（保留已建 CPU LUT 缓存避免切回重算），且只回收空闲 RAW Worker
        eng.transport.releaseCaches();
        if (eng.rawManager.getStatus().state === 'idle') {
          eng.rawManager.terminateNow('tab-hidden');
        }
      }
    };
    document.addEventListener('visibilitychange', eng.visibilityHandler);

    return { engine: eng, canvas };
  }

  /** 按需动态拉取并注入指定胶片包（跳过已加载项，保留已有 3D LUT）。 */
  async ensureStocksLoaded(ids: string[]): Promise<StockGallery> {
    const missing = ids.filter(
      (id) => !this.loadedFilmIds.has(id) && !id.startsWith('direct-scan-'),
    );
    if (missing.length === 0) return this.gallery;

    const entries = this.manifest.stocks.filter((s) => missing.includes(s.id));
    if (entries.length === 0) return this.gallery;

    const tomls = await Promise.all(
      entries.map(async (entry) => {
        const r = await fetch(`${this.wasmBaseUrl}films/${entry.file}`);
        if (!r.ok) throw new Error(`拉取胶片包 ${entry.file} 失败：HTTP ${r.status}`);
        return r.text();
      }),
    );
    const res = await this.transport.addFilmStocks(tomls);
    for (const entry of entries) this.loadedFilmIds.add(entry.id);
    this.gallery = res.gallery;
    this.info = { ...this.info, loadedStockCount: res.count };
    return this.gallery;
  }

  /** 一次性注入全部 29 款第 4 版胶片包（例如展开完整胶片目录时）。 */
  async loadAllStocks(): Promise<StockGallery> {
    return this.ensureStocksLoaded(this.manifest.stocks.map((s) => s.id));
  }

  getLoadedStockCount(): number {
    return this.loadedFilmIds.size;
  }

  /**
   * 统一文件打开入口：
   * - 常规图（JPEG/PNG/8&16 位 TIFF）：只经 RenderWorker 解码，浏览器零下载 komo-web-raw.wasm；
   * - RAW/DNG：先 < 50 ms 秒提内嵌预览上屏并回调 `onEmbeddedPreview`，随后懒加载 RawWorker 解码、
   *   零拷贝移交 16 位像素无缝切换真 RAW，切新图自动 terminate() 取消旧任务。
   */
  async openFile(
    file: File,
    opts?: {
      autoExpose?: boolean;
      deferRawRender?: boolean;
      onEmbeddedPreview?: (meta: PhotoMeta, elapsedMs: number) => void;
      onLog?: (line: string) => void;
    },
  ): Promise<OpenFileOutcome> {
    const gen = ++this.openGeneration;
    this.transport.cancelThumbnails();
    // 若上一张 RAW 仍在解码中，切新图瞬间直接 terminate() 秒杀旧任务并立即归还内存。
    if (this.rawManager.getStatus().state === 'decoding') {
      this.rawManager.terminateNow('cancel-in-flight');
      opts?.onLog?.('检测到解码中切图：已立即 terminate() 旧 RAW Worker 取消并回收内存');
    }

    // 仅读前 64 KiB 识别 RAW/DNG，避免先阻塞等待整份 60–120 MiB 读盘完毕
    const headLen = Math.min(file.size, 65_536);
    const headBuf = await file.slice(0, headLen).arrayBuffer();
    if (gen !== this.openGeneration) {
      return {
        fileName: file.name,
        isRaw: false,
        embeddedPreviewMs: null,
        rawDecodeMs: null,
        meta: {} as PhotoMeta,
        autoExposureEv: null,
        cancelled: true,
      };
    }

    const headSlice = new Uint8Array(headBuf);
    const isRaw = await this.transport.isRawFile(headSlice, file.name);
    if (gen !== this.openGeneration) {
      return {
        fileName: file.name,
        isRaw,
        embeddedPreviewMs: null,
        rawDecodeMs: null,
        meta: {} as PhotoMeta,
        autoExposureEv: null,
        cancelled: true,
      };
    }

    if (!isRaw) {
      // 切到常规图时顺手回收任何挂起的 RAW Worker
      this.rawManager.terminateNow('open-regular');
      opts?.onLog?.(`常规图直走 RenderWorker（零下载 komo-web-raw.wasm）：${file.name}`);
      const buffer = await file.arrayBuffer();
      if (gen !== this.openGeneration) {
        return {
          fileName: file.name,
          isRaw: false,
          embeddedPreviewMs: null,
          rawDecodeMs: null,
          meta: {} as PhotoMeta,
          autoExposureEv: null,
          cancelled: true,
        };
      }
      const meta = await this.transport.openRegularPhoto(buffer);
      let autoExposureEv: number | null = null;
      if (opts?.autoExpose && gen === this.openGeneration) {
        autoExposureEv = await this.transport.computeAutoExposure();
      }
      return {
        fileName: file.name,
        isRaw: false,
        embeddedPreviewMs: null,
        rawDecodeMs: null,
        meta,
        autoExposureEv,
      };
    }

    // RAW：立即编译 RAW WASM 并预热带 Worker，与读整份文件、内嵌预览并行（D-42 补充三）
    this.rawManager.prewarm();

    // RAW 路径：并行读取前 12 MiB 供 RenderWorker 秒提内嵌预览（零复制整份 120 MiB 文件、控制 Render Worker 堆峰值）
    // 与完整文件字节流移交 RawWorker 解码。
    const EMBEDDED_SLICE_LIMIT = 12 * 1024 * 1024;
    let embeddedPreviewMs: number | null = null;
    const tEmb0 = performance.now();
    const fullBufPromise = file.arrayBuffer();
    const embPromise = file
      .slice(0, Math.min(file.size, EMBEDDED_SLICE_LIMIT))
      .arrayBuffer()
      .then((previewSlice) => {
        if (gen !== this.openGeneration) return null;
        return this.transport.openEmbeddedPreview(previewSlice);
      })
      .then((embMeta) => {
        if (embMeta && gen === this.openGeneration) {
          embeddedPreviewMs = performance.now() - tEmb0;
          opts?.onEmbeddedPreview?.(embMeta, embeddedPreviewMs);
          opts?.onLog?.(
            `内嵌预览先显：${embMeta.width}×${embMeta.height}，耗时 ${embeddedPreviewMs.toFixed(1)} ms`,
          );
        }
      })
      .catch(() => {});

    const buffer = await fullBufPromise;
    if (gen !== this.openGeneration) {
      return {
        fileName: file.name,
        isRaw: true,
        embeddedPreviewMs,
        rawDecodeMs: null,
        meta: {} as PhotoMeta,
        autoExposureEv: null,
        cancelled: true,
      };
    }

    opts?.onLog?.(`触发按需 RAW Worker 解码：${file.name}（${(file.size / 1048576).toFixed(1)} MiB）`);
    // 分带路径的各块直接写进 Render Worker 的待提交纹理；切图后旧任务的块一律不再转发
    const stale = () => gen !== this.openGeneration;
    const sink: RawBlockSink = {
      begin: (metaJson) =>
        stale() ? Promise.reject(new RawCancelledError()) : this.transport.rawBegin(metaJson),
      block: (x, y, w, h, pixels) =>
        stale()
          ? Promise.reject(new RawCancelledError())
          : this.transport.rawBlock(x, y, w, h, pixels),
      abort: () => {
        if (!stale()) this.transport.rawAbort();
      },
    };
    const tDecode0 = performance.now();
    let rawOut;
    try {
      rawOut = await this.rawManager.decode(
        buffer,
        file.name,
        this.info.maxTextureDimension2d,
        sink,
        () => file.arrayBuffer(),
      );
    } catch (err) {
      if (err instanceof RawCancelledError || gen !== this.openGeneration) {
        return {
          fileName: file.name,
          isRaw: true,
          embeddedPreviewMs,
          rawDecodeMs: null,
          meta: {} as PhotoMeta,
          autoExposureEv: null,
          cancelled: true,
        };
      }
      throw err;
    }

    await embPromise;
    if (gen !== this.openGeneration) {
      return {
        fileName: file.name,
        isRaw: true,
        embeddedPreviewMs,
        rawDecodeMs: rawOut.decodeMs,
        meta: {} as PhotoMeta,
        autoExposureEv: null,
        cancelled: true,
      };
    }

    // 内嵌预览之后再安装真 RAW（Render Worker 按消息顺序处理）
    const meta =
      rawOut.kind === 'banded'
        ? await this.transport.rawCommit(rawOut.recoveredPixels, {
            deferRender: opts?.deferRawRender,
          })
        : await this.transport.openRawDecoded(rawOut.pixelsBuffer, rawOut.metaJson, {
            deferRender: opts?.deferRawRender,
          });
    // 从 RAW 解码开始到 GPU 纹理就绪（D-42 补充三的闸门口径）
    const textureReadyMs = performance.now() - tDecode0;
    if (rawOut.kind === 'banded') {
      const p = rawOut.phases;
      opts?.onLog?.(
        `RAW 分带解码：${rawOut.width}×${rawOut.height}，${rawOut.bands} 带，解码到纹理就绪 ${textureReadyMs.toFixed(0)} ms（解包 ${p.prepare.toFixed(0)}、切带 ${p.split.toFixed(0)}、直方图 ${p.histograms.toFixed(0)}、二阶矩 ${p.moments.toFixed(0)}、全部块 ${p.blocks.toFixed(0)} ms），恢复 ${rawOut.recoveredPixels} 个像素`,
      );
    } else {
      opts?.onLog?.(
        `RAW 单 Worker 解码（${rawOut.reason}）：${rawOut.width}×${rawOut.height}，WASM 加载 ${rawOut.wasmLoadMs.toFixed(1)} ms，解码到纹理就绪 ${textureReadyMs.toFixed(0)} ms`,
      );
    }
    let autoExposureEv: number | null = null;
    if (opts?.autoExpose && gen === this.openGeneration) {
      autoExposureEv = await this.transport.computeAutoExposure();
    }
    return {
      fileName: file.name,
      isRaw: true,
      embeddedPreviewMs,
      rawDecodeMs: textureReadyMs,
      meta,
      autoExposureEv,
    };
  }

  onRawWorkerStatus(cb: (s: RawWorkerStatus) => void): () => void {
    return this.rawManager.subscribe(cb);
  }

  dispose() {
    if (this.visibilityHandler) {
      document.removeEventListener('visibilitychange', this.visibilityHandler);
    }
    this.rawManager.terminateNow('dispose');
    this.transport.dispose();
  }
}
