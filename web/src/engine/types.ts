/** Komo Web 双 Worker 传输层与引擎共享类型定义（D-42）。 */

export type RenderBackendMode = 'offscreen-worker' | 'main-thread';

/** 适应 / 100% / 自由倍率（捏合、Ctrl+滚轮缩放后的任意倍率，与桌面 `ZoomMode::Custom` 一致）。 */
export type ZoomMode = 'fit' | 'actual' | 'custom';

export type RenderPhase = 'interactive' | 'settled';

export type ExportFormat = 'jpeg8' | 'tiff16';

export type ExportSpace = 'srgb' | 'display_p3' | 'adobe_rgb';

export interface EngineInfo {
  adapterName: string;
  adapterBackend: string;
  surfaceFormat: string;
  surfaceColorSpace: 'display-p3' | 'srgb' | string;
  displaySpace: string;
  maxTextureDimension2d: number;
  maxBufferSize: number;
  canvasWidth: number;
  canvasHeight: number;
  loadedStockCount: number;
  backendMode: RenderBackendMode;
}

export interface ParamSpec {
  min: number;
  max: number;
  default: number;
  signed: boolean;
  step: number;
  input_step: number;
  decimals: number;
  style: 'number' | 'grade';
}

/** 引擎 `edit::param` 的全部元规格（编辑状态第 16 版）。 */
export interface ParamSpecs {
  negativeExposure: ParamSpec;
  /** 色温、色调。 */
  wb: ParamSpec;
  halation: ParamSpec;
  /** 反差、高光、阴影、色彩。 */
  tone: ParamSpec;
  colorDepth: ParamSpec;
  printExposure: ParamSpec;
  filter: ParamSpec;
  grade: ParamSpec;
  borderWidth: ParamSpec;
  straighten: ParamSpec;
}

export interface StockTile {
  index: number;
  id: string;
  name: string;
  short_name: string;
  brand: string;
  kind: 'negative' | 'reversal' | 'paper' | 'print_film' | 'bw_negative' | 'bw_paper';
  is_cinema: boolean;
  direct_scan: 'standard' | 'soft' | null;
}

export interface StockGallery {
  negative_groups: [string, StockTile[]][];
  reversal_groups: [string, StockTile[]][];
  print_tiles: StockTile[];
  bw_negative_groups: [string, StockTile[]][];
  bw_paper_tiles: StockTile[];
  direct_scan_tiles: StockTile[];
  total_tiles: number;
}

export interface FilmManifestEntry {
  id: string;
  name: string;
  kind: string;
  dataVersion: string;
  file: string;
}

export interface FilmManifest {
  format: number;
  count: number;
  defaultPair: [string, string];
  stocks: FilmManifestEntry[];
}

export type BorderStyle =
  | 'none'
  | 'strip_135'
  | 'strip_120'
  | 'strip_super16'
  | 'carrier'
  | 'paper'
  | 'slide';

export type PaperBorderTone = 'warm_white' | 'white' | 'black';

export type DateStampMode = 'off' | 'date' | 'date_time';

export type CurveChannel = 'rgb' | 'r' | 'g' | 'b';

/** 曲线控制点 `[x, y]`（感知域 `[0, 1]`）。 */
export type CurvePoint = [number, number];

/** `[curve]`：四通道色调曲线控制点（格式第 12 版）。 */
export interface ToneCurve {
  rgb: CurvePoint[];
  r: CurvePoint[];
  g: CurvePoint[];
  b: CurvePoint[];
}

/** 裁剪交互手柄（与 `komo_core::composition::CropHandle` 对齐）。 */
export type CropHandle =
  | 'move'
  | 'top'
  | 'bottom'
  | 'left'
  | 'right'
  | 'top_left'
  | 'top_right'
  | 'bottom_left'
  | 'bottom_right';

/** 宽高比预设标识（与 `komo_core::composition::AspectPreset::id` 对齐）。 */
export type AspectPresetId = 'free' | 'original' | '1:1' | '3:2' | '4:3' | '4:5' | '16:9' | '65:24';

