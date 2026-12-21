import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Upload } from 'lucide-react';
import { KomoEngine } from './engine/transport';
import type {
  AspectPresetId,
  Composition,
  CropHandle,
  CropInfo,
  EditState,
  EffectiveCanvasSize,
  EngineInfo,
  ExportFormat,
  ExportProgress,
  ExportSpace,
  HistorySnapshot,
  ParamSpecs,
  PhotoMeta,
  RenderPhase,
  StockGallery,
  StockTile,
  ThumbnailResult,
  ToneCurve,
  ZoomMode,
} from './engine/types';
import { useI18n } from './i18n';
import {
  applyStudioSettingsToDom,
  loadStudioSettings,
  nextStageMat,
  resetStudioSettings,
  saveStudioSettings,
} from './state/settings';
import type { StudioSettings } from './state/settings';
import {
  collectDroppedPhotos,
  collectWebkitDirectoryFiles,
  computePhotoFingerprint,
  openDirectoryWithFsAccess,
  pickExportFileHandle,
  readDirectorySidecar,
  supportsDirectoryPicker,
  writeDirectorySidecar,
} from './storage/directory';
import type { FsDirectoryHandle, FsFileHandle } from './storage/directory';
import { idbGetSidecar, idbHasSidecar, idbPutSidecar } from './storage/idb';
import { TitleBar } from './components/chrome/TitleBar';
import { AboutDialog } from './components/dialogs/AboutDialog';
import { SettingsDialog } from './components/dialogs/SettingsDialog';
import { ExportDialog } from './components/dialogs/ExportDialog';
import { MobileGuidePage } from './components/fallback/MobileGuidePage';
import { NoWebGpuGallery } from './components/fallback/NoWebGpuGallery';
import { FilmPane } from './components/film/FilmPane';
import { FilmstripPane } from './components/filmstrip/FilmstripPane';
import type { FilmstripEntry } from './components/filmstrip/FilmstripPane';
import { InspectorPane } from './components/inspector/InspectorPane';
import type { InspectorTab, NumericParamPath } from './components/inspector/InspectorPane';
import { StagePane } from './components/stage/StagePane';
import {
  hasNavigatorGpu,
  isMobileOrTabletDevice,
  isWebGpuUnavailableError,
} from './utils/deviceDetect';
import { extractFilmstripThumbnail } from './utils/filmstripThumbs';
import {
  computeBorderCanvasSize,
  fileFormatTag,
  findStockTile,
  formatRecipeParts,
  formatRecipeSubtitle,
  getActiveFilmKind,
  supportsPrintSurface,
} from './utils/format';
import {
  clearStockQueryFromUrl,
  cloneComposition,
  cloneDefaultEditState,
  DEFAULT_EDIT_STATE,
  extractStockPresetFromSearch,
  isDefaultComposition,
} from './utils/recipeHash';
import { createDefaultToneCurve, resetCurveChannel } from './utils/toneCurve';

const ACCEPTED_FILE_EXTENSIONS =
  '.jpg,.jpeg,.png,.tif,.tiff,.dng,.cr2,.cr3,.nef,.nrw,.arw,.rw2,.orf,.ori,.pef,.raf';

function applyNumericParam(base: EditState, path: NumericParamPath, value: number): EditState {
  switch (path) {
    case 'film.exposure':
      return { ...base, film: { ...base.film, exposure: value } };
    case 'film.temperature':
      return { ...base, film: { ...base.film, temperature: value } };
    case 'film.tint':
      return { ...base, film: { ...base.film, tint: value } };
    case 'film.halation':
      return { ...base, film: { ...base.film, halation: value } };
    case 'print.exposure':
      return { ...base, print: { ...base.print, exposure: value } };
    case 'print.cyan':
      return { ...base, print: { ...base.print, cyan: value } };
    case 'print.magenta':
      return { ...base, print: { ...base.print, magenta: value } };
    case 'print.yellow':
      return { ...base, print: { ...base.print, yellow: value } };
    case 'print.bw_grade':
      return { ...base, print: { ...base.print, bw_grade: value } };
    case 'tone.contrast':
      return { ...base, tone: { ...base.tone, contrast: value } };
    case 'tone.highlights':
      return { ...base, tone: { ...base.tone, highlights: value } };
    case 'tone.shadows':
      return { ...base, tone: { ...base.tone, shadows: value } };
    case 'tone.saturation':
      return { ...base, tone: { ...base.tone, saturation: value } };
    case 'tone.color_depth':
      return { ...base, tone: { ...base.tone, color_depth: value } };
    case 'border.width':
      return { ...base, border: { ...base.border, width: value } };
  }
}

function fileEntryKey(file: File): string {
  return `${file.name}:${file.size}:${file.lastModified}`;
}

function suggestedExportName(photoName: string, format: ExportFormat): string {
  const ext = format === 'jpeg8' ? 'jpg' : 'tif';
  const stem = (photoName || 'komo').replace(/\.[^.]+$/, '') || 'komo';
  return `${stem}.${ext}`;
}

interface PendingSharedRecipe {
  state: EditState;
  hasExposure: boolean;
  hasCustomPaper: boolean;
  applied: boolean;
}

