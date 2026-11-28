/**
 * 主线程渲染传输层回退实现（D-42）：
 * 当浏览器不支持 Dedicated Worker 内 OffscreenCanvas WebGPU 时，无缝以同一份
 * spektrum-web-render.wasm + HtmlCanvasElement 运行，对上层暴露完全一致的 RenderTransport 接口。
 */

import type {
  DeviceLostEvent,
  EditState,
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

/* eslint-disable @typescript-eslint/no-explicit-any */
export class MainThreadRenderTransport implements RenderTransport {
  readonly mode = 'main-thread' as const;

  private wasmMod: any = null;
  private engine: any = null;
  private zoomMode: ZoomMode = 'fit';
  private panX = 0;
  private panY = 0;
  private compareOriginal = false;
  private pendingPhase: RenderPhase | null = null;
  private rafScheduled = false;
  private histogramInFlight = false;
  private activeThumbRunId = 0;
  private thumbChain: Promise<void> = Promise.resolve();
  private activeExportRunId = 0;
  private activeExportCancelled = false;

  private histListeners = new Set<(h: HistogramData) => void>();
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
    const base = wasmBaseUrl.replace(/\/?$/, '/');
    const jsUrl = `${base}wasm/render/spektrum_web_render.js`;
    const wasmUrl = `${base}wasm/render/spektrum_web_render_bg.wasm`;
    const mod = await import(/* @vite-ignore */ jsUrl);
    await mod.default(wasmUrl);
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
    if (!json) return null;
    this.requestRender('settled');
    return JSON.parse(json);
  }

  async openRawDecoded(pixelsBuffer: ArrayBuffer, metaJson: string): Promise<PhotoMeta> {
    const meta = JSON.parse(this.engine.open_raw_decoded(new Uint8Array(pixelsBuffer), metaJson));
    this.requestRender('settled');
    return meta;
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

  async resetAll(exposureBaseline: number): Promise<HistorySnapshot> {
    const snap = JSON.parse(this.engine.reset_all(exposureBaseline));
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

  setViewport(
    zoomMode: ZoomMode,
    panX: number,
    panY: number,
    compareOriginal: boolean,
    phase: RenderPhase,
  ) {
    this.zoomMode = zoomMode;
    this.panX = panX;
    this.panY = panY;
    this.compareOriginal = compareOriginal;
    this.requestRender(phase);
  }

  requestRender(phase: RenderPhase) {
    if (this.pendingPhase === null || phase === 'settled') {
      this.pendingPhase = phase;
    }
    if (this.rafScheduled) return;
    this.rafScheduled = true;
    requestAnimationFrame(() => {
      this.rafScheduled = false;
      const runPhase = this.pendingPhase;
      this.pendingPhase = null;
      if (!this.engine || !runPhase) return;
      const metrics: RenderFrameMetrics = JSON.parse(
        this.engine.render_frame(
          runPhase,
          this.zoomMode,
          this.panX,
          this.panY,
          this.compareOriginal,
        ),
      );
      for (const cb of this.frameListeners) cb(metrics);
      if (metrics.hasHistogram && !this.histogramInFlight) {
        const rb = this.engine.take_histogram_readback();
        if (rb) {
          this.histogramInFlight = true;
          rb.read_json()
            .then((hj: string) => {
              const hist: HistogramData = JSON.parse(hj);
              for (const cb of this.histListeners) cb(hist);
            })
            .catch(() => {})
            .finally(() => {
              this.histogramInFlight = false;
            });
        }
      }
    });
  }

  async computeAutoExposure(): Promise<number> {
    const task = this.engine.create_auto_exposure_task();
    return task.run();
  }

  async renderThumbnails(
    maxSide: number,
    paperLocked: boolean,
    onFrame: (frame: ThumbnailResult) => void,
  ): Promise<void> {
    const runId = ++this.activeThumbRunId;
    const job = this.thumbChain
      .catch(() => {})
      .then(async () => {
        if (runId !== this.activeThumbRunId || !this.engine) return;
        const task = this.engine.create_thumbnail_task(maxSide, paperLocked);
        try {
          while (runId === this.activeThumbRunId && this.engine) {
            const frame = await task.render_next();
            if (!frame) break;
            if (runId !== this.activeThumbRunId) {
              frame.free();
              break;
            }
            const rgba = frame.take_rgba();
            onFrame({
              index: frame.index,
              width: frame.width,
              height: frame.height,
              rgba: new Uint8ClampedArray(rgba.buffer),
            });
            frame.free();
          }
        } finally {
          task.free();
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
    tileSize: number,
    onProgress: (p: ExportProgress) => void,
  ): Promise<Uint8Array | null> {
    const runId = ++this.activeExportRunId;
    this.activeExportCancelled = false;
    const task = this.engine.create_export_task(format, space, tileSize);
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