/** `[composition]`：无损单张构图参数（编辑状态第 13 版，D-46）。 */
export interface Composition {
  /** 原片归一化裁剪窗口 `[left, top, right, bottom]`。 */
  crop: [number, number, number, number];
  /** 可选锁定宽高比 `[width, height]`（省略/未定义表示自由比例）。 */
  aspect?: [number, number] | null;
  /** 顺时针 90° 旋转次数 `0..=3`。 */
  quarter_turns: number;
  /** 水平镜像。 */
  mirror_x: boolean;
  /** 水平校正角度（度，`[-45, +45]`）。 */
  straighten_degrees: number;
}

/** 引擎计算的构图舞台几何与有效尺寸只读信息。 */
export interface CropInfo {
  effectiveWidth: number;
  effectiveHeight: number;
  stageCanvasWidth: number;
  stageCanvasHeight: number;
  cropRect: [number, number, number, number];
  activePreset: AspectPresetId | null;
  isDefault: boolean;
  canFlipOrientation: boolean;
  isLandscape: boolean;
  isPortrait: boolean;
}

/** 单次原子构图操作结果（`Composition` + 舞台几何）。 */
export interface CropOpResult {
  composition: Composition;
  info: CropInfo;
}

/** 引擎计算的构图后有效尺寸与含边框输出画布尺寸。 */
export interface EffectiveCanvasSize {
  effectiveWidth: number;
  effectiveHeight: number;
  canvasWidth: number;
  canvasHeight: number;
}

export type GrainRoughness = 'off' | 'weak' | 'medium' | 'strong';

/** `[grain]`：颗粒档位（编辑状态第 19 版，D-57、D-58）。 */
export interface Grain {
  roughness: GrainRoughness;
}

/** 编辑状态第 19 版（`komo_core::edit::EditState`）。 */
export interface EditState {
  vignette: 'off' | 'weak' | 'medium' | 'strong';
  grain: Grain;
  film: {
    stock: string;
    /** 照片级自动测光基准（档）；预设与配方链接恒为 0，单张照片 sidecar 持久化。 */
    base_exposure: number;
    exposure: number;
    temperature: number;
    tint: number;
    /** 0–100，默认 25。 */
    halation: number;
    bw_filter: 'none' | 'yellow' | 'orange' | 'red' | 'green';
  };
  print: {
    paper: string;
    bw_paper: string;
    bw_grade: number;
    surface: 'clean' | 'glossy' | 'lustre' | 'matte';
    exposure: number;
    cyan: number;
    magenta: number;
    yellow: number;
  };
  tone: {
    contrast: number;
    highlights: number;
    shadows: number;
    saturation: number;
    color_depth: number;
  };
  curve: ToneCurve;
  border: {
    style: BorderStyle;
    width: number;
    paper_tone: PaperBorderTone;
    inner_black: boolean;
  };
  composition: Composition;
  date_stamp: {
    mode: DateStampMode;
  };
}

export interface HistorySnapshot {
  state: EditState;
  canUndo: boolean;
  canRedo: boolean;
  paperLocked: boolean;
}

export interface TomlLoadResult {
  state: EditState;
  formatVersion: number;
  migrated: boolean;
  canUndo: boolean;
  canRedo: boolean;
}

export interface TomlParseOutcome {
  ok: boolean;
  state?: EditState;
  formatVersion?: number;
  migrated?: boolean;
  errorCode?: string;
  foundVersion?: number;
  supportedVersion: number;
  message?: string;
}

export interface DeviceLostEvent {
  reason: 'destroyed' | 'unknown' | 'worker-error' | string;
  message: string;
}

export interface ExifData {
  make?: string | null;
  model?: string | null;
  artist?: string | null;
  copyright?: string | null;
  date_time_original?: string | null;
  exposure_time?: [number, number] | null;
  f_number?: [number, number] | null;
  iso_speed_ratings?: number | null;
  focal_length?: [number, number] | null;
  focal_length_35mm?: number | null;
  lens_model?: string | null;
  gps?: Record<string, unknown> | null;
}