export function App() {
  const { t } = useI18n();
  // 引擎生命周期（创建、设备丢失重建、事件绑定）里用的翻译：引用稳定、总是读当前语言。
  // 不能直接把 `t` 放进这些 effect 的依赖，否则切换语言会销毁并重建整个 WebGPU 引擎（已打开的照片随之丢失）。
  const tRef = useRef(t);
  tRef.current = t;
  const tStable = useCallback<typeof t>((key, vars) => tRef.current(key, vars), []);

  // ── 终端探测（D-42 1A：手机/平板引导下载原生 App；桌面无 WebGPU 展示本地对比画廊） ──
  const [forceDesktopAnyway, setForceDesktopAnyway] = useState(false);
  const isMobileDevice = useMemo(() => isMobileOrTabletDevice(), []);
  const showMobileGuide = isMobileDevice && !forceDesktopAnyway;
  const [webGpuUnsupported, setWebGpuUnsupported] = useState<boolean>(() => !hasNavigatorGpu());

  // ── 引擎与底层引用 ────────────────────────────────────────────────────────
  const canvasHostRef = useRef<HTMLDivElement | null>(null);
  const engineRef = useRef<KomoEngine | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const folderInputRef = useRef<HTMLInputElement | null>(null);
  const rawCrashCountRef = useRef(0);
  const recoveringRef = useRef(false);

  // ── 外观、毛玻璃、衬底与偏好设置 ──────────────────────────────────────────
  const [settings, setSettings] = useState<StudioSettings>(loadStudioSettings);
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const [resolvedTheme, setResolvedTheme] = useState<'dark' | 'light'>(() =>
    applyStudioSettingsToDom(loadStudioSettings()),
  );

  // ── 面板折叠状态（支持 Tab 沉浸模式记忆） ────────────────────────────────
  // 初始开合沿用上次手动开合的结果（和桌面端一样记在设置里；Tab 沉浸看图不改记录）。
  const [sidebarOpen, setSidebarOpen] = useState(() => settings.sidebarVisible);
  const [filmstripOpen, setFilmstripOpen] = useState(() => settings.filmstripVisible);
  const [inspectorOpen, setInspectorOpen] = useState(() => settings.inspectorVisible);
  // 右侧参数工坊持久化工作状态（提升至 App，确保 Shift+Tab 隐藏或裁剪模式退出后完整恢复页签与滚动位置，UX-09）
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>('adjust');
  const inspectorScrollTopsRef = useRef<Record<InspectorTab, number>>({
    adjust: 0,
    curve: 0,
    print: 0,
    border: 0,
  });
  const preZenPanelsRef = useRef<{ sidebar: boolean; filmstrip: boolean } | null>(null);
  const preShiftTabPanelsRef = useRef<{
    sidebar: boolean;
    filmstrip: boolean;
    inspector: boolean;
  } | null>(null);

  // ── 引擎与编辑状态 ────────────────────────────────────────────────────────
  const [initError, setInitError] = useState<string | null>(null);
  const [recoveringDevice, setRecoveringDevice] = useState(false);
  const [engineInfo, setEngineInfo] = useState<EngineInfo | null>(null);
  const [specs, setSpecs] = useState<ParamSpecs | null>(null);
  const [gallery, setGallery] = useState<StockGallery | null>(null);
  const [history, setHistory] = useState<HistorySnapshot | null>(null);
  const [editState, setEditState] = useState<EditState | null>(null);

  // 轻量历史镜像（用于 WebGPU device.lost 自动重建后完整还原撤销/重做栈）
  const mirrorHistoryRef = useRef<{ stack: EditState[]; index: number; paperLocked: boolean }>({
    stack: [DEFAULT_EDIT_STATE],
    index: 0,
    paperLocked: false,
  });

  // 拖动参数期间维持零重渲染 rAF 合并提交
  const liveStateRef = useRef<EditState | null>(null);
  const previewRafRef = useRef<number | null>(null);

  // ── 照片、本地目录与 sidecar 状态（严格对齐 D-18） ────────────────────────
  const [photoMeta, setPhotoMeta] = useState<PhotoMeta | null>(null);
  const [photoName, setPhotoName] = useState('');
  const [photoGen, setPhotoGen] = useState(0);

  const [entries, setEntries] = useState<FilmstripEntry[]>([]);
  const [activeEntryKey, setActiveEntryKey] = useState<string | null>(null);
  const activeEntryRef = useRef<FilmstripEntry | null>(null);
  const activeFingerprintRef = useRef<string | null>(null);
  const requestedFilmstripThumbsRef = useRef<Set<string>>(new Set());
  const filmstripQueueRef = useRef<FilmstripEntry[]>([]);
  /** 照片条缩略图在跑的 worker 数，按代号记：换目录（代号加一）后旧代还没退出的 worker 不占新代的名额。 */
  const filmstripWorkersRef = useRef({ gen: 0, active: 0 });
  const filmstripGenRef = useRef(0);

  const [directoryName, setDirectoryName] = useState<string | null>(null);
  const [directoryWritable, setDirectoryWritable] = useState(false);
  const directoryWritableRef = useRef(false);
  directoryWritableRef.current = directoryWritable;
  const activeDirHandleRef = useRef<FsDirectoryHandle | null>(null);

  // D-18：读到高版本（NewerFormat）或损坏 sidecar 时严禁覆盖，本次编辑不保存并在页头标示
  const [sidecarNotSavedReason, setSidecarNotSavedReason] = useState<string | null>(null);
  const sidecarLockedRef = useRef(false);

  const [isOpening, setIsOpening] = useState(false);
  const [embeddedMs, setEmbeddedMs] = useState<number | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);

  // 视口与原图对比
  const [zoomMode, setZoomMode] = useState<ZoomMode>('fit');
  const zoomModeRef = useRef<ZoomMode>('fit');
  zoomModeRef.current = zoomMode;
  const panRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
  const scaleRef = useRef(1);
  const stageBackdropRef = useRef<[number, number, number, number] | null>(null);
  const [viewportResetSeq, setViewportResetSeq] = useState(0);
  const [zoomStepReq, setZoomStepReq] = useState<{ seq: number; factor: number }>({
    seq: 0,
    factor: 1,
  });
  const [compareOriginal, setCompareOriginal] = useState(false);
  const compareOriginalRef = useRef(false);
  compareOriginalRef.current = compareOriginal;
  const [compareOriginalLocked, setCompareOriginalLocked] = useState(false);
  const compareOriginalLockedRef = useRef(false);
  compareOriginalLockedRef.current = compareOriginalLocked;

  // ── 无损裁剪与单张构图交互会话（EDIT-01，D-46，与桌面端 1:1 对齐） ────────
  const [cropSession, setCropSession] = useState<{
    entryState: EditState;
    draft: EditState;
    restoreInspectorClosed: boolean;
  } | null>(null);
  const cropSessionRef = useRef(cropSession);
  cropSessionRef.current = cropSession;
  const [cropInfo, setCropInfo] = useState<CropInfo | null>(null);
  const [cropFineGrid, setCropFineGrid] = useState(false);
  const [canvasDims, setCanvasDims] = useState<EffectiveCanvasSize | null>(null);
  const cropDragStartRef = useRef<Composition | null>(null);
  const cropDragInFlightRef = useRef(false);
  const cropDragPendingRef = useRef<{ handle: CropHandle; du: number; dv: number } | null>(null);
  const cropOpGenRef = useRef(0);

  // 左侧胶片栏实时 GPU 缩略图 & 单线程冷建 LUT 微加载态
  const [stockThumbs, setStockThumbs] = useState<Map<number, string>>(() => new Map());
  const stockThumbUrlsRef = useRef<Map<number, string>>(new Map());
  const thumbFallbackCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const thumbRenderedKeyRef = useRef<string>('');
  const builtLutsRef = useRef<Set<string>>(new Set());
  const [buildingStockId, setBuildingStockId] = useState<string | null>(null);
  const [buildingStockName, setBuildingStockName] = useState<string | null>(null);

  const clearStockThumbs = useCallback(() => {
    for (const url of stockThumbUrlsRef.current.values()) {
      if (url.startsWith('blob:')) URL.revokeObjectURL(url);
    }
    stockThumbUrlsRef.current.clear();
    setStockThumbs(new Map());
    thumbRenderedKeyRef.current = '';
  }, []);

  useEffect(() => {
    return () => {
      for (const url of stockThumbUrlsRef.current.values()) {
        if (url.startsWith('blob:')) URL.revokeObjectURL(url);
      }
      stockThumbUrlsRef.current.clear();
    };
  }, []);

  // 胶片详情页直达参数（/?stock=<id> / ?paper=<id>）
  const [sharedRecipe, setSharedRecipe] = useState<PendingSharedRecipe | null>(null);
  const sharedRecipeRef = useRef<PendingSharedRecipe | null>(null);
  sharedRecipeRef.current = sharedRecipe;

  // 导出弹窗与流式落盘进度
  const [exportDialogOpen, setExportDialogOpen] = useState(false);
  const [aboutDialogOpen, setAboutDialogOpen] = useState(false);
  const [settingsDialogOpen, setSettingsDialogOpen] = useState(false);
  const [exportProgress, setExportProgress] = useState<ExportProgress | null>(null);
  const [exportFileName, setExportFileName] = useState('');
  const [isExporting, setIsExporting] = useState(false);
  const exportCancelledRef = useRef(false);

  // 拖入浮层与轻量提示条
  const dragDepthRef = useRef(0);
  const [isDragOver, setIsDragOver] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const toastTimerRef = useRef<number | null>(null);

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    if (toastTimerRef.current !== null) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => {
      toastTimerRef.current = null;
      setToast(null);
    }, 2800);
  }, []);

  // 仅在桌面暗房（且 WebGPU 可用）的生产环境注册 Service Worker（WEB-06 / D-42 1A）：
  // 严禁在静态 SEO 页或手机端注册，防止后台预缓存误拉取 `.wasm` 违背零下载约定。
  useEffect(() => {
    if (!import.meta.env.PROD || showMobileGuide || webGpuUnsupported) return;
    if (!('serviceWorker' in navigator)) return;
    const registerSw = () => {
      navigator.serviceWorker.register('/sw.js', { scope: '/' }).catch((err) => {
        console.warn('[Komo] Service Worker 注册失败：', err);
      });
    };
    if (document.readyState === 'complete') {
      registerSw();
    } else {
      window.addEventListener('load', registerSw, { once: true });
      return () => window.removeEventListener('load', registerSw);
    }
  }, [showMobileGuide, webGpuUnsupported]);

  // 应用外观、毛玻璃通透度、衬底设置并监听系统主题变化
  useEffect(() => {
    const applied = applyStudioSettingsToDom(settings);
    setResolvedTheme(applied);
    saveStudioSettings(settings);

    if (settings.appearance !== 'system') return;
    const mq = window.matchMedia('(prefers-color-scheme: light)');
    const onChange = () => setResolvedTheme(applyStudioSettingsToDom(settings));
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, [settings]);

  const updateSettings = useCallback((patch: Partial<StudioSettings>) => {
    setSettings((prev) => ({ ...prev, ...patch }));
  }, []);

  const toggleSidebar = useCallback(() => {
    const next = !sidebarOpen;
    setSidebarOpen(next);
    updateSettings({ sidebarVisible: next });
  }, [sidebarOpen, updateSettings]);
  const toggleFilmstrip = useCallback(() => {
    const next = !filmstripOpen;
    setFilmstripOpen(next);
    updateSettings({ filmstripVisible: next });
  }, [filmstripOpen, updateSettings]);
  const toggleInspector = useCallback(() => {
    const next = !inspectorOpen;
    setInspectorOpen(next);
    updateSettings({ inspectorVisible: next });
  }, [inspectorOpen, updateSettings]);

  const resetSettingsToDefaults = useCallback(() => {
    setSettings((prev) => resetStudioSettings(prev));
  }, []);

  const cycleStageMat = useCallback(() => {
    setSettings((prev) => ({ ...prev, stageMat: nextStageMat(prev.stageMat) }));
  }, []);

  // ── 侧边参数自动持久化（严格遵守 D-18：损坏/高版本绝不覆盖；可写目录旁写 .komo，否则写 IndexedDB） ──
  const persistCurrentSidecar = useCallback(async (nextState: EditState) => {
    const eng = engineRef.current;
    const entry = activeEntryRef.current;
    if (!eng || !entry || sidecarLockedRef.current) return;

    let toml: string;
    try {
      toml = await eng.transport.stateToToml(nextState);
    } catch {
      return;
    }

    const dirHandle = entry.dirHandle;
    if (dirHandle && directoryWritableRef.current) {
      try {
        await writeDirectorySidecar(dirHandle, entry.file.name, toml);
        setEntries((prev) =>
          prev.map((item) => (item.key === entry.key ? { ...item, hasSidecar: true } : item)),
        );
        return;
      } catch (err) {
        console.warn('[Komo] 旁写目录 .komo 失败，降级写入本地 IndexedDB：', err);
      }
    }

    const fp = activeFingerprintRef.current ?? (await computePhotoFingerprint(entry.file));
    activeFingerprintRef.current = fp;
    await idbPutSidecar({
      fingerprint: fp,
      fileName: entry.file.name,
      toml,
      updatedAt: Date.now(),
    });
    setEntries((prev) =>
      prev.map((item) => (item.key === entry.key ? { ...item, hasSidecar: true } : item)),
    );
  }, []);

  // ── 引擎启动、绑定事件监听与 device.lost 自动重建闭环 ────────────────────
  const bindEngineEvents = useCallback(
    (engine: KomoEngine, handleDeviceLost: (reason: string, message: string) => void) => {
      engine.transport.onFrame((m) => {
        if (m.rendered) {
          setBuildingStockId(null);
          setBuildingStockName(null);
        }
      });

      engine.transport.onDeviceLost((ev) => {
        handleDeviceLost(ev.reason, ev.message);
      });

      rawCrashCountRef.current = engine.rawManager.getStatus().crashRecoverCount;
      engine.onRawWorkerStatus((status) => {
        if (status.crashRecoverCount > rawCrashCountRef.current) {
          rawCrashCountRef.current = status.crashRecoverCount;
          showToast(tStable('web.raw_worker_recovered_toast'));
        }
      });
    },
    [showToast, tStable],
  );

  const recoverFromDeviceLost = useCallback(async () => {
    if (recoveringRef.current) return;
    const host = canvasHostRef.current;
    if (!host) return;

    recoveringRef.current = true;
    setRecoveringDevice(true);
    builtLutsRef.current.clear();

    const prevFile = activeEntryRef.current?.file ?? null;
    const savedHistory = {
      stack: [...mirrorHistoryRef.current.stack],
      index: mirrorHistoryRef.current.index,
      paperLocked: mirrorHistoryRef.current.paperLocked,
    };

    try {
      engineRef.current?.dispose();
      engineRef.current = null;

      const dpr = window.devicePixelRatio || 1;
      const rect = host.getBoundingClientRect();
      const w = Math.max(320, Math.round(rect.width * dpr));
      const h = Math.max(240, Math.round(rect.height * dpr));

      const { engine } = await KomoEngine.create(host, w, h);
      engineRef.current = engine;
      bindEngineEvents(engine, () => {
        void recoverFromDeviceLost();
      });

      const fullGallery = await engine.loadAllStocks();
      setEngineInfo({ ...engine.info });
      setSpecs(engine.paramSpecs);
      setGallery(fullGallery);

      // 恢复已打开的照片、EditState 与完整撤销/重做历史
      if (prevFile) {
        const res = await engine.openFile(prevFile, { autoExpose: false });
        if (!res.cancelled) {
          setPhotoMeta(res.meta);
        }
      }

      const base = savedHistory.stack[0] ?? DEFAULT_EDIT_STATE;
      let snap = await engine.transport.resetHistory(base, savedHistory.paperLocked);
      for (let i = 1; i < savedHistory.stack.length; i++) {
        snap = await engine.transport.commitState(savedHistory.stack[i]);
      }
      const undoCount = Math.max(0, savedHistory.stack.length - 1 - savedHistory.index);
      for (let u = 0; u < undoCount; u++) {
        snap = await engine.transport.undo();
      }
      engine.transport.setPaperLocked(savedHistory.paperLocked);
      if (stageBackdropRef.current) engine.transport.setStageBackdrop(...stageBackdropRef.current);
      engine.transport.setViewport(
        zoomModeRef.current,
        scaleRef.current,
        panRef.current.x,
        panRef.current.y,
        compareOriginalRef.current,
        'settled',
      );
      engine.history = snap;
      liveStateRef.current = snap.state;
      setHistory(snap);
      setEditState(snap.state);
      thumbRenderedKeyRef.current = '';
      setPhotoGen((g) => g + 1);
      showToast(tStable('web.device_lost_recovered_toast'));
    } catch (err) {
      console.error('[Komo] device.lost 自动重建失败：', err);
      setInitError(tStable('web.device_lost_failed'));
    } finally {
      recoveringRef.current = false;
      setRecoveringDevice(false);
    }
  }, [bindEngineEvents, showToast, tStable]);

  // ── 初始化 WebGPU 双 Worker 引擎（首屏先载默认对，后台静默注入全部 34 卷） ──
  useEffect(() => {
    if (showMobileGuide || webGpuUnsupported) return;

    let cancelled = false;
    const host = canvasHostRef.current;
    if (!host) return;

    const dpr = window.devicePixelRatio || 1;
    const rect = host.getBoundingClientRect();
    const initW = Math.max(320, Math.round(rect.width * dpr));
    const initH = Math.max(240, Math.round(rect.height * dpr));

    KomoEngine.create(host, initW, initH)
      .then(async ({ engine }) => {
        if (cancelled) {
          engine.dispose();
          return;
        }
        engineRef.current = engine;
        setEngineInfo(engine.info);
        setSpecs(engine.paramSpecs);
        setGallery(engine.gallery);
        setHistory(engine.history);
        setEditState(engine.history.state);
        liveStateRef.current = engine.history.state;
        mirrorHistoryRef.current = {
          stack: [engine.history.state],
          index: 0,
          paperLocked: engine.history.paperLocked,
        };

        bindEngineEvents(engine, () => {
          void recoverFromDeviceLost();
        });

        // 后台一次性注入全部 28 款第 4 版胶片包（不阻塞首屏呈现）
        let latestGallery = engine.gallery;
        try {
          latestGallery = await engine.loadAllStocks();
          if (!cancelled) {
            setGallery(latestGallery);
            setEngineInfo({ ...engine.info });
          }
        } catch (err) {
          console.warn('[Komo] 后台加载全量胶片包失败：', err);
        }

        // 启动时检测胶片详情页直达参数（/?stock=<id> / ?paper=<id>）
        if (!cancelled && window.location.search) {
          const stockPreset = extractStockPresetFromSearch(window.location.search);
          if (stockPreset) {
            try {
              const validated = await engine.transport.validateState(stockPreset.state);
              if (!cancelled) {
                const snap = await engine.transport.resetHistory(
                  validated,
                  stockPreset.hasCustomPaper,
                );
                if (!cancelled) {
                  engine.history = snap;
                  liveStateRef.current = snap.state;
                  mirrorHistoryRef.current = {
                    stack: [snap.state],
                    index: 0,
                    paperLocked: snap.paperLocked,
                  };
                  setHistory(snap);
                  setEditState(snap.state);
                  setSharedRecipe({
                    state: validated,
                    hasExposure: false,
                    hasCustomPaper: stockPreset.hasCustomPaper,
                    applied: false,
                  });
                }
              }
            } catch {
              if (!cancelled) {
                clearStockQueryFromUrl();
              }
            }
          }
        }
      })
      .catch((err) => {
        if (!cancelled) {
          if (isWebGpuUnavailableError(err)) {
            setWebGpuUnsupported(true);
            setInitError(err instanceof Error ? err.message : String(err));
          } else {
            setInitError(err instanceof Error ? err.message : String(err));
          }
        }
      });

    return () => {
      cancelled = true;
      if (previewRafRef.current !== null) {
        cancelAnimationFrame(previewRafRef.current);
        previewRafRef.current = null;
      }
      engineRef.current?.dispose();
      engineRef.current = null;
    };
  }, [showMobileGuide, webGpuUnsupported, bindEngineEvents, recoverFromDeviceLost, showToast, tStable]);

  // ── 左栏 GPU 实时缩略图（折叠时不渲染；RAW 内嵌预览即刻出图，16 位 RAW 就绪后合批毫秒级无缝刷新） ──
  useEffect(() => {
    const eng = engineRef.current;
    if (!eng || !photoMeta || !gallery) return;

    if (!sidebarOpen) {
      eng.transport.cancelThumbnails();
      return;
    }

    const stageTag = photoMeta.isEmbeddedPreview ? 'emb' : 'full';
    const renderKey = `${photoGen}:${stageTag}:${photoMeta.width}x${photoMeta.height}:${gallery.total_tiles}:${history?.paperLocked ? 1 : 0}`;
    if (thumbRenderedKeyRef.current === renderKey) return;
    thumbRenderedKeyRef.current = renderKey;

    // 优先排序：当前选中胶片/相纸最先出，其次是左栏首屏可见的前 18 款彩负与正片
    const priorityIndices: number[] = [];
    const curState = liveStateRef.current;
    if (curState) {
      const activeFilmTile = findStockTile(gallery, curState.film.stock);
      if (activeFilmTile) priorityIndices.push(activeFilmTile.index);
      const activePaperTile = findStockTile(gallery, curState.print.paper);
      if (activePaperTile) priorityIndices.push(activePaperTile.index);
    }
    for (const [, tiles] of gallery.negative_groups) {
      for (const tile of tiles) priorityIndices.push(tile.index);
    }
    for (const [, tiles] of gallery.reversal_groups) {
      for (const tile of tiles) priorityIndices.push(tile.index);
    }

    let cancelled = false;

    const frameToUrl = (frame: ThumbnailResult): string | null => {
      if (frame.blob) {
        return URL.createObjectURL(frame.blob);
      }
      if (!frame.rgba) return null;
      let c = thumbFallbackCanvasRef.current;
      if (!c) {
        c = document.createElement('canvas');
        thumbFallbackCanvasRef.current = c;
      }
      if (c.width !== frame.width || c.height !== frame.height) {
        c.width = frame.width;
        c.height = frame.height;
      }
      const ctx = c.getContext('2d');
      if (!ctx) return null;
      ctx.putImageData(
        new ImageData(new Uint8ClampedArray(frame.rgba), frame.width, frame.height),
        0,
        0,
      );
      return c.toDataURL('image/jpeg', 0.85);
    };

    void eng.transport
      .renderThumbnails(
        160,
        Boolean(history?.paperLocked),
        (frames: ThumbnailResult[]) => {
          if (cancelled || frames.length === 0) return;
          const map = stockThumbUrlsRef.current;
          let changed = false;
          for (const frame of frames) {
            const nextUrl = frameToUrl(frame);
            if (!nextUrl) continue;
            const prevUrl = map.get(frame.index);
            if (prevUrl && prevUrl.startsWith('blob:')) {
              URL.revokeObjectURL(prevUrl);
            }
            map.set(frame.index, nextUrl);
            changed = true;
          }
          if (changed) {
            setStockThumbs(new Map(map));
          }
        },
        priorityIndices,
      )
      .then(() => {
        if (!cancelled) {
          for (const entry of eng.manifest.stocks) {
            builtLutsRef.current.add(entry.id);
          }
          builtLutsRef.current.add('direct-scan-standard');
          builtLutsRef.current.add('direct-scan-soft');
        }
      })
      .catch(() => {
        // 取消或切图忽略
      });

    return () => {
      cancelled = true;
      eng.transport.cancelThumbnails();
    };
  }, [sidebarOpen, photoGen, photoMeta, gallery, history?.paperLocked]);

  // ── 打开照片（接入 D-18 `.komo` 自动读写、IndexedDB 降级与 URL `#r=...` 配方套用） ──
  const openPhotoEntry = useCallback(
    async (entry: FilmstripEntry) => {
      const eng = engineRef.current;
      if (!eng) return;

      const { file, key } = entry;
      // 切图第一时间中断上一张图的缩略图批次与未确认裁剪草稿
      eng.transport.cancelThumbnails();
      if (cropSessionRef.current) {
        cropOpGenRef.current++;
        setCropSession(null);
        setCropInfo(null);
        setCropFineGrid(false);
        eng.transport.setCropMode(false);
      }
      activeEntryRef.current = entry;
      activeFingerprintRef.current = null;
      sidecarLockedRef.current = false;
      setSidecarNotSavedReason(null);

      setActiveEntryKey(key);
      setIsOpening(true);
      setOpenError(null);
      setPhotoName(file.name);
      setEmbeddedMs(null);
      setZoomMode('fit');
      panRef.current = { x: 0, y: 0 };
      scaleRef.current = 1;
      setCompareOriginal(false);
      setCompareOriginalLocked(false);
      clearStockThumbs();
      eng.transport.setViewport('fit', 1, 0, 0, false, 'settled');

      try {
        // 1. 优先读取同目录 `<完整文件名>.komo`，否则退回本地 IndexedDB 指纹记录
        let rawSidecarToml: string | null = null;
        const fpPromise = computePhotoFingerprint(file);

        if (entry.dirHandle) {
          try {
            rawSidecarToml = await readDirectorySidecar(entry.dirHandle, file.name);
          } catch (err) {
            // 读取目录 sidecar 发生权限/IO 错误：严禁覆盖（D-18）
            sidecarLockedRef.current = true;
            setSidecarNotSavedReason(
              t('sidecar.unreadable', {
                file: `${file.name}.komo`,
                detail: err instanceof Error ? err.message : String(err),
              }),
            );
          }
        }

        const fingerprint = await fpPromise;
        activeFingerprintRef.current = fingerprint;

        if (rawSidecarToml === null && !sidecarLockedRef.current) {
          const cached = await idbGetSidecar(fingerprint);
          if (cached) {
            rawSidecarToml = cached.toml;
          }
        }

        // 2. 经引擎 parseToml 解析校验 sidecar（不修改历史、精准识别 NewerFormat 与损坏文件）
        let loadedSidecarState: EditState | null = null;
        if (rawSidecarToml !== null) {
          const parsed = await eng.transport.parseToml(rawSidecarToml);
          if (parsed.ok && parsed.state) {
            loadedSidecarState = parsed.state;
          } else {
            // D-18 红线：高版本或损坏文件严禁覆盖，本次编辑不保存并在页头提示
            sidecarLockedRef.current = true;
            if (parsed.errorCode === 'edit.file.newer_format') {
              setSidecarNotSavedReason(
                t('web.sidecar_newer_not_saved', {
                  found: parsed.foundVersion ?? '?',
                  supported: parsed.supportedVersion,
                }),
              );
            } else {
              setSidecarNotSavedReason(t('web.sidecar_corrupt_not_saved'));
            }
          }
        }

        // 3. 打开并上传照片到 GPU（若无 sidecar 则执行入片自动测光作为该照片曝光基准；
        //    RAW 解码完后延后至 resetHistory 一次性以正确初始状态渲染，避免白渲一帧旧状态）
        const res = await eng.openFile(file, {
          autoExpose: loadedSidecarState === null,
          deferRawRender: true,
          onEmbeddedPreview: (meta, ms) => {
            setPhotoMeta(meta);
            setEmbeddedMs(ms);
          },
        });
        if (res.cancelled) return;

        // 4. 确定该照片的初始 EditState 与 paperLocked（刚打开未改动不写文件！）
        let initialState: EditState;
        let paperLocked = false;

        if (loadedSidecarState) {
          await eng.ensureStocksLoaded([
            loadedSidecarState.film.stock,
            loadedSidecarState.print.paper,
            loadedSidecarState.print.bw_paper,
          ]);
          setGallery(eng.gallery);
          initialState = loadedSidecarState;
          const recPaper = await eng.transport.getRecommendedPaper(loadedSidecarState.film.stock);
          paperLocked = loadedSidecarState.print.paper !== recPaper;
        } else {
          const autoEv = res.autoExposureEv ?? 0;
          const pendingRecipe = sharedRecipeRef.current;
          if (pendingRecipe) {
            await eng.ensureStocksLoaded([
              pendingRecipe.state.film.stock,
              pendingRecipe.state.print.paper,
              pendingRecipe.state.print.bw_paper,
            ]);
            setGallery(eng.gallery);
            initialState = {
              ...pendingRecipe.state,
              film: {
                ...pendingRecipe.state.film,
                base_exposure: autoEv,
                exposure: pendingRecipe.hasExposure ? pendingRecipe.state.film.exposure : 0,
              },
            };
            paperLocked = pendingRecipe.hasCustomPaper;
            setSharedRecipe({ ...pendingRecipe, applied: true });
          } else {
            const fresh = cloneDefaultEditState();
            fresh.film.base_exposure = autoEv;
            fresh.film.exposure = 0;
            initialState = fresh;
          }
        }

        const snap = await eng.transport.resetHistory(initialState, paperLocked);
        eng.history = snap;
        liveStateRef.current = snap.state;
        mirrorHistoryRef.current = {
          stack: [snap.state],
          index: 0,
          paperLocked: snap.paperLocked,
        };

        setPhotoMeta(res.meta);
        setEmbeddedMs(res.embeddedPreviewMs);
        setHistory(snap);
        setEditState(snap.state);
        builtLutsRef.current.add(snap.state.film.stock);
        builtLutsRef.current.add(snap.state.print.paper);
        setPhotoGen((g) => g + 1);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setOpenError(msg);
      } finally {
        setIsOpening(false);
      }
    },
    [clearStockThumbs, t],
  );

  // 异步限流提取底部照片条缩略图（最多 3 并发 + 合并刷新；RAW / TIFF 在独立的缩略图 RAW Worker 里逐张排队），避免打开大目录时抢占主图 I/O
  useEffect(() => {
    const pending = entries.filter(
      (e) => e.thumbUrl === null && !requestedFilmstripThumbsRef.current.has(e.key),
    );
    if (pending.length === 0) return;

    for (const entry of pending) {
      requestedFilmstripThumbsRef.current.add(entry.key);
      filmstripQueueRef.current.push(entry);
    }

    const gen = filmstripGenRef.current;
    const thumbUpdates = new Map<string, string>();
    const sidecarUpdates = new Set<string>();
    let flushTimer: number | null = null;

    const flush = () => {
      if (flushTimer !== null) {
        window.clearTimeout(flushTimer);
        flushTimer = null;
      }
      if (gen !== filmstripGenRef.current || (thumbUpdates.size === 0 && sidecarUpdates.size === 0)) {
        return;
      }
      const thumbsSnap = new Map(thumbUpdates);
      const sidecarsSnap = new Set(sidecarUpdates);
      thumbUpdates.clear();
      sidecarUpdates.clear();
      setEntries((prev) =>
        prev.map((item) => {
          const nextThumb = thumbsSnap.get(item.key);
          const nextSidecar = sidecarsSnap.has(item.key);
          if (nextThumb === undefined && !nextSidecar) return item;
          return {
            ...item,
            thumbUrl: nextThumb ?? item.thumbUrl,
            hasSidecar: nextSidecar ? true : item.hasSidecar,
          };
        }),
      );
    };

    const scheduleFlush = () => {
      if (thumbUpdates.size + sidecarUpdates.size >= 4) {
        flush();
      } else if (flushTimer === null) {
        flushTimer = window.setTimeout(flush, 80);
      }
    };

    const CONCURRENCY = 3;
    if (filmstripWorkersRef.current.gen !== gen) filmstripWorkersRef.current = { gen, active: 0 };
    const workers = filmstripWorkersRef.current;
    const runWorker = async () => {
      workers.active++;
      try {
        while (gen === filmstripGenRef.current) {
          const entry = filmstripQueueRef.current.shift();
          if (!entry) break;
          const thumbUrl = await extractFilmstripThumbnail(entry.file);
          if (gen !== filmstripGenRef.current) break;
          if (thumbUrl) {
            thumbUpdates.set(entry.key, thumbUrl);
            scheduleFlush();
          }
          if (!entry.hasSidecar) {
            try {
              const fp = await computePhotoFingerprint(entry.file);
              if (gen !== filmstripGenRef.current) break;
              const exists = await idbHasSidecar(fp);
              if (gen === filmstripGenRef.current && exists) {
                sidecarUpdates.add(entry.key);
                scheduleFlush();
              }
            } catch {
              // ignore
            }
          }
        }
      } finally {
        workers.active--;
        if (workers.active === 0) {
          flush();
        }
      }
    };

    while (workers.active < CONCURRENCY && filmstripQueueRef.current.length > 0) {
      void runWorker();
    }
  }, [entries]);

  useEffect(() => {
    return () => {
      filmstripGenRef.current++;
      filmstripQueueRef.current.length = 0;
    };
  }, []);

  const addFilesAndOpenFirst = useCallback(
    (files: File[], droppedDirName?: string | null) => {
      if (files.length === 0) return;

      const createdEntries: FilmstripEntry[] = files.map((f) => ({
        key: fileEntryKey(f),
        file: f,
        thumbUrl: null,
        hasSidecar: false,
      }));

      if (droppedDirName) {
        filmstripGenRef.current++;
        filmstripQueueRef.current.length = 0;
        requestedFilmstripThumbsRef.current.clear();
        activeDirHandleRef.current = null;
        setDirectoryName(droppedDirName);
        setDirectoryWritable(false);
        setEntries(createdEntries);
      } else {
        setEntries((prev) => {
          const existingKeys = new Set(prev.map((e) => e.key));
          const next = [...prev];
          for (const ent of createdEntries) {
            if (!existingKeys.has(ent.key)) {
              existingKeys.add(ent.key);
              next.push(ent);
            }
          }
          return next;
        });
      }

      void openPhotoEntry(createdEntries[0]);
    },
    [openPhotoEntry],
  );

  // ── 打开本地文件夹（Chrome/Edge 优先 showDirectoryPicker + 旁写 .komo；Safari/Firefox 降级 webkitdirectory） ──
  const handleOpenFolder = useCallback(async () => {
    if (supportsDirectoryPicker()) {
      try {
        const opened = await openDirectoryWithFsAccess();
        if (!opened) return;
        if (opened.items.length === 0) {
          showToast(t('web.folder_empty_toast'));
          return;
        }
        filmstripGenRef.current++;
        filmstripQueueRef.current.length = 0;
        requestedFilmstripThumbsRef.current.clear();
        activeDirHandleRef.current = opened.dirHandle ?? null;
        setDirectoryName(opened.directoryName);
        setDirectoryWritable(opened.writable);

        const nextEntries: FilmstripEntry[] = opened.items.map((item) => ({
          key: fileEntryKey(item.file),
          file: item.file,
          thumbUrl: null,
          hasSidecar: item.hasSidecar,
          dirHandle: item.dirHandle,
        }));
        setEntries(nextEntries);
        showToast(
          opened.writable
            ? t('web.folder_opened_writable', {
                name: opened.directoryName,
                count: nextEntries.length,
              })
            : t('web.folder_opened_readonly', {
                name: opened.directoryName,
                count: nextEntries.length,
              }),
        );
        void openPhotoEntry(nextEntries[0]);
      } catch (err) {
        showToast(
          t('browser.read_failed', { detail: err instanceof Error ? err.message : String(err) }),
        );
      }
      return;
    }

    folderInputRef.current?.click();
  }, [openPhotoEntry, showToast, t]);

  // ── 60 Hz 零父树重渲染滑块预览 & 历史提交 + 自动保存 sidecar ───────────────
  const handlePreviewParam = useCallback((path: NumericParamPath, value: number) => {
    const cur = liveStateRef.current;
    if (!cur) return;
    liveStateRef.current = applyNumericParam(cur, path, value);
    if (previewRafRef.current !== null) return;
    previewRafRef.current = requestAnimationFrame(() => {
      previewRafRef.current = null;
      const latest = liveStateRef.current;
      if (latest) {
        engineRef.current?.transport.previewState(latest);
      }
    });
  }, []);

  const commitState = useCallback(
    async (next: EditState) => {
      const eng = engineRef.current;
      if (!eng) return;
      liveStateRef.current = next;
      setEditState(next);
      const snap = await eng.transport.commitState(next);
      eng.history = snap;
      liveStateRef.current = snap.state;
      const mh = mirrorHistoryRef.current;
      const truncated = mh.stack.slice(0, mh.index + 1);
      truncated.push(snap.state);
      mirrorHistoryRef.current = {
        stack: truncated,
        index: truncated.length - 1,
        paperLocked: snap.paperLocked,
      };
      setHistory(snap);
      setEditState(snap.state);
      void persistCurrentSidecar(snap.state);
    },
    [persistCurrentSidecar],
  );

  const handleCommitParam = useCallback(
    (path: NumericParamPath, value: number) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      const next = applyNumericParam(cur, path, value);
      void commitState(next);
    },
    [commitState],
  );

  const handlePreviewCurve = useCallback((curve: ToneCurve) => {
    const cur = liveStateRef.current;
    if (!cur) return;
    liveStateRef.current = { ...cur, curve };
    if (previewRafRef.current !== null) return;
    previewRafRef.current = requestAnimationFrame(() => {
      previewRafRef.current = null;
      const latest = liveStateRef.current;
      if (latest) {
        engineRef.current?.transport.previewState(latest);
      }
    });
  }, []);

  const handleCommitCurve = useCallback(
    (curve: ToneCurve) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      void commitState({ ...cur, curve });
    },
    [commitState],
  );

  // ── 胶片 / 相纸选择（智能匹配推荐相纸、锁定、黑白双记、冷建微提示） ─────
  const handleSelectStock = useCallback(
    async (tile: StockTile) => {
      const eng = engineRef.current;
      const cur = liveStateRef.current;
      if (!eng || !cur) return;

      const needsLutBuild = !builtLutsRef.current.has(tile.id);
      if (needsLutBuild) {
        setBuildingStockId(tile.id);
        setBuildingStockName(
          tile.direct_scan === 'standard'
            ? t('inspector.direct_neg_scan_standard_full')
            : tile.direct_scan === 'soft'
              ? t('inspector.direct_neg_scan_soft_full')
              : tile.name,
        );
      }

      try {
        await eng.ensureStocksLoaded([tile.id]);
        setGallery(eng.gallery);

        if (tile.kind === 'negative') {
          let nextPaper = cur.print.paper;
          if (!history?.paperLocked) {
            nextPaper = await eng.transport.getRecommendedPaper(tile.id);
            await eng.ensureStocksLoaded([nextPaper]);
            setGallery(eng.gallery);
          }
          await commitState({
            ...cur,
            film: { ...cur.film, stock: tile.id },
            print: { ...cur.print, paper: nextPaper },
          });
          builtLutsRef.current.add(tile.id);
          builtLutsRef.current.add(nextPaper);
        } else if (tile.kind === 'reversal' || tile.kind === 'bw_negative') {
          await commitState({
            ...cur,
            film: { ...cur.film, stock: tile.id },
          });
          builtLutsRef.current.add(tile.id);
        } else if (tile.kind === 'bw_paper') {
          await commitState({
            ...cur,
            print: { ...cur.print, bw_paper: tile.id },
          });
          builtLutsRef.current.add(tile.id);
        } else {
          eng.transport.setPaperLocked(true);
          await commitState({
            ...cur,
            print: { ...cur.print, paper: tile.id },
          });
          builtLutsRef.current.add(tile.id);
        }
      } catch (err) {
        setBuildingStockId(null);
        setBuildingStockName(null);
        console.error('[Komo] 切换胶片/相纸失败：', err);
      }
    },
    [commitState, history?.paperLocked, t],
  );

  // 一键解锁手动锁定的彩色相纸并立即恢复按当前负片自动匹配（与桌面 `unlock_paper` 一致）
  const handleUnlockPaper = useCallback(async () => {
    const eng = engineRef.current;
    const cur = liveStateRef.current;
    if (!eng || !cur || !history?.paperLocked) return;
    try {
      eng.transport.setPaperLocked(false);
      const recPaper = await eng.transport.getRecommendedPaper(cur.film.stock);
      await eng.ensureStocksLoaded([recPaper]);
      setGallery(eng.gallery);
      await commitState({
        ...cur,
        print: { ...cur.print, paper: recPaper },
      });
      showToast(t('inspector.paper_unlocked_toast'));
    } catch (err) {
      console.error('[Komo] 解锁相纸失败：', err);
    }
  }, [commitState, history?.paperLocked, showToast, t]);

  // 单组复位（1:1 对齐桌面端 reset_exposure_wb_section / reset_tone_section / reset_texture_section / reset_print_section）
  const handleResetExposureWbSection = useCallback(() => {
    const cur = liveStateRef.current;
    if (!cur || !specs) return;
    const isBw = getActiveFilmKind(gallery, cur.film.stock) === 'bw_negative';
    void commitState({
      ...cur,
      film: {
        ...cur.film,
        exposure: specs.negativeExposure.default,
        bw_filter: isBw ? 'none' : cur.film.bw_filter,
        temperature: isBw ? cur.film.temperature : specs.wb.default,
        tint: isBw ? cur.film.tint : specs.wb.default,
      },
    });
  }, [commitState, gallery, specs]);

  const handleResetTextureSection = useCallback(() => {
    const cur = liveStateRef.current;
    if (!cur || !specs) return;
    void commitState({
      ...cur,
      vignette: DEFAULT_EDIT_STATE.vignette,
      grain: { ...DEFAULT_EDIT_STATE.grain },
      film: {
        ...cur.film,
        halation: specs.halation.default,
      },
    });
  }, [commitState, specs]);

  const handleResetToneSection = useCallback(() => {
    const cur = liveStateRef.current;
    if (!cur) return;
    const isBw = getActiveFilmKind(gallery, cur.film.stock) === 'bw_negative';
    void commitState({
      ...cur,
      tone: isBw
        ? { ...cur.tone, highlights: 0, shadows: 0 }
        : { contrast: 0, highlights: 0, shadows: 0, saturation: 0, color_depth: 0 },
    });
  }, [commitState, gallery]);

  const handleResetCurveSection = useCallback(() => {
    const cur = liveStateRef.current;
    if (!cur) return;
    const isBw = getActiveFilmKind(gallery, cur.film.stock) === 'bw_negative';
    void commitState({
      ...cur,
      curve: isBw ? resetCurveChannel(cur.curve, 'rgb') : createDefaultToneCurve(),
    });
  }, [commitState, gallery]);

  const handleResetPrintSection = useCallback(() => {
    const cur = liveStateRef.current;
    if (!cur || !specs) return;
    const isBw = getActiveFilmKind(gallery, cur.film.stock) === 'bw_negative';
    const hasSurface = supportsPrintSurface(gallery, cur);
    void commitState({
      ...cur,
      print: {
        ...cur.print,
        surface: hasSurface ? 'clean' : cur.print.surface,
        exposure: specs.printExposure.default,
        bw_grade: isBw ? specs.grade.default : cur.print.bw_grade,
        cyan: isBw ? cur.print.cyan : specs.filter.default,
        magenta: isBw ? cur.print.magenta : specs.filter.default,
        yellow: isBw ? cur.print.yellow : specs.filter.default,
      },
    });
  }, [commitState, gallery, specs]);

  // ── 分段胶囊参数（颗粒粗糙度/尺寸 / 黑白镜头滤镜 / 纸面质感） ─────────────────────────
  const handleGrainRoughnessChange = useCallback(
    (roughness: EditState['grain']['roughness']) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      const prevGrain = cur.grain ?? DEFAULT_EDIT_STATE.grain;
      if (prevGrain.roughness !== roughness) {
        void commitState({ ...cur, grain: { ...prevGrain, roughness } });
      }
    },
    [commitState],
  );

  const handleGrainSizeChange = useCallback(
    (size: EditState['grain']['size']) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      const prevGrain = cur.grain ?? DEFAULT_EDIT_STATE.grain;
      if (prevGrain.size !== size) {
        void commitState({ ...cur, grain: { ...prevGrain, size } });
      }
    },
    [commitState],
  );


  const handleBwFilterChange = useCallback(
    (bw_filter: EditState['film']['bw_filter']) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      void commitState({ ...cur, film: { ...cur.film, bw_filter } });
    },
    [commitState],
  );

  const handleSurfaceChange = useCallback(
    (surface: EditState['print']['surface']) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      void commitState({ ...cur, print: { ...cur.print, surface } });
    },
    [commitState],
  );

  const handleBorderStyleChange = useCallback(
    (style: EditState['border']['style']) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      void commitState({ ...cur, border: { ...cur.border, style } });
    },
    [commitState],
  );

  const handleBorderPaperToneChange = useCallback(
    (paper_tone: EditState['border']['paper_tone']) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      void commitState({ ...cur, border: { ...cur.border, paper_tone } });
    },
    [commitState],
  );

  const handleBorderInnerBlackChange = useCallback(
    (inner_black: boolean) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      void commitState({ ...cur, border: { ...cur.border, inner_black } });
    },
    [commitState],
  );

  const handleResetBorderSection = useCallback(() => {
    const cur = liveStateRef.current;
    if (!cur) return;
    void commitState({
      ...cur,
      border: { ...DEFAULT_EDIT_STATE.border },
    });
  }, [commitState]);

  const handleVignetteChange = useCallback(
    (vignette: EditState['vignette']) => {
      const cur = liveStateRef.current;
      if (cur && cur.vignette !== vignette) void commitState({ ...cur, vignette });
    },
    [commitState],
  );

  const handleDateStampModeChange = useCallback(
    (mode: EditState['date_stamp']['mode']) => {
      const cur = liveStateRef.current;
      if (!cur || cur.date_stamp?.mode === mode) return;
      void commitState({
        ...cur,
        date_stamp: { mode },
      });
    },
    [commitState],
  );

  const handleResetDateStampSection = useCallback(() => {
    const cur = liveStateRef.current;
    if (!cur || cur.date_stamp?.mode === 'off') return;
    void commitState({
      ...cur,
      date_stamp: { ...DEFAULT_EDIT_STATE.date_stamp },
    });
  }, [commitState]);

  // ── 撤销 / 重做 / 拷贝 / 粘贴（保留测光、曝光与构图）/ 全部复位 ──
  const handleUndo = useCallback(async () => {
    const eng = engineRef.current;
    if (cropSessionRef.current) {
      // 裁剪模式中撤销安全退出草稿，不误删已有历史步
      const sess = cropSessionRef.current;
      cropOpGenRef.current++;
      setCropSession(null);
      setCropInfo(null);
      setCropFineGrid(false);
      if (sess.restoreInspectorClosed) setInspectorOpen(false);
      if (eng) {
        liveStateRef.current = sess.entryState;
        eng.transport.previewState(sess.entryState);
        eng.transport.setCropMode(false);
      }
      return;
    }
    if (!eng || !history?.canUndo) return;
    const snap = await eng.transport.undo();
    eng.history = snap;
    liveStateRef.current = snap.state;
    mirrorHistoryRef.current.index = Math.max(0, mirrorHistoryRef.current.index - 1);
    mirrorHistoryRef.current.paperLocked = snap.paperLocked;
    setHistory(snap);
    setEditState(snap.state);
    void persistCurrentSidecar(snap.state);
  }, [history?.canUndo, persistCurrentSidecar]);

  const handleRedo = useCallback(async () => {
    if (cropSessionRef.current) return;
    const eng = engineRef.current;
    if (!eng || !history?.canRedo) return;
    const snap = await eng.transport.redo();
    eng.history = snap;
    liveStateRef.current = snap.state;
    mirrorHistoryRef.current.index = Math.min(
      mirrorHistoryRef.current.stack.length - 1,
      mirrorHistoryRef.current.index + 1,
    );
    mirrorHistoryRef.current.paperLocked = snap.paperLocked;
    setHistory(snap);
    setEditState(snap.state);
    void persistCurrentSidecar(snap.state);
  }, [history?.canRedo, persistCurrentSidecar]);

  // 套用剪贴板粘贴的外部 TOML 状态：保留当前照片的负片曝光、测光基准与构图（对齐 D-37、D-46）
  const applyExternalState = useCallback(
    async (incoming: EditState) => {
      const eng = engineRef.current;
      const cur = liveStateRef.current;
      if (!eng || !cur) return;

      await eng.ensureStocksLoaded([
        incoming.film.stock,
        incoming.print.paper,
        incoming.print.bw_paper,
      ]);
      setGallery(eng.gallery);

      const merged = await eng.transport.applyStyle(cur, incoming);
      const recPaper = await eng.transport.getRecommendedPaper(merged.film.stock);
      eng.transport.setPaperLocked(merged.print.paper !== recPaper);
      await commitState(merged);
    },
    [commitState],
  );

  const handleCopySettings = useCallback(async () => {
    if (cropSessionRef.current) return;
    const eng = engineRef.current;
    const cur = liveStateRef.current;
    if (!eng || !cur || !photoMeta) return;
    try {
      const styleCopy = await eng.transport.stripStateForStyleCopy(cur);
      const toml = await eng.transport.stateToToml(styleCopy);
      await navigator.clipboard.writeText(toml);
      showToast(t('clipboard.copied'));
    } catch {
      showToast(t('web.copy_clipboard_denied'));
    }
  }, [photoMeta, showToast, t]);

  const handlePasteSettings = useCallback(async () => {
    const eng = engineRef.current;
    if (!eng || !photoMeta) return;
    if (cropSessionRef.current) {
      const sess = cropSessionRef.current;
      cropOpGenRef.current++;
      setCropSession(null);
      setCropInfo(null);
      setCropFineGrid(false);
      if (sess.restoreInspectorClosed) setInspectorOpen(false);
      liveStateRef.current = sess.entryState;
      eng.transport.previewState(sess.entryState);
      eng.transport.setCropMode(false);
    }
    let text = '';
    try {
      text = await navigator.clipboard.readText();
    } catch {
      showToast(t('web.paste_clipboard_denied'));
      return;
    }
    if (!text.trim()) {
      showToast(t('clipboard.empty'));
      return;
    }
    try {
      const parsed = await eng.transport.parseToml(text);
      if (!parsed.ok || !parsed.state) {
        if (parsed.errorCode === 'edit.file.newer_format') {
          showToast(
            t('clipboard.newer', {
              found: parsed.foundVersion ?? '?',
              supported: parsed.supportedVersion,
            }),
          );
        } else {
          showToast(t('clipboard.invalid', { detail: parsed.message ?? '' }));
        }
        return;
      }
      await applyExternalState(parsed.state);
      showToast(t('clipboard.pasted'));
    } catch (err) {
      showToast(
        t('clipboard.invalid', { detail: err instanceof Error ? err.message : String(err) }),
      );
    }
  }, [photoMeta, applyExternalState, showToast, t]);

  // ── 构图有效尺寸与含边框输出画布尺寸（100% 源自共享引擎 komo-core） ────────
  useEffect(() => {
    const eng = engineRef.current;
    const state = cropSession ? cropSession.draft : editState;
    if (!eng || !photoMeta || !state) {
      setCanvasDims(null);
      return;
    }
    let cancelled = false;
    void eng.transport
      .effectiveCanvasSize(photoMeta.width, photoMeta.height, state)
      .then((dims) => {
        if (!cancelled) setCanvasDims(dims);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [photoMeta, editState, cropSession]);

  // ── 裁剪模式完整交互操作（EDIT-01，D-46） ─────────────────────────────────
  const handleEnterCrop = useCallback(() => {
    const eng = engineRef.current;
    const cur = liveStateRef.current;
    if (!eng || !cur || !photoMeta || cropSessionRef.current) return;

    const entryState: EditState = {
      ...cur,
      composition: cloneComposition(cur.composition),
    };
    const draft: EditState = {
      ...cur,
      composition: cloneComposition(cur.composition),
    };
    const restoreInspectorClosed = !inspectorOpen;
    if (!inspectorOpen) setInspectorOpen(true);

    setCompareOriginal(false);
    setCompareOriginalLocked(false);
    setCropFineGrid(false);
    setCropSession({ entryState, draft, restoreInspectorClosed });
    const gen = ++cropOpGenRef.current;
    void eng.transport
      .cropInfo(photoMeta.width, photoMeta.height, draft.composition)
      .then((info) => {
        if (cropOpGenRef.current === gen) setCropInfo(info);
      })
      .catch(() => {});
    eng.transport.previewState(draft);
    eng.transport.setCropMode(true);
  }, [photoMeta, inspectorOpen]);

  const handleCancelCrop = useCallback(() => {
    const sess = cropSessionRef.current;
    if (!sess) return;
    const eng = engineRef.current;
    cropOpGenRef.current++;
    cropDragHandleRef.current = null;
    cropDragStartRef.current = null;
    cropDragPendingRef.current = null;
    cropPendingZoomRef.current = null;
    cropPendingPanRef.current = null;
    setCropSession(null);
    setCropInfo(null);
    setCropFineGrid(false);
    if (sess.restoreInspectorClosed) setInspectorOpen(false);
    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }
    if (eng) {
      liveStateRef.current = sess.entryState;
      eng.transport.previewState(sess.entryState);
      eng.transport.setCropMode(false);
    }
  }, []);

  const handleConfirmCrop = useCallback(async () => {
    const sess = cropSessionRef.current;
    if (!sess) return;
    const eng = engineRef.current;
    cropOpGenRef.current++;
    cropDragHandleRef.current = null;
    cropDragStartRef.current = null;
    cropDragPendingRef.current = null;
    cropPendingZoomRef.current = null;
    cropPendingPanRef.current = null;
    setCropSession(null);
    setCropInfo(null);
    setCropFineGrid(false);
    if (sess.restoreInspectorClosed) setInspectorOpen(false);
    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }
    if (!eng) return;

    const finalState = sess.draft;
    eng.transport.setCropMode(false);
    // 确认后自动复位至适应视口（与桌面 confirm_crop 一致）
    setZoomMode('fit');
    zoomModeRef.current = 'fit';
    setViewportResetSeq((n) => n + 1);
    panRef.current = { x: 0, y: 0 };
    scaleRef.current = 1;
    eng.transport.setViewport('fit', 1, 0, 0, false, 'settled');
    await commitState(finalState);
  }, [commitState]);

  const handleToggleCropMode = useCallback(() => {
    const sess = cropSessionRef.current;
    if (!sess) {
      handleEnterCrop();
      return;
    }
    const changed =
      JSON.stringify(sess.draft.composition) !== JSON.stringify(sess.entryState.composition);
    if (changed) {
      void handleConfirmCrop();
    } else {
      handleCancelCrop();
    }
  }, [handleEnterCrop, handleConfirmCrop, handleCancelCrop]);

  const handleCropReset = useCallback(() => {
    const sess = cropSessionRef.current;
    const eng = engineRef.current;
    if (!sess || !eng || !photoMeta) return;
    const nextComp = cloneComposition();
    const nextDraft: EditState = { ...sess.draft, composition: nextComp };
    setCropSession({ ...sess, draft: nextDraft });
    setCropFineGrid(false);
    const gen = ++cropOpGenRef.current;
    void eng.transport
      .cropInfo(photoMeta.width, photoMeta.height, nextComp)
      .then((info) => {
        if (cropOpGenRef.current === gen) setCropInfo(info);
      })
      .catch(() => {});
    eng.transport.previewState(nextDraft);
    eng.transport.setCropViewRect(null);
    eng.transport.requestRender('settled');
  }, [photoMeta]);

  const handleCropAspect = useCallback(
    (preset: AspectPresetId) => {
      const sess = cropSessionRef.current;
      const eng = engineRef.current;
      if (!sess || !eng || !photoMeta) return;
      const gen = ++cropOpGenRef.current;
      void eng.transport
        .cropSetAspect(photoMeta.width, photoMeta.height, sess.draft.composition, preset)
        .then((res) => {
          if (cropOpGenRef.current !== gen || !cropSessionRef.current) return;
          setCropInfo(res.info);
          setCropSession((prev) =>
            prev ? { ...prev, draft: { ...prev.draft, composition: res.composition } } : null,
          );
          eng.transport.setCropViewRect(res.info.cropRect);
        })
        .catch(() => {});
    },
    [photoMeta],
  );

  const handleCropOrientation = useCallback(
    (wantLandscape: boolean) => {
      const sess = cropSessionRef.current;
      const eng = engineRef.current;
      if (!sess || !eng || !photoMeta) return;
      const gen = ++cropOpGenRef.current;
      void eng.transport
        .cropSetOrientation(
          photoMeta.width,
          photoMeta.height,
          sess.draft.composition,
          wantLandscape,
        )
        .then((res) => {
          if (cropOpGenRef.current !== gen || !cropSessionRef.current) return;
          setCropInfo(res.info);
          setCropSession((prev) =>
            prev ? { ...prev, draft: { ...prev.draft, composition: res.composition } } : null,
          );
          eng.transport.setCropViewRect(res.info.cropRect);
        })
        .catch(() => {});
    },
    [photoMeta],
  );

  const handleCropRotate = useCallback(
    (clockwise: boolean) => {
      const sess = cropSessionRef.current;
      const eng = engineRef.current;
      if (!sess || !eng || !photoMeta) return;
      const gen = ++cropOpGenRef.current;
      void eng.transport
        .cropRotate(photoMeta.width, photoMeta.height, sess.draft.composition, clockwise)
        .then((res) => {
          if (cropOpGenRef.current !== gen || !cropSessionRef.current) return;
          const nextDraft: EditState = {
            ...cropSessionRef.current.draft,
            composition: res.composition,
          };
          setCropInfo(res.info);
          setCropSession((prev) => (prev ? { ...prev, draft: nextDraft } : null));
          eng.transport.previewState(nextDraft);
          eng.transport.setCropViewRect(res.info.cropRect);
          eng.transport.requestRender('settled');
        })
        .catch(() => {});
    },
    [photoMeta],
  );

  const handleCropToggleMirror = useCallback(() => {
    const sess = cropSessionRef.current;
    const eng = engineRef.current;
    if (!sess || !eng || !photoMeta) return;
    const gen = ++cropOpGenRef.current;
    void eng.transport
      .cropToggleMirror(photoMeta.width, photoMeta.height, sess.draft.composition)
      .then((res) => {
        if (cropOpGenRef.current !== gen || !cropSessionRef.current) return;
        const nextDraft: EditState = {
          ...cropSessionRef.current.draft,
          composition: res.composition,
        };
        setCropInfo(res.info);
        setCropSession((prev) => (prev ? { ...prev, draft: nextDraft } : null));
        eng.transport.previewState(nextDraft);
        eng.transport.setCropViewRect(res.info.cropRect);
        eng.transport.requestRender('settled');
      })
      .catch(() => {});
  }, [photoMeta]);

  const handleCropStraightenPreview = useCallback(
    (deg: number) => {
      const sess = cropSessionRef.current;
      const eng = engineRef.current;
      if (!sess || !eng || !photoMeta) return;
      const nextComp: Composition = {
        ...sess.draft.composition,
        straighten_degrees: deg,
      };
      const nextDraft: EditState = { ...sess.draft, composition: nextComp };
      setCropFineGrid(true);
      setCropSession((prev) => (prev ? { ...prev, draft: nextDraft } : null));
      const gen = ++cropOpGenRef.current;
      void eng.transport
        .cropInfo(photoMeta.width, photoMeta.height, nextComp)
        .then((info) => {
          if (cropOpGenRef.current === gen) {
            setCropInfo(info);
            eng.transport.setCropViewRect(info.cropRect);
          }
        })
        .catch(() => {});
      eng.transport.previewState(nextDraft);
    },
    [photoMeta],
  );

  const handleCropStraightenCommit = useCallback(
    (deg: number) => {
      const sess = cropSessionRef.current;
      const eng = engineRef.current;
      if (!sess || !eng || !photoMeta) return;
      const nextComp: Composition = {
        ...sess.draft.composition,
        straighten_degrees: deg,
      };
      const nextDraft: EditState = { ...sess.draft, composition: nextComp };
      setCropFineGrid(false);
      setCropSession((prev) => (prev ? { ...prev, draft: nextDraft } : null));
      const gen = ++cropOpGenRef.current;
      void eng.transport
        .cropInfo(photoMeta.width, photoMeta.height, nextComp)
        .then((info) => {
          if (cropOpGenRef.current === gen) {
            setCropInfo(info);
            eng.transport.setCropViewRect(info.cropRect);
          }
        })
        .catch(() => {});
      eng.transport.previewState(nextDraft);
      eng.transport.requestRender('settled');
    },
    [photoMeta],
  );

  const cropDragHandleRef = useRef<CropHandle | null>(null);
  const cropTransformInFlightRef = useRef(false);
  const cropPendingZoomRef = useRef<{ factor: number; anchorX: number; anchorY: number } | null>(
    null,
  );
  const cropPendingPanRef = useRef<{ du: number; dv: number } | null>(null);

  const handleCropViewRectChange = useCallback((rect: [number, number, number, number] | null) => {
    engineRef.current?.transport.setCropViewRect(rect);
  }, []);

  const flushCropTransform = useCallback(() => {
    if (cropTransformInFlightRef.current) return;
    const eng = engineRef.current;
    const sess = cropSessionRef.current;
    if (!eng || !sess || !photoMeta) {
      cropPendingZoomRef.current = null;
      cropPendingPanRef.current = null;
      return;
    }
    const zoomReq = cropPendingZoomRef.current;
    const panReq = cropPendingPanRef.current;
    if (!zoomReq && !panReq) return;

    cropTransformInFlightRef.current = true;
    const gen = cropOpGenRef.current;
    const op = zoomReq
      ? (() => {
          cropPendingZoomRef.current = null;
          return eng.transport.cropApplyZoom(
            photoMeta.width,
            photoMeta.height,
            sess.draft.composition,
            zoomReq.factor,
            zoomReq.anchorX,
            zoomReq.anchorY,
          );
        })()
      : (() => {
          cropPendingPanRef.current = null;
          return eng.transport.cropApplyDrag(
            photoMeta.width,
            photoMeta.height,
            sess.draft.composition,
            'move',
            panReq!.du,
            panReq!.dv,
          );
        })();

    void op
      .then((res) => {
        if (cropOpGenRef.current === gen && cropSessionRef.current) {
          setCropInfo(res.info);
          setCropSession((prev) =>
            prev ? { ...prev, draft: { ...prev.draft, composition: res.composition } } : null,
          );
          eng.transport.setCropViewRect(res.info.cropRect);
        }
      })
      .catch(() => {})
      .finally(() => {
        cropTransformInFlightRef.current = false;
        if (cropPendingZoomRef.current || cropPendingPanRef.current) {
          flushCropTransform();
        }
      });
  }, [photoMeta]);

  const handleCropZoom = useCallback(
    (factor: number, anchorX: number, anchorY: number) => {
      if (!cropSessionRef.current) return;
      const prev = cropPendingZoomRef.current;
      cropPendingZoomRef.current = prev
        ? { factor: prev.factor * factor, anchorX, anchorY }
        : { factor, anchorX, anchorY };
      flushCropTransform();
    },
    [flushCropTransform],
  );

  const handleCropPan = useCallback(
    (du: number, dv: number) => {
      if (!cropSessionRef.current) return;
      const prev = cropPendingPanRef.current;
      cropPendingPanRef.current = prev
        ? { du: prev.du + du, dv: prev.dv + dv }
        : { du, dv };
      flushCropTransform();
    },
    [flushCropTransform],
  );

  const flushCropDrag = useCallback(() => {
    if (cropDragInFlightRef.current) return;
    const pending = cropDragPendingRef.current;
    const startComp = cropDragStartRef.current;
    const eng = engineRef.current;
    if (!pending || !startComp || !eng || !photoMeta) return;
    cropDragPendingRef.current = null;
    cropDragInFlightRef.current = true;
    const gen = cropOpGenRef.current;
    void eng.transport
      .cropApplyDrag(
        photoMeta.width,
        photoMeta.height,
        startComp,
        pending.handle,
        pending.du,
        pending.dv,
      )
      .then((res) => {
        if (cropOpGenRef.current === gen && cropSessionRef.current) {
          setCropInfo(res.info);
          setCropSession((prev) =>
            prev ? { ...prev, draft: { ...prev.draft, composition: res.composition } } : null,
          );
          if (pending.handle === 'move') {
            eng.transport.setCropViewRect(res.info.cropRect);
          }
        }
      })
      .catch(() => {})
      .finally(() => {
        cropDragInFlightRef.current = false;
        if (cropDragPendingRef.current) flushCropDrag();
      });
  }, [photoMeta]);

  const handleCropDragStart = useCallback((handle: CropHandle) => {
    const sess = cropSessionRef.current;
    if (!sess) return;
    cropDragHandleRef.current = handle;
    cropDragStartRef.current = cloneComposition(sess.draft.composition);
    cropDragPendingRef.current = null;
    cropPendingZoomRef.current = null;
    cropPendingPanRef.current = null;
  }, []);

  const handleCropDragDelta = useCallback(
    (handle: CropHandle, du: number, dv: number) => {
      if (!cropDragStartRef.current) return;
      cropDragPendingRef.current = { handle, du, dv };
      flushCropDrag();
    },
    [flushCropDrag],
  );

  const handleCropDragEnd = useCallback(() => {
    cropDragHandleRef.current = null;
    cropDragStartRef.current = null;
    cropDragPendingRef.current = null;
  }, []);

  const handleResetAll = useCallback(async () => {
    if (cropSessionRef.current) {
      handleCropReset();
      return;
    }
    const eng = engineRef.current;
    if (!eng || !photoMeta) return;
    const snap = await eng.transport.resetAll();
    eng.history = snap;
    liveStateRef.current = snap.state;
    const mh = mirrorHistoryRef.current;
    const truncated = mh.stack.slice(0, mh.index + 1);
    truncated.push(snap.state);
    mirrorHistoryRef.current = {
      stack: truncated,
      index: truncated.length - 1,
      paperLocked: snap.paperLocked,
    };
    setHistory(snap);
    setEditState(snap.state);
    void persistCurrentSidecar(snap.state);
    showToast(t('editor.reset_done'));
  }, [photoMeta, persistCurrentSidecar, showToast, t, handleCropReset]);

  // ── 视口缩放、平移、原图对比与 Surface 尺寸同步 ───────────────────────────
  const handleSetZoomMode = useCallback((mode: ZoomMode) => {
    setZoomMode(mode);
    zoomModeRef.current = mode;
    setViewportResetSeq((n) => n + 1);
    panRef.current = { x: 0, y: 0 };
    scaleRef.current = 1;
    engineRef.current?.transport.setViewport(mode, 1, 0, 0, compareOriginalRef.current, 'settled');
  }, []);

  // 观片舱的拖动、捏合与滚轮缩放：高频调用，只在模式切换（适应 / 100% / 自由倍率）时才更新 React 状态
  const handleViewportChange = useCallback(
    (mode: ZoomMode, scale: number, panX: number, panY: number, phase: RenderPhase) => {
      panRef.current = { x: panX, y: panY };
      scaleRef.current = scale;
      if (zoomModeRef.current !== mode) {
        zoomModeRef.current = mode;
        setZoomMode(mode);
      }
      engineRef.current?.transport.setViewport(
        mode,
        scale,
        panX,
        panY,
        compareOriginalRef.current,
        phase,
      );
    },
    [],
  );

  const handleStageBackdrop = useCallback((r: number, g: number, b: number, fitPadding: number) => {
    stageBackdropRef.current = [r, g, b, fitPadding];
    engineRef.current?.transport.setStageBackdrop(r, g, b, fitPadding);
  }, []);

  const handleCompareOriginalChange = useCallback((active: boolean) => {
    setCompareOriginal(active);
    engineRef.current?.transport.setViewport(
      zoomModeRef.current,
      scaleRef.current,
      panRef.current.x,
      panRef.current.y,
      active,
      'settled',
    );
  }, []);

  const handleToggleCompareOriginalLock = useCallback(() => {
    if (!photoMeta) return;
    const next = !compareOriginalLockedRef.current;
    setCompareOriginalLocked(next);
    handleCompareOriginalChange(next);
  }, [photoMeta, handleCompareOriginalChange]);

  const handleUnlockCompareOriginal = useCallback(() => {
    setCompareOriginalLocked(false);
    handleCompareOriginalChange(false);
  }, [handleCompareOriginalChange]);

  const handleZoomStep = useCallback((factor: number) => {
    if (!photoMeta) return;
    setZoomStepReq((prev) => ({ seq: prev.seq + 1, factor }));
  }, [photoMeta]);

  const handleCanvasResize = useCallback((physW: number, physH: number) => {
    engineRef.current?.transport.resize(physW, physH);
  }, []);

  // ── 完整无限制成品导出（同步用户手势内弹 showSaveFilePicker → 流式写盘 / Blob 降级） ──
  const handleConfirmExport = useCallback(
    async (format: ExportFormat, space: ExportSpace, jpegQuality: number) => {
      const eng = engineRef.current;
      if (!eng || !photoMeta || photoMeta.isEmbeddedPreview) return;
      if (isExporting) {
        showToast(t('export.already_running'));
        return;
      }

      const defaultName = suggestedExportName(photoName, format);
      let fileHandle: FsFileHandle | null = null;

      // 关键（WEB-02）：必须在点击按钮的同步用户手势内立刻调用 showSaveFilePicker，避免异步渲染后触发 SecurityError
      try {
        const picked = await pickExportFileHandle(defaultName, format);
        if (picked === null) {
          // 用户主动取消了保存对话框，保留导出弹窗或直接退出不启动渲染
          return;
        }
        if (picked !== 'unsupported') {
          fileHandle = picked;
        }
      } catch (err) {
        showToast(
          t('export.failed', { detail: err instanceof Error ? err.message : String(err) }),
        );
        return;
      }

      // 拿到保存句柄（或降级下载模式）后立即关闭模态框，滑入非阻塞内嵌进度条
      setExportDialogOpen(false);
      const outName = fileHandle?.name || defaultName;
      const mime = format === 'jpeg8' ? 'image/jpeg' : 'image/tiff';

      exportCancelledRef.current = false;
      setIsExporting(true);
      setExportFileName(outName);
      setExportProgress({ completedTiles: 0, totalTiles: 0 });

      try {
        const bytes = await eng.transport.exportPhoto(format, space, jpegQuality, 1024, (p) => {
          setExportProgress(p);
        });

        if (!bytes || exportCancelledRef.current) {
          showToast(t('export.cancelled'));
          return;
        }

        if (fileHandle) {
          const writable = await fileHandle.createWritable();
          try {
            if (exportCancelledRef.current) {
              await writable.abort?.();
              showToast(t('export.cancelled'));
              return;
            }
            const copy = new Uint8Array(bytes.byteLength);
            copy.set(bytes);
            await writable.write(copy);
            await writable.close();
          } catch (writeErr) {
            try {
              await writable.abort?.();
            } catch {
              // ignore abort error
            }
            throw writeErr;
          }
          showToast(t('export.completed', { name: outName }));
        } else {
          const copy = new Uint8Array(bytes.byteLength);
          copy.set(bytes);
          const blob = new Blob([copy], { type: mime });
          const url = URL.createObjectURL(blob);
          const a = document.createElement('a');
          a.href = url;
          a.download = outName;
          a.click();
          window.setTimeout(() => URL.revokeObjectURL(url), 10_000);
          showToast(t('export.completed', { name: outName }));
        }
      } catch (err) {
        showToast(
          t('export.failed', { detail: err instanceof Error ? err.message : String(err) }),
        );
      } finally {
        setIsExporting(false);
        setExportProgress(null);
      }
    },
    [isExporting, photoMeta, photoName, showToast, t],
  );

  const handleCancelExport = useCallback(() => {
    exportCancelledRef.current = true;
    engineRef.current?.transport.cancelExport();
  }, []);

  // ── 面板沉浸切换（Tab / Shift+Tab）与全套键盘快捷键（含 ⌘E / ⌘+ / ⌘- / Z / Y） ──
  const toggleZenPanels = useCallback(() => {
    if (sidebarOpen || filmstripOpen) {
      preZenPanelsRef.current = { sidebar: sidebarOpen, filmstrip: filmstripOpen };
      setSidebarOpen(false);
      setFilmstripOpen(false);
    } else {
      const prev = preZenPanelsRef.current ?? { sidebar: true, filmstrip: true };
      setSidebarOpen(prev.sidebar);
      setFilmstripOpen(prev.filmstrip);
    }
  }, [sidebarOpen, filmstripOpen]);

  const toggleAllPanels = useCallback(() => {
    if (sidebarOpen || filmstripOpen || inspectorOpen) {
      preShiftTabPanelsRef.current = {
        sidebar: sidebarOpen,
        filmstrip: filmstripOpen,
        inspector: inspectorOpen,
      };
      setSidebarOpen(false);
      setFilmstripOpen(false);
      setInspectorOpen(false);
    } else {
      const prev = preShiftTabPanelsRef.current ?? {
        sidebar: true,
        filmstrip: true,
        inspector: true,
      };
      setSidebarOpen(prev.sidebar);
      setFilmstripOpen(prev.filmstrip);
      setInspectorOpen(prev.inspector);
    }
  }, [sidebarOpen, filmstripOpen, inspectorOpen]);

  // 按当前排序与 RAW+JPG 合并规则派生照片条可见列表（与桌面 `visible_entry_indices` 1:1 一致）
  const visibleEntries = useMemo(() => {
    const rawStems = new Set<string>();
    if (settings.dedupRawJpg) {
      for (const item of entries) {
        const tag = fileFormatTag(item.file.name);
        if (tag === 'RAW' || tag === 'DNG') {
          const stem = item.file.name.replace(/\.[^.]+$/, '').toLowerCase();
          rawStems.add(stem);
        }
      }
    }
    const filtered = settings.dedupRawJpg
      ? entries.filter((item) => {
          const tag = fileFormatTag(item.file.name);
          if (tag !== 'JPG') return true;
          const stem = item.file.name.replace(/\.[^.]+$/, '').toLowerCase();
          return !rawStems.has(stem);
        })
      : [...entries];
    filtered.sort((a, b) => {
      if (settings.filmstripSortByTime) {
        const diff = a.file.lastModified - b.file.lastModified;
        if (diff !== 0) return diff;
      }
      return a.file.name.localeCompare(b.file.name, undefined, {
        numeric: true,
        sensitivity: 'base',
      });
    });
    return filtered;
  }, [entries, settings.dedupRawJpg, settings.filmstripSortByTime]);

  const navigateFilmstrip = useCallback(
    (delta: -1 | 1) => {
      if (visibleEntries.length < 2) return;
      const curIdx = visibleEntries.findIndex((e) => e.key === activeEntryKey);
      // 到第一张或最后一张就停（和桌面端一致，不首尾循环）。
      const nextIdx = curIdx < 0 ? 0 : curIdx + delta;
      if (nextIdx < 0 || nextIdx >= visibleEntries.length) return;
      const target = visibleEntries[nextIdx];
      if (target) void openPhotoEntry(target);
    },
    [visibleEntries, activeEntryKey, openPhotoEntry],
  );

  const canExport = Boolean(photoMeta && !photoMeta.isEmbeddedPreview && !openError);

  useEffect(() => {
    if (showMobileGuide || webGpuUnsupported) return;

    const isTypingTarget = (el: EventTarget | null) => {
      if (!(el instanceof HTMLElement)) return false;
      const tag = el.tagName;
      return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || el.isContentEditable;
    };

    const isArrowHandledByControl = (el: EventTarget | null) => {
      if (!(el instanceof HTMLElement)) return false;
      const role = el.getAttribute('role');
      return (
        role === 'slider' ||
        role === 'radio' ||
        role === 'tab' ||
        el.tagName === 'CANVAS'
      );
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (exportDialogOpen || settingsDialogOpen || aboutDialogOpen) {
        return;
      }
      if (isTypingTarget(e.target)) return;

      const mod = e.metaKey || e.ctrlKey;
      const key = e.key.toLowerCase();

      // 裁剪模式专属焦点安全快捷键（Enter 确认、Esc 取消、C 切换，阻断原图/缩放/切图冲突）
      if (cropSessionRef.current) {
        if (!mod && !e.altKey) {
          if (e.key === 'Enter' && !e.shiftKey && !e.repeat) {
            e.preventDefault();
            void handleConfirmCrop();
            return;
          }
          if (e.key === 'Escape') {
            e.preventDefault();
            handleCancelCrop();
            if (document.activeElement instanceof HTMLElement) {
              document.activeElement.blur();
            }
            return;
          }
          if (key === 'c' && !e.shiftKey && !e.repeat) {
            e.preventDefault();
            handleToggleCropMode();
            return;
          }
          if (
            e.key === '\\' ||
            key === 'y' ||
            key === 'z' ||
            e.key === 'ArrowLeft' ||
            e.key === 'ArrowRight' ||
            e.key === 'Tab'
          ) {
            return;
          }
        }
        if (mod && (key === '0' || key === '1' || e.key === '=' || e.key === '+' || e.key === '-')) {
          e.preventDefault();
          if (key === '0') {
            handleCropZoom(1e-4, 0.5, 0.5);
          } else if (e.key === '=' || e.key === '+') {
            handleCropZoom(1.25, 0.5, 0.5);
          } else if (e.key === '-') {
            handleCropZoom(0.8, 0.5, 0.5);
          }
          return;
        }
      }

      if (key === 'c' && !mod && !e.altKey && !e.shiftKey && !e.repeat) {
        if (photoMeta) {
          e.preventDefault();
          handleToggleCropMode();
        }
        return;
      }

      if (e.key === '\\' && !mod && !e.altKey && !e.shiftKey) {
        if (photoMeta && !compareOriginalLockedRef.current && !compareOriginalRef.current) {
          e.preventDefault();
          handleCompareOriginalChange(true);
        }
        return;
      }

      if (key === 'y' && !mod && !e.altKey && !e.shiftKey && !e.repeat) {
        if (photoMeta) {
          e.preventDefault();
          handleToggleCompareOriginalLock();
        }
        return;
      }

      if (key === 'z' && !mod && !e.altKey && !e.shiftKey && !e.repeat) {
        if (photoMeta) {
          e.preventDefault();
          handleSetZoomMode(zoomModeRef.current === 'fit' ? 'actual' : 'fit');
        }
        return;
      }

      if (e.key === 'Escape' && !mod && !e.altKey) {
        if (compareOriginalLockedRef.current) {
          e.preventDefault();
          handleUnlockCompareOriginal();
        }
        if (document.activeElement instanceof HTMLElement) {
          document.activeElement.blur();
        }
        return;
      }

      if (e.key === 'Tab' && !mod && !e.altKey) {
        e.preventDefault();
        if (e.shiftKey) {
          toggleAllPanels();
        } else {
          toggleZenPanels();
        }
        return;
      }

      if (e.key === 'ArrowLeft' && !mod && !e.altKey && !e.shiftKey) {
        if (isArrowHandledByControl(e.target)) return;
        e.preventDefault();
        navigateFilmstrip(-1);
        return;
      }
      if (e.key === 'ArrowRight' && !mod && !e.altKey && !e.shiftKey) {
        if (isArrowHandledByControl(e.target)) return;
        e.preventDefault();
        navigateFilmstrip(1);
        return;
      }

      if (!mod) return;

      if (key === 'o' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        fileInputRef.current?.click();
      } else if (key === 'e' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        if (canExport && !isExporting) {
          if (cropSessionRef.current) {
            void handleConfirmCrop().then(() => setExportDialogOpen(true));
          } else {
            setExportDialogOpen(true);
          }
        }
      } else if (key === ',' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        setSettingsDialogOpen(true);
      } else if (key === 'b' && e.altKey && !e.shiftKey) {
        e.preventDefault();
        toggleInspector();
      } else if (key === 'b' && e.shiftKey && !e.altKey) {
        e.preventDefault();
        toggleFilmstrip();
      } else if (key === 'b' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        toggleSidebar();
      } else if (key === 'z' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        void handleUndo();
      } else if ((key === 'z' && e.shiftKey && !e.altKey) || (key === 'y' && !e.shiftKey)) {
        e.preventDefault();
        void handleRedo();
      } else if (key === 'c' && e.shiftKey && !e.altKey) {
        e.preventDefault();
        void handleCopySettings();
      } else if (key === 'v' && e.shiftKey && !e.altKey) {
        e.preventDefault();
        void handlePasteSettings();
      } else if (key === 'r' && e.shiftKey && !e.altKey) {
        e.preventDefault();
        void handleResetAll();
      } else if (key === '0' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        if (photoMeta) handleSetZoomMode('fit');
      } else if (key === '1' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        if (photoMeta) handleSetZoomMode(zoomModeRef.current === 'actual' ? 'fit' : 'actual');
      } else if ((e.key === '=' || e.key === '+') && !e.altKey) {
        e.preventDefault();
        handleZoomStep(1.25);
      } else if (e.key === '-' && !e.altKey) {
        e.preventDefault();
        handleZoomStep(0.8);
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (e.key === '\\' && compareOriginalRef.current && !compareOriginalLockedRef.current) {
        handleCompareOriginalChange(false);
      }
    };

    const onBlur = () => {
      if (compareOriginalRef.current && !compareOriginalLockedRef.current) {
        handleCompareOriginalChange(false);
      }
    };

    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    window.addEventListener('blur', onBlur);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
      window.removeEventListener('blur', onBlur);
    };
  }, [
    showMobileGuide,
    webGpuUnsupported,
    exportDialogOpen,
    settingsDialogOpen,
    aboutDialogOpen,
    photoMeta,
    canExport,
    isExporting,
    toggleSidebar,
    toggleFilmstrip,
    toggleInspector,
    handleCompareOriginalChange,
    handleToggleCompareOriginalLock,
    handleUnlockCompareOriginal,
    handleZoomStep,
    toggleZenPanels,
    toggleAllPanels,
    navigateFilmstrip,
    handleUndo,
    handleRedo,
    handleCopySettings,
    handlePasteSettings,
    handleResetAll,
    handleSetZoomMode,
    handleConfirmCrop,
    handleCancelCrop,
    handleToggleCropMode,
    handleCropZoom,
  ]);

  // ── 派生显示文本 ──────────────────────────────────────────────────────────
  const recipeSubtitle = useMemo(() => {
    if (!photoMeta || !editState) return null;
    return formatRecipeSubtitle(editState, gallery, specs?.grade ?? null, t);
  }, [photoMeta, editState, gallery, specs?.grade, t]);

  const recipeParts = useMemo(() => {
    if (!editState) return { filmName: '', paperName: null as string | null };
    return formatRecipeParts(editState, gallery, specs?.grade ?? null, t);
  }, [editState, gallery, specs?.grade, t]);

  const sharedRecipeBanner = useMemo(() => {
    if (!sharedRecipe) return null;
    const summary = formatRecipeSubtitle(sharedRecipe.state, gallery, specs?.grade ?? null, t);
    return { summary, applied: sharedRecipe.applied };
  }, [sharedRecipe, gallery, specs?.grade, t]);

  const triggerFilePicker = useCallback(() => fileInputRef.current?.click(), []);

  const activeBuildingName = useMemo(() => {
    if (buildingStockName) return buildingStockName;
    if (!buildingStockId) return null;
    return findStockTile(gallery, buildingStockId)?.name ?? buildingStockId;
  }, [buildingStockId, buildingStockName, gallery]);

  // ── 手机 / 平板下载引导页（D-42 1A） ──────────────────────────────────────
  if (showMobileGuide) {
    return (
      <MobileGuidePage
        settings={settings}
        onUpdateSettings={updateSettings}
        onContinueDesktop={() => setForceDesktopAnyway(true)}
      />
    );
  }

  // ── 桌面无 WebGPU 本地自托管对比画廊（守 D-04 不做 WebGL2） ───────────────
  if (webGpuUnsupported) {
    return (
      <NoWebGpuGallery
        errorDetail={initError}
        settings={settings}
        onUpdateSettings={updateSettings}
      />
    );
  }

  return (
    <div
      className="studio-backdrop relative h-screen w-screen overflow-hidden select-none text-studio-fg"
      onDragEnter={(e) => {
        e.preventDefault();
        if (e.dataTransfer.types.includes('Files')) {
          dragDepthRef.current++;
          setIsDragOver(true);
        }
      }}
      onDragOver={(e) => {
        e.preventDefault();
      }}
      onDragLeave={(e) => {
        e.preventDefault();
        dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
        if (dragDepthRef.current === 0) setIsDragOver(false);
      }}
      onDrop={(e) => {
        e.preventDefault();
        dragDepthRef.current = 0;
        setIsDragOver(false);
        const dt = e.dataTransfer;
        if (!dt) return;
        void collectDroppedPhotos(dt).then(({ files, directoryName: droppedDir }) => {
          if (files.length > 0) {
            addFilesAndOpenFirst(files, droppedDir);
          } else {
            showToast(t('web.folder_empty_toast'));
          }
        });
      }}
    >
      {/* 隐藏多文件选择器 */}
      <input
        ref={fileInputRef}
        type="file"
        multiple
        accept={ACCEPTED_FILE_EXTENSIONS}
        className="hidden"
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          if (files.length > 0) addFilesAndOpenFirst(files);
          e.target.value = '';
        }}
      />

      {/* Safari / Firefox 降级文件夹选择器（webkitdirectory） */}
      <input
        ref={folderInputRef}
        type="file"
        multiple
        {...({ webkitdirectory: '', directory: '' } as Record<string, string>)}
        className="hidden"
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = '';
          const collected = collectWebkitDirectoryFiles(files);
          if (!collected || collected.items.length === 0) {
            if (files.length > 0) showToast(t('web.folder_empty_toast'));
            return;
          }
          filmstripGenRef.current++;
          filmstripQueueRef.current.length = 0;
          requestedFilmstripThumbsRef.current.clear();
          activeDirHandleRef.current = null;
          setDirectoryName(collected.directoryName);
          setDirectoryWritable(false);
          const nextEntries: FilmstripEntry[] = collected.items.map((item) => ({
            key: fileEntryKey(item.file),
            file: item.file,
            thumbUrl: null,
            hasSidecar: item.hasSidecar,
          }));
          setEntries(nextEntries);
          showToast(
            t('web.folder_opened_readonly', {
              name: collected.directoryName,
              count: nextEntries.length,
            }),
          );
          void openPhotoEntry(nextEntries[0]);
        }}
      />

      {/* 磨砂玻璃外壳层（GlassTier::Shell） */}
      <div className="glass-shell flex h-full w-full flex-col overflow-hidden">
        {/* 一体式透明顶栏（40 px） */}
        <TitleBar
          sidebarOpen={sidebarOpen}
          filmstripOpen={filmstripOpen}
          inspectorOpen={inspectorOpen}
          onToggleSidebar={toggleSidebar}
          onToggleFilmstrip={toggleFilmstrip}
          onToggleInspector={toggleInspector}
          onOpenFileClick={triggerFilePicker}
          isOpening={isOpening}
          hasPhoto={Boolean(photoMeta)}
          cropMode={Boolean(cropSession)}
          canExport={canExport}
          canUndo={Boolean(history?.canUndo)}
          canRedo={Boolean(history?.canRedo)}
          onUndo={() => void handleUndo()}
          onRedo={() => void handleRedo()}
          isExporting={isExporting}
          onOpenExportDialog={() => setExportDialogOpen(true)}
          onOpenAboutDialog={() => setAboutDialogOpen(true)}
          onOpenSettings={() => setSettingsDialogOpen(true)}
          resolvedTheme={resolvedTheme}
          onUpdateSettings={updateSettings}
        />

        {/* 上三面板 + 底照片条工作区（严格 6 px 外边距与面板间隙） */}
        <div className="flex min-h-0 flex-1 flex-col gap-shell-gap p-shell-gap">
          {/* 上层三浮卡行 */}
          <div className="flex min-h-0 min-w-0 flex-1 gap-shell-gap">
            {sidebarOpen && (
              <FilmPane
                gallery={gallery}
                state={editState}
                hasPhoto={Boolean(photoMeta)}
                paperLocked={Boolean(history?.paperLocked)}
                photoWidth={photoMeta?.width}
                photoHeight={photoMeta?.height}
                thumbs={stockThumbs}
                buildingStockId={buildingStockId}
                onSelectStock={(tile) => void handleSelectStock(tile)}
                onUnlockPaper={() => void handleUnlockPaper()}
              />
            )}

            <StagePane
              canvasHostRef={canvasHostRef}
              initError={initError}
              isEngineReady={Boolean(engineInfo)}
              photoMeta={photoMeta}
              effectiveSize={
                cropInfo
                  ? { width: cropInfo.effectiveWidth, height: cropInfo.effectiveHeight }
                  : canvasDims
                    ? { width: canvasDims.effectiveWidth, height: canvasDims.effectiveHeight }
                    : photoMeta
                      ? { width: photoMeta.width, height: photoMeta.height }
                      : null
              }
              canvasSize={
                canvasDims
                  ? { width: canvasDims.canvasWidth, height: canvasDims.canvasHeight }
                  : photoMeta
                    ? computeBorderCanvasSize(photoMeta.width, photoMeta.height, editState?.border)
                    : null
              }
              isCropped={
                cropSession
                  ? !isDefaultComposition(cropSession.draft.composition)
                  : !isDefaultComposition(editState?.composition)
              }
              cropMode={Boolean(cropSession)}
              cropInfo={cropInfo}
              cropFineGrid={cropFineGrid}
              canResetCrop={Boolean(cropInfo && !cropInfo.isDefault)}
              onEnterCrop={handleEnterCrop}
              onCancelCrop={handleCancelCrop}
              onConfirmCrop={() => void handleConfirmCrop()}
              onResetCrop={handleCropReset}
              onCropDragStart={handleCropDragStart}
              onCropDragDelta={handleCropDragDelta}
              onCropDragEnd={handleCropDragEnd}
              onCropZoom={handleCropZoom}
              onCropPan={handleCropPan}
              onCropViewRectChange={handleCropViewRectChange}
              photoName={photoName}
              recipeSubtitle={recipeSubtitle}
              paperLocked={Boolean(history?.paperLocked)}
              onUnlockPaper={() => void handleUnlockPaper()}
              stageMat={settings.stageMat}
              onCycleStageMat={cycleStageMat}
              zoomMode={zoomMode}
              onSetZoomMode={handleSetZoomMode}
              zoomStepReq={zoomStepReq}
              compareOriginal={compareOriginal}
              compareOriginalLocked={compareOriginalLocked}
              onCompareOriginalChange={handleCompareOriginalChange}
              onUnlockCompareOriginal={handleUnlockCompareOriginal}
              viewportResetSeq={viewportResetSeq}
              onViewportChange={handleViewportChange}
              onStageBackdrop={handleStageBackdrop}
              onCanvasResize={handleCanvasResize}
              onOpenFileClick={triggerFilePicker}
              onOpenFolderClick={() => void handleOpenFolder()}
              isOpening={isOpening}
              embeddedMs={embeddedMs}
              openError={openError}
              onDismissOpenError={() => setOpenError(null)}
              sidecarNotSavedReason={sidecarNotSavedReason}
              sharedRecipeBanner={sharedRecipeBanner}
              onResetSharedRecipe={() => {
                setSharedRecipe(null);
                clearStockQueryFromUrl();
                void handleResetAll();
              }}
              onDismissSharedRecipe={() => {
                setSharedRecipe(null);
                clearStockQueryFromUrl();
              }}
              recoveringDevice={recoveringDevice}
              buildingStockName={activeBuildingName}
              exportProgress={exportProgress}
              exportFileName={exportFileName}
              onCancelExport={handleCancelExport}
            />

            {inspectorOpen && (
              <InspectorPane
                transport={engineRef.current?.transport ?? null}
                themeKey={resolvedTheme}
                gallery={gallery}
                specs={specs}
                state={editState}
                hasPhoto={Boolean(photoMeta)}
                paperLocked={Boolean(history?.paperLocked)}
                onUnlockPaper={() => void handleUnlockPaper()}
                tab={inspectorTab}
                onTabChange={setInspectorTab}
                tabScrollTopsRef={inspectorScrollTopsRef}
                onPreviewParam={handlePreviewParam}
                onCommitParam={handleCommitParam}
                onPreviewCurve={handlePreviewCurve}
                onCommitCurve={handleCommitCurve}
                onGrainRoughnessChange={handleGrainRoughnessChange}
                onGrainSizeChange={handleGrainSizeChange}
                onBwFilterChange={handleBwFilterChange}
                onSurfaceChange={handleSurfaceChange}
                onBorderStyleChange={handleBorderStyleChange}
                onBorderPaperToneChange={handleBorderPaperToneChange}
                onBorderInnerBlackChange={handleBorderInnerBlackChange}
                onVignetteChange={handleVignetteChange}
                onDateStampModeChange={handleDateStampModeChange}
                dateStampDatePreview={photoMeta?.dateStampDatePreview}
                dateStampDateTimePreview={photoMeta?.dateStampDateTimePreview}
                onCopySettings={() => void handleCopySettings()}
                onPasteSettings={() => void handlePasteSettings()}
                onResetAll={() => void handleResetAll()}
                onResetExposureWbSection={handleResetExposureWbSection}
                onResetToneSection={handleResetToneSection}
                onResetTextureSection={handleResetTextureSection}
                onResetCurveSection={handleResetCurveSection}
                onResetPrintSection={handleResetPrintSection}
                onResetBorderSection={handleResetBorderSection}
                onResetDateStampSection={handleResetDateStampSection}
                cropMode={Boolean(cropSession)}
                photoSize={photoMeta ? { width: photoMeta.width, height: photoMeta.height } : null}
                cropDraft={cropSession?.draft.composition ?? null}
                cropInfo={cropInfo}
                onCropAspect={handleCropAspect}
                onCropOrientation={handleCropOrientation}
                onCropRotate={handleCropRotate}
                onCropToggleMirror={handleCropToggleMirror}
                onCropStraightenPreview={handleCropStraightenPreview}
                onCropStraightenCommit={handleCropStraightenCommit}
                onCropReset={handleCropReset}
                onCropCancel={handleCancelCrop}
                onCropConfirm={() => void handleConfirmCrop()}
              />
            )}
          </div>

          {/* 底部照片条浮卡（100 px） */}
          {filmstripOpen && (
            <FilmstripPane
              entries={visibleEntries}
              rawEntryCount={entries.length}
              activeKey={activeEntryKey}
              directoryName={directoryName}
              directoryWritable={directoryWritable}
              sortByTime={settings.filmstripSortByTime}
              dedupRawJpg={settings.dedupRawJpg}
              onSelectEntry={(entry) => {
                if (entry.key !== activeEntryKey) {
                  void openPhotoEntry(entry);
                }
              }}
              onOpenFolderClick={() => void handleOpenFolder()}
              onAddPhotosClick={triggerFilePicker}
              onClearEntries={() => {
                filmstripGenRef.current++;
                filmstripQueueRef.current.length = 0;
                requestedFilmstripThumbsRef.current.clear();
                activeDirHandleRef.current = null;
                setDirectoryName(null);
                setDirectoryWritable(false);
                setEntries([]);
              }}
              onToggleSort={() =>
                updateSettings({ filmstripSortByTime: !settings.filmstripSortByTime })
              }
              onToggleDedupRawJpg={() => updateSettings({ dedupRawJpg: !settings.dedupRawJpg })}
            />
          )}
        </div>
      </div>

      {/* 完整无限制成品导出模态框（⌘E / Ctrl+E） */}
      {photoMeta &&
        (() => {
          const exportSize = canvasDims
            ? { width: canvasDims.canvasWidth, height: canvasDims.canvasHeight }
            : computeBorderCanvasSize(photoMeta.width, photoMeta.height, editState?.border);
          return (
            <ExportDialog
              open={exportDialogOpen}
              format={settings.exportFormat}
              space={settings.exportSpace}
              quality={settings.exportQuality}
              photoWidth={exportSize.width}
              photoHeight={exportSize.height}
              filmDisplayName={recipeParts.filmName}
              paperDisplayName={recipeParts.paperName}
              onChangeFormat={(exportFormat) => updateSettings({ exportFormat })}
              onChangeSpace={(exportSpace) => updateSettings({ exportSpace })}
              onChangeQuality={(exportQuality) => updateSettings({ exportQuality })}
              onClose={() => setExportDialogOpen(false)}
              onConfirm={(fmt, sp, q) => {
                void handleConfirmExport(fmt, sp, q);
              }}
            />
          );
        })()}

      {/* 设置弹窗与关于弹窗 */}
      <SettingsDialog
        open={settingsDialogOpen}
        onClose={() => setSettingsDialogOpen(false)}
        settings={settings}
        onUpdateSettings={updateSettings}
        onResetDefaults={resetSettingsToDefaults}
        onOpenAbout={() => {
          setSettingsDialogOpen(false);
          setAboutDialogOpen(true);
        }}
      />
      <AboutDialog open={aboutDialogOpen} onClose={() => setAboutDialogOpen(false)} />

      {/* 全窗文件/文件夹拖入引导浮层 */}
      {isDragOver && (
        <div className="pointer-events-none fixed inset-0 z-50 flex items-center justify-center bg-black/45">
          <div className="instrument-card flex flex-col items-center gap-2.5 px-10 py-8 text-center">
            <Upload className="h-6 w-6 text-studio-fg" strokeWidth={1.75} />
            <div className="text-sm font-semibold text-studio-fg">
              {t('web.drop_overlay_title')}
            </div>
            <div className="text-xs text-studio-muted">{t('web.drop_overlay_subtitle')}</div>
          </div>
        </div>
      )}

      {/* 克制浮层通知条（与桌面端对齐，从顶部正中弹出，不遮挡右侧参数栏） */}
      {toast && (
        <div
          role="status"
          aria-live="polite"
          className="instrument-popover pointer-events-none fixed top-14 left-1/2 z-40 -translate-x-1/2 px-3.5 py-2 text-xs font-medium text-studio-fg"
        >
          {toast}
        </div>
      )}
    </div>
  );
}
