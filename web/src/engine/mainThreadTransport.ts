/**
 * 主线程渲染传输层回退实现（D-42）：
 * 当浏览器不支持 Dedicated Worker 内 OffscreenCanvas WebGPU 时，无缝以同一份
 * komo-web-render.wasm + HtmlCanvasElement 运行，缩略图同样逐张出图、给主图让路。
 */

import { RAW_DENOISER_WARM_DELAY_MS, thumbnailsMustWait } from './types';
import { renderWasmUrls } from './wasmUrls';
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
  HistogramData,
  HistorySnapshot,
  ParamSpecs,
  PhotoMeta,
  RenderFrameMetrics,
  RenderPhase,
  RenderTransport,
  StockGallery,
  ThumbnailResult,
  TomlLoadResult,
  TomlParseOutcome,
  ZoomMode,
} from './types';

interface ThumbPlan {
  width: number;
  height: number;
  items: Array<{ index: number }>;
}

function yieldToEventLoop(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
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

/* eslint-disable @typescript-eslint/no-explicit-any */
export class MainThreadRenderTransport implements RenderTransport {
  readonly mode = 'main-thread' as const;

  private wasmMod: any = null;
  private engine: any = null;
  private zoomMode: ZoomMode = 'fit';
  private viewScale = 1;
  private stageBackdrop: [number, number, number, number] | null = null;
  private panX = 0;
  private panY = 0;
  private compareOriginal = false;
  private cropMode = false;
  private cropViewRect: [number, number, number, number] | null = null;
  private pendingPhase: RenderPhase | null = null;
  private rafScheduled = false;
  /** 最近一次拖动帧的请求时刻；松手补全时清掉。拖动期间缩略图整批暂停，见 `thumbnailsMustWait`。 */
  private lastInteractiveTs = Number.NEGATIVE_INFINITY;
  private histogramInFlight = false;
  private activeThumbRunId = 0;
  private thumbChain: Promise<void> = Promise.resolve();
  private activeExportRunId = 0;
  private activeExportCancelled = false;

  private histListeners = new Set<(h: HistogramData) => void>();
  private lastHistogram: HistogramData | null = null;
  private frameListeners = new Set<(m: RenderFrameMetrics) => void>();
  private deviceLostListeners = new Set<(ev: DeviceLostEvent) => void>();
  private isDisposing = false;

  async init(
    canvas: HTMLCanvasElement,
    width: number,
    height: number,
    preferDisplayP3: boolean,
    initialFilmTomls: string[],
    wasmBaseUrl: string,
  ) {
    const urls = renderWasmUrls(wasmBaseUrl);
    const mod = await import(/* @vite-ignore */ urls.js);
    await mod.default(urls.wasm);
    this.wasmMod = mod;
    canvas.width = Math.max(1, width);
    canvas.height = Math.max(1, height);
    this.engine = await mod.WebEngine.create_canvas(
      canvas,
      width,
      height,
      preferDisplayP3,
      initialFilmTomls,
    );
    if (this.stageBackdrop) this.engine.set_stage_backdrop(...this.stageBackdrop);
    this.isDisposing = false;
    const lostMonitor = this.engine.take_device_lost_monitor?.();
    if (lostMonitor) {
      void lostMonitor
        .wait()
        .then((json: string) => {
          if (this.isDisposing) return;
          try {
            const parsed = JSON.parse(json) as { reason?: string; message?: string };
            if (parsed.reason === 'disposed') return;
            const ev: DeviceLostEvent = {
              reason: parsed.reason ?? 'unknown',
              message: parsed.message ?? '',
            };
            for (const cb of this.deviceLostListeners) cb(ev);
          } catch {
            for (const cb of this.deviceLostListeners) cb({ reason: 'unknown', message: '' });
          }
        })
        .catch(() => {});
    }
    const info: EngineInfo = {
      ...JSON.parse(this.engine.engine_info_json()),
      backendMode: 'main-thread',
    };
    const paramSpecs: ParamSpecs = JSON.parse(mod.param_specs_json());
    const gallery: StockGallery = JSON.parse(this.engine.get_stock_gallery_json());
    const history: HistorySnapshot = JSON.parse(this.engine.get_history_snapshot_json());
    return { info, paramSpecs, gallery, history };
  }

  async addFilmStocks(filmTomls: string[]) {
    const count = this.engine.add_film_stocks(filmTomls) as number;
    const gallery: StockGallery = JSON.parse(this.engine.get_stock_gallery_json());
    return { count, gallery };
  }

  async isRawFile(headerBytes: Uint8Array, fileName: string) {
    return Boolean(this.wasmMod.is_raw_file(headerBytes, fileName));
  }

  resize(width: number, height: number) {
    if (!this.engine) return;
    this.engine.resize(width, height);
    this.requestRender('settled');
  }

  async openRegularPhoto(buffer: ArrayBuffer): Promise<PhotoMeta> {
    const meta = JSON.parse(this.engine.open_regular_photo(new Uint8Array(buffer)));
    this.requestRender('settled');
    return meta;
  }

  async openEmbeddedPreview(buffer: ArrayBuffer): Promise<PhotoMeta | null> {
    const json = this.engine.open_embedded_preview(new Uint8Array(buffer));
    setTimeout(() => this.engine?.warm_raw_denoiser(), RAW_DENOISER_WARM_DELAY_MS);
    if (!json) return null;
    this.requestRender('settled');
    return JSON.parse(json);
  }

  async openRawDecoded(
    pixelsBuffer: ArrayBuffer,
    metaJson: string,
    opts?: { deferRender?: boolean },
  ): Promise<PhotoMeta> {
    const meta = JSON.parse(this.engine.open_raw_decoded(new Uint8Array(pixelsBuffer), metaJson));
    if (!opts?.deferRender) {
      this.requestRender('settled');
    }
    return meta;
  }

  async rawBegin(metaJson: string): Promise<void> {
    this.engine.begin_raw_photo(metaJson);
  }

  async rawBlock(
    x: number,
    y: number,
    width: number,
    height: number,
    pixelsBuffer: ArrayBuffer,
  ): Promise<void> {
    this.engine.upload_raw_block(x, y, width, height, new Uint8Array(pixelsBuffer));
  }

  async rawCommit(recoveredPixels: number, opts?: { deferRender?: boolean }): Promise<PhotoMeta> {
    const meta = JSON.parse(this.engine.commit_raw_photo(recoveredPixels));
    if (!opts?.deferRender) {
      this.requestRender('settled');
    }
    return meta;
  }

  rawAbort() {
    this.engine?.abort_raw_photo();
  }

  previewState(state: EditState) {
    if (!this.engine) return;
    this.engine.preview_state_json(JSON.stringify(state));
    this.requestRender('interactive');
  }

  async commitState(state: EditState): Promise<HistorySnapshot> {
    const snap = JSON.parse(this.engine.commit_state_json(JSON.stringify(state)));
    this.requestRender('settled');
    return snap;
  }

  async undo(): Promise<HistorySnapshot> {
    const snap = JSON.parse(this.engine.undo());
    this.requestRender('settled');
    return snap;
  }

  async redo(): Promise<HistorySnapshot> {
    const snap = JSON.parse(this.engine.redo());
    this.requestRender('settled');
    return snap;
  }

  async resetHistory(state: EditState, paperLocked: boolean): Promise<HistorySnapshot> {
    const snap = JSON.parse(this.engine.reset_history(JSON.stringify(state), paperLocked));
    this.requestRender('settled');
    return snap;
  }

  async resetAll(): Promise<HistorySnapshot> {
    const snap = JSON.parse(this.engine.reset_all());
    this.requestRender('settled');
    return snap;
  }

  setPaperLocked(locked: boolean) {
    this.engine?.set_paper_locked(locked);
  }

  async getRecommendedPaper(stockId: string): Promise<string> {
    return this.engine.get_recommended_paper(stockId);
  }

  async exportToml(): Promise<string> {
    return this.engine.export_toml();
  }

  async importToml(text: string): Promise<TomlLoadResult> {
    const res = JSON.parse(this.engine.import_toml(text));
    this.requestRender('settled');
    return res;
  }

  async parseToml(text: string): Promise<TomlParseOutcome> {
    return JSON.parse(this.wasmMod.parse_toml_json(text));
  }

  async stateToToml(state: EditState): Promise<string> {
    return this.wasmMod.state_to_toml(JSON.stringify(state));
  }

  async validateState(state: EditState): Promise<EditState> {
    return JSON.parse(this.wasmMod.validate_state_json(JSON.stringify(state)));
  }

  async stripStateForStyleCopy(state: EditState): Promise<EditState> {
    return JSON.parse(this.wasmMod.strip_state_for_style_copy_json(JSON.stringify(state)));
  }

  async applyStyle(current: EditState, style: EditState): Promise<EditState> {
    return JSON.parse(this.wasmMod.apply_style_json(JSON.stringify(current), JSON.stringify(style)));
  }

  setCropMode(active: boolean) {
    this.cropMode = active;
    if (!active) this.cropViewRect = null;
    if (active) this.compareOriginal = false;
    this.requestRender('settled');
  }

  setCropViewRect(rect: [number, number, number, number] | null) {
    this.cropViewRect = rect;
    if (this.cropMode) {
      this.requestRender('interactive');
    }
  }

  async cropInfo(sourceW: number, sourceH: number, comp: Composition): Promise<CropInfo> {
    return JSON.parse(this.wasmMod.crop_info_json(sourceW, sourceH, JSON.stringify(comp)));
  }

  async cropApplyDrag(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    handle: CropHandle,
    du: number,
    dv: number,
  ): Promise<CropOpResult> {
    return JSON.parse(
      this.wasmMod.crop_apply_drag_json(sourceW, sourceH, JSON.stringify(comp), handle, du, dv),
    );
  }

  async cropApplyZoom(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    factor: number,
    anchorX: number,
    anchorY: number,
  ): Promise<CropOpResult> {
    return JSON.parse(
      this.wasmMod.crop_apply_zoom_json(
        sourceW,
        sourceH,
        JSON.stringify(comp),
        factor,
        anchorX,
        anchorY,
      ),
    );
  }

  async cropSetAspect(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    preset: AspectPresetId,
  ): Promise<CropOpResult> {
    return JSON.parse(
      this.wasmMod.crop_set_aspect_json(sourceW, sourceH, JSON.stringify(comp), preset),
    );
  }

  async cropSetOrientation(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    wantLandscape: boolean,
  ): Promise<CropOpResult> {
    return JSON.parse(
      this.wasmMod.crop_set_orientation_json(
        sourceW,
        sourceH,
        JSON.stringify(comp),
        wantLandscape,
      ),
    );
  }

  async cropRotate(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    clockwise: boolean,
  ): Promise<CropOpResult> {
    return JSON.parse(
      this.wasmMod.crop_rotate_json(sourceW, sourceH, JSON.stringify(comp), clockwise),
    );
  }

  async cropToggleMirror(
    sourceW: number,
    sourceH: number,
    comp: Composition,
  ): Promise<CropOpResult> {
    return JSON.parse(
      this.wasmMod.crop_toggle_mirror_json(sourceW, sourceH, JSON.stringify(comp)),
    );
  }

  async effectiveCanvasSize(
    sourceW: number,
    sourceH: number,
    state: EditState,
  ): Promise<EffectiveCanvasSize> {
    return JSON.parse(
      this.wasmMod.effective_canvas_size_json(sourceW, sourceH, JSON.stringify(state)),
    );
  }

  setStageBackdrop(r: number, g: number, b: number, fitPadding: number) {
    this.stageBackdrop = [r, g, b, fitPadding];
    if (!this.engine) return;
    this.engine.set_stage_backdrop(r, g, b, fitPadding);
    this.requestRender('settled');
  }

  setViewport(
    zoomMode: ZoomMode,
    scale: number,
    panX: number,
    panY: number,
    compareOriginal: boolean,
    phase: RenderPhase,
  ) {
    this.zoomMode = zoomMode;
    this.viewScale = scale;
    this.panX = panX;
    this.panY = panY;
    this.compareOriginal = compareOriginal;
    this.requestRender(phase);
  }

  private executeRenderFrame(runPhase: RenderPhase) {
    if (!this.engine) return;
    const vr = this.cropViewRect;
    const metrics: RenderFrameMetrics = JSON.parse(
      this.cropMode
        ? this.engine.render_crop_frame(
            runPhase,
            vr ? vr[0] : Number.NaN,
            vr ? vr[1] : Number.NaN,
            vr ? vr[2] : Number.NaN,
            vr ? vr[3] : Number.NaN,
          )
        : this.engine.render_frame(
            runPhase,
            this.zoomMode,
            this.viewScale,
            this.panX,
            this.panY,
            this.compareOriginal,
          ),
    );
    for (const cb of this.frameListeners) cb(metrics);
    if (metrics.fading) this.scheduleFade();
    if (metrics.hasHistogram) this.readHistogram();
  }

  /** 异步读回一份直方图；读的时候又有新帧统计好了，读完接着取（与 Render Worker 同一套）。 */
  private readHistogram() {
    if (this.histogramInFlight) return;
    const rb = this.engine?.take_histogram_readback();
    if (!rb) return;
    this.histogramInFlight = true;
    rb.read_json()
      .then((hj: string) => {
        const hist: HistogramData = JSON.parse(hj);
        this.lastHistogram = hist;
        for (const cb of this.histListeners) cb(hist);
      })
      .catch(() => {})
      .finally(() => {
        this.histogramInFlight = false;
        this.readHistogram();
      });
  }

  private fadeRafScheduled = false;
  private lastRenderFrameTs = -1;

  /** 换图淡入（与 Render Worker 同一套）：没有正式渲染的帧只调 `present_fade` 重画 Blit。 */
  private scheduleFade() {
    if (this.fadeRafScheduled) return;
    this.fadeRafScheduled = true;
    requestAnimationFrame((ts) => {
      this.fadeRafScheduled = false;
      if (!this.engine) return;
      if (this.rafScheduled || ts === this.lastRenderFrameTs) {
        this.scheduleFade();
        return;
      }
      try {
        if (this.engine.present_fade()) this.scheduleFade();
      } catch {
        // 淡入只是过渡效果，出错就停在新画面
      }
    });
  }

  requestRender(phase: RenderPhase) {
    this.lastInteractiveTs = phase === 'interactive' ? performance.now() : Number.NEGATIVE_INFINITY;
    if (this.pendingPhase === null || phase === 'settled') {
      this.pendingPhase = phase;
    }
    if (this.rafScheduled) return;
    this.rafScheduled = true;
    requestAnimationFrame((ts) => {
      this.rafScheduled = false;
      this.lastRenderFrameTs = ts;
      const runPhase = this.pendingPhase;
      this.pendingPhase = null;
      if (!this.engine || !runPhase) return;
      this.executeRenderFrame(runPhase);
    });
  }

  async computeAutoExposure(): Promise<number> {
    const task = this.engine.create_auto_exposure_task();
    return task.run();
  }

  async renderThumbnails(
    maxSide: number,
    paperLocked: boolean,
    onBatch: (frames: ThumbnailResult[]) => void,
    priorityIndices?: number[],
  ): Promise<void> {
    const runId = ++this.activeThumbRunId;
    const job = this.thumbChain
      .catch(() => {})
      .then(async () => {
        if (runId !== this.activeThumbRunId || !this.engine) return;
        const eng = this.engine;
        const plan = JSON.parse(eng.prepare_thumbnails(maxSide, paperLocked)) as ThumbPlan;
        const queue = buildOrderedIndices(plan, priorityIndices);
        let cursor = 0;

        while (cursor < queue.length && runId === this.activeThumbRunId && this.engine === eng) {
          if (
            thumbnailsMustWait(
              this.pendingPhase !== null || this.rafScheduled,
              this.lastInteractiveTs,
            )
          ) {
            await yieldToEventLoop();
            continue;
          }

          // 逐张提交：遇到要冷建查找表的槽位也只占一张的时间，随后立即让路
          const idx = queue[cursor++];
          const readback = eng.render_thumbnail_batch(new Uint32Array([idx]));
          if (!readback) continue;

          const result = await readback.read_all();
          if (runId !== this.activeThumbRunId || this.engine !== eng) {
            result.free();
            break;
          }
          const indices = JSON.parse(result.indices_json()) as number[];
          const width = result.width as number;
          const height = result.height as number;
          const rgbaAll = result.take_rgba() as Uint8Array;
          result.free();

          const frameBytes = width * height * 4;
          const frames: ThumbnailResult[] = indices.map((index, i) => ({
            index,
            width,
            height,
            rgba: new Uint8ClampedArray(
              rgbaAll.buffer.slice(
                rgbaAll.byteOffset + i * frameBytes,
                rgbaAll.byteOffset + (i + 1) * frameBytes,
              ),
            ),
          }));
          onBatch(frames);
          await yieldToEventLoop();
        }
      });
    this.thumbChain = job;
    return job;
  }

  cancelThumbnails() {
    this.activeThumbRunId++;
  }

  async exportPhoto(
    format: ExportFormat,
    space: ExportSpace,
    jpegQuality: number,
    tileSize: number,
    onProgress: (p: ExportProgress) => void,
  ): Promise<Uint8Array | null> {
    const runId = ++this.activeExportRunId;
    this.activeExportCancelled = false;
    const task = this.engine.create_export_task(format, space, jpegQuality, tileSize);
    const totalTiles = task.total_tiles as number;
    try {
      let more = true;
      while (more && !this.activeExportCancelled && runId === this.activeExportRunId) {
        more = await task.step_tile();
        if (this.activeExportCancelled || runId !== this.activeExportRunId) break;
        onProgress({ completedTiles: task.completed_tiles, totalTiles });
      }
      if (this.activeExportCancelled || runId !== this.activeExportRunId) return null;
      return task.finish_bytes() as Uint8Array;
    } finally {
      task.free();
    }
  }

  cancelExport() {
    this.activeExportCancelled = true;
    this.activeExportRunId++;
  }

  releaseCaches() {
    this.engine?.release_caches();
  }

  trimCaches() {
    this.engine?.trim_caches();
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
    this.isDisposing = true;
    this.activeThumbRunId++;
    this.activeExportCancelled = true;
    this.activeExportRunId++;
    this.engine?.free();
    this.engine = null;
  }
}