export interface PhotoMeta {
  width: number;
  height: number;
  pixelFormat: 'rgba16' | 'rgba8';
  is8bit: boolean;
  isEmbeddedPreview: boolean;
  colorSource: 'embedded' | 'assumed_srgb' | 'camera' | 'camera_assumed_d65';
  cameraName: string | null;
  shootingSummary: string | null;
  exif: ExifData;
  /** 经共享引擎校验并按经典日期模式格式化的预览文本（无有效拍摄时间时为 null）。 */
  dateStampDatePreview?: string | null;
  /** 经共享引擎校验并按日期+时间模式格式化的预览文本（无有效拍摄时间时为 null）。 */
  dateStampDateTimePreview?: string | null;
  decodeMs: number;
  uploadMs: number;
  recoveredPixels: number;
  skippedOpcodes: number;
}

export interface HistogramData {
  r: number[];
  g: number[];
  b: number[];
  luma: number[];
  shadowClip: boolean;
  highlightClip: boolean;
}

export interface RenderFrameMetrics {
  rendered: boolean;
  renderWidth?: number;
  renderHeight?: number;
  submitMs?: number;
  hasHistogram?: boolean;
  /** 换图淡入（内嵌预览 → 真 RAW）还在进行：外壳要再排帧调 `present_fade`。 */
  fading?: boolean;
}

export interface ThumbnailResult {
  index: number;
  width: number;
  height: number;
  /** Worker 内已编码的轻量 JPEG Blob（优先，零主线程 canvas/toDataURL 开销）。 */
  blob?: Blob;
  /** 回退路径（无 OffscreenCanvas.convertToBlob 时）传原始 RGBA 字节。 */
  rgba?: Uint8ClampedArray;
}

export interface ExportProgress {
  completedTiles: number;
  totalTiles: number;
}

export interface RawWorkerStatus {
  state: 'unloaded' | 'idle' | 'decoding' | 'terminated' | 'error';
  wasmLoadedEver: boolean;
  terminateCount: number;
  crashRecoverCount: number;
  lastDecodeMs: number | null;
  lastError: string | null;
}

export interface OpenFileOutcome {
  fileName: string;
  isRaw: boolean;
  embeddedPreviewMs: number | null;
  rawDecodeMs: number | null;
  meta: PhotoMeta;
  autoExposureEv: number | null;
  cancelled?: boolean;
}

/** 渲染传输层抽象接口：支持 Dedicated Worker（OffscreenCanvas）与主线程（HtmlCanvasElement）自动回退。 */
export interface RenderTransport {
  readonly mode: RenderBackendMode;
  init(
    canvas: HTMLCanvasElement,
    width: number,
    height: number,
    preferDisplayP3: boolean,
    initialFilmTomls: string[],
    wasmBaseUrl: string,
  ): Promise<{
    info: EngineInfo;
    paramSpecs: ParamSpecs;
    gallery: StockGallery;
    history: HistorySnapshot;
  }>;
  addFilmStocks(filmTomls: string[]): Promise<{ count: number; gallery: StockGallery }>;
  isRawFile(headerBytes: Uint8Array, fileName: string): Promise<boolean>;
  resize(width: number, height: number): void;
  openRegularPhoto(buffer: ArrayBuffer): Promise<PhotoMeta>;
  openEmbeddedPreview(buffer: ArrayBuffer): Promise<PhotoMeta | null>;
  openRawDecoded(
    pixelsBuffer: ArrayBuffer,
    metaJson: string,
    opts?: { deferRender?: boolean },
  ): Promise<PhotoMeta>;
  /** 分带解码（D-42 补充三）：建待提交纹理，暂不改当前显示。 */
  rawBegin(metaJson: string): Promise<void>;
  /** 分带解码：一块输出空间里的矩形（`RGBA16`，Transfer）。 */
  rawBlock(x: number, y: number, width: number, height: number, pixelsBuffer: ArrayBuffer): Promise<void>;
  /** 分带解码：各块到齐后安装照片。 */
  rawCommit(recoveredPixels: number, opts?: { deferRender?: boolean }): Promise<PhotoMeta>;
  /** 丢掉没提交的分块 RAW。 */
  rawAbort(): void;
  previewState(state: EditState): void;
  commitState(state: EditState): Promise<HistorySnapshot>;
  undo(): Promise<HistorySnapshot>;
  redo(): Promise<HistorySnapshot>;
  resetHistory(state: EditState, paperLocked: boolean): Promise<HistorySnapshot>;
  resetAll(): Promise<HistorySnapshot>;
  setPaperLocked(locked: boolean): void;
  getRecommendedPaper(stockId: string): Promise<string>;
  exportToml(): Promise<string>;
  importToml(text: string): Promise<TomlLoadResult>;
  parseToml(text: string): Promise<TomlParseOutcome>;
  stateToToml(state: EditState): Promise<string>;
  validateState(state: EditState): Promise<EditState>;
  stripStateForStyleCopy(state: EditState): Promise<EditState>;
  applyStyle(current: EditState, style: EditState): Promise<EditState>;
  setCropMode(active: boolean): void;
  /** 设置裁剪模式取景窗参考归一化舞台矩形（null 表示跟随当前构图裁剪框），触发纯 GPU Blit 更新。 */
  setCropViewRect(rect: [number, number, number, number] | null): void;
  cropInfo(sourceW: number, sourceH: number, comp: Composition): Promise<CropInfo>;
  cropApplyDrag(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    handle: CropHandle,
    du: number,
    dv: number,
  ): Promise<CropOpResult>;
  cropApplyZoom(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    factor: number,
    anchorX: number,
    anchorY: number,
  ): Promise<CropOpResult>;
  cropSetAspect(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    preset: AspectPresetId,
  ): Promise<CropOpResult>;
  cropSetOrientation(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    wantLandscape: boolean,
  ): Promise<CropOpResult>;
  cropRotate(
    sourceW: number,
    sourceH: number,
    comp: Composition,
    clockwise: boolean,
  ): Promise<CropOpResult>;
  cropToggleMirror(sourceW: number, sourceH: number, comp: Composition): Promise<CropOpResult>;
  effectiveCanvasSize(
    sourceW: number,
    sourceH: number,
    state: EditState,
  ): Promise<EffectiveCanvasSize>;
  /** 画面外观片舱衬底色（显示编码值 0..1）与「适应」装裱留白（画布物理像素）。 */
  setStageBackdrop(r: number, g: number, b: number, fitPadding: number): void;
  /** `scale` 为屏幕物理像素 / 源图像素，只在 `custom` 下使用；平移为照片中心相对画布中心的物理像素偏移。 */
  setViewport(
    zoomMode: ZoomMode,
    scale: number,
    panX: number,
    panY: number,
    compareOriginal: boolean,
    phase: RenderPhase,
  ): void;
  requestRender(phase: RenderPhase): void;
  computeAutoExposure(): Promise<number>;
  renderThumbnails(
    maxSide: number,
    paperLocked: boolean,
    onBatch: (frames: ThumbnailResult[]) => void,
    priorityIndices?: number[],
  ): Promise<void>;
  cancelThumbnails(): void;
  exportPhoto(
    format: ExportFormat,
    space: ExportSpace,
    jpegQuality: number,
    tileSize: number,
    onProgress: (p: ExportProgress) => void,
  ): Promise<Uint8Array | null>;
  cancelExport(): void;
  releaseCaches(): void;
  trimCaches(): void;
  onHistogram(cb: (hist: HistogramData) => void): () => void;
  onFrame(cb: (metrics: RenderFrameMetrics) => void): () => void;
  onDeviceLost(cb: (ev: DeviceLostEvent) => void): () => void;
  dispose(): void;
}

/**
 * 内嵌预览交出去之后，过这么久再编译 RAW 降噪的着色器（D-55）：浏览器第一次编译要占住 GPU 约 0.9 s，
 * 先让预览上屏；RAW 还在解码，不用多等。
 */
export const RAW_DENOISER_WARM_DELAY_MS = 100;

/** 拖动停住不动超过这么久，缩略图可以接着出（按住不松手时不会一直等下去）。 */
const THUMBNAIL_DRAG_PAUSE_MS = 150;

/**
 * 缩略图出下一张之前要不要先等：主图有帧在排队，或者正在拖动。
 * 只让开排队的那一帧不够：每张缩略图占住 Worker 和 GPU 几毫秒，到了主线程还要更新左栏，
 * 松手后马上再拖时会掉帧，所以拖动期间整批暂停。
 */
export function thumbnailsMustWait(frameQueued: boolean, lastInteractiveTs: number): boolean {
  return frameQueued || performance.now() - lastInteractiveTs < THUMBNAIL_DRAG_PAUSE_MS;
}
