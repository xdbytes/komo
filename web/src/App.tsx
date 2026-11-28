import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Upload } from 'lucide-react';
import brandIconUrl from '@repo-assets/logo/icon.svg';
import { SpektrumEngine } from './engine/transport';
import type {
  EditState,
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
  ZoomMode,
} from './engine/types';
import { useI18n } from './i18n';
import {
  applyStudioSettingsToDom,
  loadStudioSettings,
  nextStageMat,
  saveStudioSettings,
} from './state/settings';
import type { StudioSettings } from './state/settings';
import { TitleBar } from './components/chrome/TitleBar';
import { FilmPane } from './components/film/FilmPane';
import { FilmstripPane } from './components/filmstrip/FilmstripPane';
import type { FilmstripEntry } from './components/filmstrip/FilmstripPane';
import { InspectorPane } from './components/inspector/InspectorPane';
import type { NumericParamPath } from './components/inspector/InspectorPane';
import { StagePane } from './components/stage/StagePane';
import { extractFilmstripThumbnail } from './utils/filmstripThumbs';
import { findStockTile, formatRecipeSubtitle } from './utils/format';

const ACCEPTED_FILE_EXTENSIONS =
  '.jpg,.jpeg,.png,.tif,.tiff,.dng,.cr2,.cr3,.nef,.nrw,.arw,.rw2,.orf,.ori,.pef,.raf';

function applyNumericParam(base: EditState, path: NumericParamPath, value: number): EditState {
  switch (path) {
    case 'film.exposure':
      return { ...base, film: { ...base.film, exposure: value } };
    case 'film.halation':
      return { ...base, film: { ...base.film, halation: value } };
    case 'film.dir':
      return { ...base, film: { ...base.film, dir: value } };
    case 'film.grain':
      return { ...base, film: { ...base.film, grain: value } };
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
  }
}

function fileEntryKey(file: File): string {
  return `${file.name}:${file.size}:${file.lastModified}`;
}

export function App() {
  const { t } = useI18n();

  // ── 引擎与底层引用 ────────────────────────────────────────────────────────
  const canvasHostRef = useRef<HTMLDivElement | null>(null);
  const engineRef = useRef<SpektrumEngine | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  // ── 外观、毛玻璃与照片衬底设置 ────────────────────────────────────────────
  const [settings, setSettings] = useState<StudioSettings>(loadStudioSettings);
  const [resolvedTheme, setResolvedTheme] = useState<'dark' | 'light'>(() =>
    applyStudioSettingsToDom(loadStudioSettings()),
  );

  // ── 面板折叠状态（支持 Tab 沉浸模式记忆） ────────────────────────────────
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [filmstripOpen, setFilmstripOpen] = useState(true);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const preZenPanelsRef = useRef<{ sidebar: boolean; filmstrip: boolean } | null>(null);

  // ── 引擎与编辑状态 ────────────────────────────────────────────────────────
  const [initError, setInitError] = useState<string | null>(null);
  const [engineInfo, setEngineInfo] = useState<EngineInfo | null>(null);
  const [specs, setSpecs] = useState<ParamSpecs | null>(null);
  const [gallery, setGallery] = useState<StockGallery | null>(null);
  const [history, setHistory] = useState<HistorySnapshot | null>(null);
  const [editState, setEditState] = useState<EditState | null>(null);

  // 拖动参数期间维持零重渲染 rAF 合并提交
  const liveStateRef = useRef<EditState | null>(null);
  const previewRafRef = useRef<number | null>(null);

  // ── 照片、队列与缩略图状态 ────────────────────────────────────────────────
  const [photoMeta, setPhotoMeta] = useState<PhotoMeta | null>(null);
  const [photoName, setPhotoName] = useState('');
  const [photoGen, setPhotoGen] = useState(0);
  const [exposureBaseline, setExposureBaseline] = useState(0);
  const exposureBaselineRef = useRef(0);
  exposureBaselineRef.current = exposureBaseline;

  const [entries, setEntries] = useState<FilmstripEntry[]>([]);
  const [activeEntryKey, setActiveEntryKey] = useState<string | null>(null);
  const requestedFilmstripThumbsRef = useRef<Set<string>>(new Set());

  const [isOpening, setIsOpening] = useState(false);
  const [embeddedMs, setEmbeddedMs] = useState<number | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);
  const [autoExposureLoading, setAutoExposureLoading] = useState(false);

  // 视口与原图对比
  const [zoomMode, setZoomMode] = useState<ZoomMode>('fit');
  const zoomModeRef = useRef<ZoomMode>('fit');
  zoomModeRef.current = zoomMode;
  const panRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
  const [compareOriginal, setCompareOriginal] = useState(false);
  const compareOriginalRef = useRef(false);
  compareOriginalRef.current = compareOriginal;

  // 左侧胶片栏实时 GPU 缩略图 & 单线程冷建 LUT 微加载态
  const [stockThumbs, setStockThumbs] = useState<Map<number, string>>(() => new Map());
  const thumbRenderedKeyRef = useRef<string>('');
  const builtLutsRef = useRef<Set<string>>(new Set());
  const [buildingStockId, setBuildingStockId] = useState<string | null>(null);
  const [buildingStockName, setBuildingStockName] = useState<string | null>(null);

  // 导出进度
  const [exportProgress, setExportProgress] = useState<ExportProgress | null>(null);
  const [exportFileName, setExportFileName] = useState('');
  const [isExporting, setIsExporting] = useState(false);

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
    }, 2400);
  }, []);

  // 动态绑定 favicon 为官方 assets/logo/icon.svg
  useEffect(() => {
    let link = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
    if (!link) {
      link = document.createElement('link');
      link.rel = 'icon';
      document.head.appendChild(link);
    }
    link.type = 'image/svg+xml';
    link.href = brandIconUrl;
  }, []);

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

  const cycleStageMat = useCallback(() => {
    setSettings((prev) => ({ ...prev, stageMat: nextStageMat(prev.stageMat) }));
  }, []);

  // ── 初始化 WebGPU 双 Worker 引擎（首屏先载默认对，后台静默注入全部 34 卷） ──
  useEffect(() => {
    let cancelled = false;
    const host = canvasHostRef.current;
    if (!host) return;

    const dpr = window.devicePixelRatio || 1;
    const rect = host.getBoundingClientRect();
    const initW = Math.max(320, Math.round(rect.width * dpr));
    const initH = Math.max(240, Math.round(rect.height * dpr));

    SpektrumEngine.create(host, initW, initH)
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

        // 帧落盘后清除冷建 LUT 微加载提示
        engine.transport.onFrame((m) => {
          if (m.rendered) {
            setBuildingStockId(null);
            setBuildingStockName(null);
          }
        });

        // 后台一次性注入全部 34 款第 4 版胶片包（不阻塞首屏呈现）
        try {
          const fullGallery = await engine.loadAllStocks();
          if (!cancelled) {
            setGallery(fullGallery);
            setEngineInfo({ ...engine.info });
          }
        } catch (err) {
          console.warn('[Spektrum] 后台加载全量胶片包失败：', err);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setInitError(err instanceof Error ? err.message : String(err));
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
  }, []);

  // ── 左栏 GPU 实时缩略图（折叠时不渲染，展开自动补渲） ───────────────────
  useEffect(() => {
    const eng = engineRef.current;
    if (!eng || !photoMeta || photoMeta.isEmbeddedPreview || !gallery) return;

    if (!sidebarOpen) {
      eng.transport.cancelThumbnails();
      return;
    }

    const renderKey = `${photoGen}:${gallery.total_tiles}:${history?.paperLocked ? 1 : 0}`;
    if (thumbRenderedKeyRef.current === renderKey) return;
    thumbRenderedKeyRef.current = renderKey;

    let cancelled = false;
    const localMap = new Map<number, string>();
    let flushCount = 0;

    void eng.transport
      .renderThumbnails(160, Boolean(history?.paperLocked), (frame: ThumbnailResult) => {
        if (cancelled) return;
        const c = document.createElement('canvas');
        c.width = frame.width;
        c.height = frame.height;
        const ctx = c.getContext('2d');
        if (!ctx) return;
        ctx.putImageData(
          new ImageData(new Uint8ClampedArray(frame.rgba), frame.width, frame.height),
          0,
          0,
        );
        localMap.set(frame.index, c.toDataURL('image/jpeg', 0.84));
        flushCount++;
        if (flushCount === 1 || flushCount % 3 === 0) {
          setStockThumbs(new Map(localMap));
        }
      })
      .then(() => {
        if (!cancelled) {
          setStockThumbs(new Map(localMap));
          // 批量缩略图已经把对应卷的 3D LUT 建进 ModelCache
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

  // ── 打开照片（单张 / 批量入照片条） ──────────────────────────────────────
  const openPhotoFile = useCallback(async (file: File, entryKey?: string) => {
    const eng = engineRef.current;
    if (!eng) return;

    const key = entryKey ?? fileEntryKey(file);
    setActiveEntryKey(key);
    setIsOpening(true);
    setOpenError(null);
    setPhotoName(file.name);
    setEmbeddedMs(null);
    setZoomMode('fit');
    panRef.current = { x: 0, y: 0 };
    setCompareOriginal(false);
    setStockThumbs(new Map());
    thumbRenderedKeyRef.current = '';
    eng.transport.setViewport('fit', 0, 0, false, 'settled');

    try {
      const res = await eng.openFile(file, {
        autoExpose: true,
        onEmbeddedPreview: (meta, ms) => {
          setPhotoMeta(meta);
          setEmbeddedMs(ms);
        },
      });
      if (res.cancelled) return;

      const base = liveStateRef.current ?? eng.history.state;
      const nextEv = res.autoExposureEv ?? base.film.exposure;
      const nextState: EditState = {
        ...base,
        film: { ...base.film, exposure: nextEv },
      };
      const snap = await eng.transport.commitState(nextState);
      eng.history = snap;
      liveStateRef.current = snap.state;

      // 批量更新，避免 photoMeta 与 history 分两次触发导致缩略图任务刚启动就被重跑取消
      setPhotoMeta(res.meta);
      setEmbeddedMs(res.embeddedPreviewMs);
      setExposureBaseline(nextEv);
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
  }, []);

  // 异步提取底部照片条缩略图（独立 effect 兼容 React 19 批量更新与 StrictMode，零唤醒 RAW Worker）
  useEffect(() => {
    const pending = entries.filter(
      (e) => e.thumbUrl === null && !requestedFilmstripThumbsRef.current.has(e.key),
    );
    if (pending.length === 0) return;

    for (const entry of pending) {
      requestedFilmstripThumbsRef.current.add(entry.key);
      void extractFilmstripThumbnail(entry.file).then((thumbUrl) => {
        if (!thumbUrl) return;
        setEntries((prev) =>
          prev.map((item) => (item.key === entry.key ? { ...item, thumbUrl } : item)),
        );
      });
    }
  }, [entries]);

  const addFilesAndOpenFirst = useCallback(
    (files: File[]) => {
      if (files.length === 0) return;

      setEntries((prev) => {
        const existingKeys = new Set(prev.map((e) => e.key));
        const next = [...prev];
        for (const f of files) {
          const k = fileEntryKey(f);
          if (!existingKeys.has(k)) {
            existingKeys.add(k);
            next.push({ key: k, file: f, thumbUrl: null });
          }
        }
        return next;
      });

      const first = files[0];
      void openPhotoFile(first, fileEntryKey(first));
    },
    [openPhotoFile],
  );

  // ── 60 Hz 零父树重渲染滑块预览 & 历史提交 ────────────────────────────────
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

  const commitState = useCallback(async (next: EditState) => {
    const eng = engineRef.current;
    if (!eng) return;
    liveStateRef.current = next;
    setEditState(next);
    const snap = await eng.transport.commitState(next);
    eng.history = snap;
    liveStateRef.current = snap.state;
    setHistory(snap);
    setEditState(snap.state);
  }, []);

  const handleCommitParam = useCallback(
    (path: NumericParamPath, value: number) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      const next = applyNumericParam(cur, path, value);
      void commitState(next);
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
          // 反转片按 D-39 方案 A 保留 EditState.print 原值；黑白保留彩负相纸原值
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
          // 彩色相纸 / 电影正片 / 底片直扫：手动选择即锁定介质直至全部复位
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
        console.error('[Spektrum] 切换胶片/相纸失败：', err);
      }
    },
    [commitState, history?.paperLocked, t],
  );

  // ── 分段胶囊参数（画幅 / 场景光源 / 黑白镜头滤镜 / 纸面质感） ─────────────
  const handleFrameChange = useCallback(
    (frame: EditState['film']['frame']) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      void commitState({ ...cur, film: { ...cur.film, frame } });
    },
    [commitState],
  );

  const handleLightChange = useCallback(
    (light: EditState['film']['light']) => {
      const cur = liveStateRef.current;
      if (!cur) return;
      void commitState({ ...cur, film: { ...cur.film, light } });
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

  // ── 自动测光 / 撤销 / 重做 / 拷贝 / 粘贴 / 全部复位 ───────────────────────
  const handleAutoExposure = useCallback(async () => {
    const eng = engineRef.current;
    const cur = liveStateRef.current;
    if (!eng || !cur || !photoMeta) return;
    setAutoExposureLoading(true);
    try {
      const ev = await eng.transport.computeAutoExposure();
      await commitState({ ...cur, film: { ...cur.film, exposure: ev } });
      const sign = ev > 0 ? '+' : '';
      showToast(t('web.auto_exposed_toast', { ev: `${sign}${ev.toFixed(2)}` }));
    } catch (err) {
      showToast(
        t('editor.auto_exposure_failed', {
          detail: err instanceof Error ? err.message : String(err),
        }),
      );
    } finally {
      setAutoExposureLoading(false);
    }
  }, [commitState, photoMeta, showToast, t]);

  const handleUndo = useCallback(async () => {
    const eng = engineRef.current;
    if (!eng || !history?.canUndo) return;
    const snap = await eng.transport.undo();
    eng.history = snap;
    liveStateRef.current = snap.state;
    setHistory(snap);
    setEditState(snap.state);
  }, [history?.canUndo]);

  const handleRedo = useCallback(async () => {
    const eng = engineRef.current;
    if (!eng || !history?.canRedo) return;
    const snap = await eng.transport.redo();
    eng.history = snap;
    liveStateRef.current = snap.state;
    setHistory(snap);
    setEditState(snap.state);
  }, [history?.canRedo]);

  const handleCopySettings = useCallback(async () => {
    const eng = engineRef.current;
    if (!eng || !photoMeta) return;
    try {
      const toml = await eng.transport.exportToml();
      await navigator.clipboard.writeText(toml);
      showToast(t('web.copied_toast'));
    } catch {
      showToast(t('web.copy_clipboard_denied'));
    }
  }, [photoMeta, showToast, t]);

  const handlePasteSettings = useCallback(async () => {
    const eng = engineRef.current;
    if (!eng || !photoMeta) return;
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
      const loaded = await eng.transport.importToml(text);
      await eng.ensureStocksLoaded([
        loaded.state.film.stock,
        loaded.state.print.paper,
        loaded.state.print.bw_paper,
      ]);
      setGallery(eng.gallery);
      liveStateRef.current = loaded.state;
      setEditState(loaded.state);
      setHistory((prev) => ({
        state: loaded.state,
        canUndo: loaded.canUndo,
        canRedo: loaded.canRedo,
        paperLocked: prev?.paperLocked ?? false,
      }));
      showToast(t('web.pasted_toast'));
    } catch (err) {
      showToast(
        t('clipboard.invalid', { detail: err instanceof Error ? err.message : String(err) }),
      );
    }
  }, [photoMeta, showToast, t]);

  const handleResetAll = useCallback(async () => {
    const eng = engineRef.current;
    if (!eng || !photoMeta) return;
    const snap = await eng.transport.resetAll(exposureBaselineRef.current);
    eng.history = snap;
    liveStateRef.current = snap.state;
    setHistory(snap);
    setEditState(snap.state);
    showToast(t('web.reset_done_toast'));
  }, [photoMeta, showToast, t]);

  // ── 视口缩放、平移、原图对比与 Surface 尺寸同步 ───────────────────────────
  const handleSetZoomMode = useCallback((mode: ZoomMode) => {
    setZoomMode(mode);
    panRef.current = { x: 0, y: 0 };
    engineRef.current?.transport.setViewport(mode, 0, 0, compareOriginalRef.current, 'settled');
  }, []);

  const handlePanViewport = useCallback(
    (mode: ZoomMode, panX: number, panY: number, phase: RenderPhase) => {
      panRef.current = { x: panX, y: panY };
      engineRef.current?.transport.setViewport(
        mode,
        panX,
        panY,
        compareOriginalRef.current,
        phase,
      );
    },
    [],
  );

  const handleCompareOriginalChange = useCallback((active: boolean) => {
    setCompareOriginal(active);
    engineRef.current?.transport.setViewport(
      zoomModeRef.current,
      panRef.current.x,
      panRef.current.y,
      active,
      'settled',
    );
  }, []);

  const handleCanvasResize = useCallback((physW: number, physH: number) => {
    engineRef.current?.transport.resize(physW, physH);
  }, []);

  // ── 快速导出（W2 轻量入口；W3 升级为完整流式落盘导出弹窗） ────────────────
  const displayExportSpace: ExportSpace =
    engineInfo?.surfaceColorSpace === 'display-p3' ? 'display_p3' : 'srgb';
  const displaySpaceLabel =
    displayExportSpace === 'display_p3' ? t('export.space_p3') : t('export.space_srgb');

  const handleQuickExport = useCallback(
    async (format: ExportFormat) => {
      const eng = engineRef.current;
      if (!eng || !photoMeta || photoMeta.isEmbeddedPreview || isExporting) return;

      const ext = format === 'jpeg8' ? 'jpg' : 'tif';
      const mime = format === 'jpeg8' ? 'image/jpeg' : 'image/tiff';
      const stem = (photoName || 'spektrum').replace(/\.[^.]+$/, '');
      const outName = `${stem}-spektrum.${ext}`;

      setIsExporting(true);
      setExportFileName(outName);
      setExportProgress({ completedTiles: 0, totalTiles: 0 });

      try {
        const bytes = await eng.transport.exportPhoto(format, displayExportSpace, 1024, (p) => {
          setExportProgress(p);
        });
        if (!bytes) {
          showToast(t('export.cancelled'));
          return;
        }
        const blob = new Blob([new Uint8Array(bytes)], { type: mime });
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = outName;
        a.click();
        window.setTimeout(() => URL.revokeObjectURL(url), 10_000);
        showToast(t('export.completed', { name: outName }));
      } catch (err) {
        showToast(
          t('export.failed', { detail: err instanceof Error ? err.message : String(err) }),
        );
      } finally {
        setIsExporting(false);
        setExportProgress(null);
      }
    },
    [displayExportSpace, isExporting, photoMeta, photoName, showToast, t],
  );

  const handleCancelExport = useCallback(() => {
    engineRef.current?.transport.cancelExport();
  }, []);

  // ── 面板沉浸切换（Tab）与键盘快捷键 ──────────────────────────────────────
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

  const navigateFilmstrip = useCallback(
    (delta: -1 | 1) => {
      if (entries.length < 2) return;
      const curIdx = entries.findIndex((e) => e.key === activeEntryKey);
      const nextIdx =
        curIdx < 0
          ? 0
          : (curIdx + delta + entries.length) % entries.length;
      const target = entries[nextIdx];
      if (target) void openPhotoFile(target.file, target.key);
    },
    [entries, activeEntryKey, openPhotoFile],
  );

  useEffect(() => {
    const isTypingTarget = (el: EventTarget | null) => {
      if (!(el instanceof HTMLElement)) return false;
      const tag = el.tagName;
      return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || el.isContentEditable;
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (isTypingTarget(e.target)) return;

      const mod = e.metaKey || e.ctrlKey;
      const key = e.key.toLowerCase();

      // 按住 `\` 查看匹配曝光原图
      if (e.key === '\\' && !mod && !e.altKey) {
        if (photoMeta && !compareOriginalRef.current) {
          e.preventDefault();
          handleCompareOriginalChange(true);
        }
        return;
      }

      if (e.key === 'Tab' && !mod && !e.altKey && !e.shiftKey) {
        e.preventDefault();
        toggleZenPanels();
        return;
      }

      if (e.key === 'ArrowLeft' && !mod && !e.altKey) {
        e.preventDefault();
        navigateFilmstrip(-1);
        return;
      }
      if (e.key === 'ArrowRight' && !mod && !e.altKey) {
        e.preventDefault();
        navigateFilmstrip(1);
        return;
      }

      if (!mod) return;

      if (key === 'o' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        fileInputRef.current?.click();
      } else if (key === 'b' && e.altKey && !e.shiftKey) {
        e.preventDefault();
        setInspectorOpen((v) => !v);
      } else if (key === 'b' && e.shiftKey && !e.altKey) {
        e.preventDefault();
        setFilmstripOpen((v) => !v);
      } else if (key === 'b' && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        setSidebarOpen((v) => !v);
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
        if (photoMeta) handleSetZoomMode(zoomModeRef.current === 'fit' ? 'actual' : 'fit');
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (e.key === '\\' && compareOriginalRef.current) {
        handleCompareOriginalChange(false);
      }
    };

    const onBlur = () => {
      if (compareOriginalRef.current) {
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
    photoMeta,
    handleCompareOriginalChange,
    toggleZenPanels,
    navigateFilmstrip,
    handleUndo,
    handleRedo,
    handleCopySettings,
    handlePasteSettings,
    handleResetAll,
    handleSetZoomMode,
  ]);

  // ── 派生显示文本 ──────────────────────────────────────────────────────────
  const recipeSubtitle = useMemo(() => {
    if (!photoMeta || !editState) return null;
    return formatRecipeSubtitle(editState, gallery, specs?.grade ?? null, t);
  }, [photoMeta, editState, gallery, specs?.grade, t]);

  const canExport = Boolean(photoMeta && !photoMeta.isEmbeddedPreview && !openError);
  const triggerFilePicker = useCallback(() => fileInputRef.current?.click(), []);

  // 构建当前冷建 LUT 的显示名（若当前未在建表则 null）
  const activeBuildingName = useMemo(() => {
    if (buildingStockName) return buildingStockName;
    if (!buildingStockId) return null;
    return findStockTile(gallery, buildingStockId)?.name ?? buildingStockId;
  }, [buildingStockId, buildingStockName, gallery]);

  return (
    <div
      className="studio-backdrop relative h-screen w-screen overflow-hidden text-studio-fg"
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
        const files = Array.from(e.dataTransfer.files ?? []);
        if (files.length > 0) addFilesAndOpenFirst(files);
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

      {/* 磨砂玻璃外壳层（GlassTier::Shell） */}
      <div className="glass-shell flex h-full w-full flex-col overflow-hidden">
        {/* 一体式透明顶栏（40 px） */}
        <TitleBar
          sidebarOpen={sidebarOpen}
          filmstripOpen={filmstripOpen}
          inspectorOpen={inspectorOpen}
          onToggleSidebar={() => setSidebarOpen((v) => !v)}
          onToggleFilmstrip={() => setFilmstripOpen((v) => !v)}
          onToggleInspector={() => setInspectorOpen((v) => !v)}
          onOpenFileClick={triggerFilePicker}
          isOpening={isOpening}
          hasPhoto={Boolean(photoMeta)}
          canExport={canExport}
          canUndo={Boolean(history?.canUndo)}
          canRedo={Boolean(history?.canRedo)}
          onUndo={() => void handleUndo()}
          onRedo={() => void handleRedo()}
          isExporting={isExporting}
          displaySpaceLabel={displaySpaceLabel}
          onQuickExport={(fmt) => void handleQuickExport(fmt)}
          settings={settings}
          onUpdateSettings={updateSettings}
        />

        {/* 上三浮卡 + 底照片条工作区（严格 8 px 外边距与浮卡间距） */}
        <div className="flex min-h-0 flex-1 flex-col gap-shell-gap px-shell-gap pb-shell-gap">
          {/* 上层三浮卡行 */}
          <div className="flex min-h-0 min-w-0 flex-1 gap-shell-gap">
            {sidebarOpen && (
              <FilmPane
                gallery={gallery}
                state={editState}
                hasPhoto={Boolean(photoMeta)}
                photoWidth={photoMeta?.width}
                photoHeight={photoMeta?.height}
                thumbs={stockThumbs}
                buildingStockId={buildingStockId}
                onSelectStock={(tile) => void handleSelectStock(tile)}
              />
            )}

            <StagePane
              canvasHostRef={canvasHostRef}
              initError={initError}
              isEngineReady={Boolean(engineInfo)}
              photoMeta={photoMeta}
              photoName={photoName}
              recipeSubtitle={recipeSubtitle}
              stageMat={settings.stageMat}
              onCycleStageMat={cycleStageMat}
              zoomMode={zoomMode}
              onSetZoomMode={handleSetZoomMode}
              compareOriginal={compareOriginal}
              onCompareOriginalChange={handleCompareOriginalChange}
              onPanViewport={handlePanViewport}
              onCanvasResize={handleCanvasResize}
              onOpenFileClick={triggerFilePicker}
              isOpening={isOpening}
              embeddedMs={embeddedMs}
              openError={openError}
              onDismissOpenError={() => setOpenError(null)}
              buildingStockName={activeBuildingName}
              exportProgress={exportProgress}
              exportFileName={exportFileName}
              onCancelExport={handleCancelExport}
            />

            {inspectorOpen && (
              <InspectorPane
                transport={engineRef.current?.transport ?? null}
                themeKey={`${resolvedTheme}:${settings.glassTransparency.toFixed(2)}`}
                gallery={gallery}
                specs={specs}
                state={editState}
                hasPhoto={Boolean(photoMeta)}
                exposureBaseline={exposureBaseline}
                autoExposureLoading={autoExposureLoading}
                onPreviewParam={handlePreviewParam}
                onCommitParam={handleCommitParam}
                onAutoExposure={() => void handleAutoExposure()}
                onFrameChange={handleFrameChange}
                onLightChange={handleLightChange}
                onBwFilterChange={handleBwFilterChange}
                onSurfaceChange={handleSurfaceChange}
                onCopySettings={() => void handleCopySettings()}
                onPasteSettings={() => void handlePasteSettings()}
                onResetAll={() => void handleResetAll()}
              />
            )}
          </div>

          {/* 底部照片条浮卡（100 px） */}
          {filmstripOpen && (
            <FilmstripPane
              entries={entries}
              activeKey={activeEntryKey}
              onSelectEntry={(entry) => {
                if (entry.key !== activeEntryKey) {
                  void openPhotoFile(entry.file, entry.key);
                }
              }}
              onAddPhotosClick={triggerFilePicker}
              onClearEntries={() => {
                requestedFilmstripThumbsRef.current.clear();
                setEntries([]);
              }}
            />
          )}
        </div>
      </div>

      {/* 全窗文件拖入磨砂引导浮层 */}
      {isDragOver && (
        <div className="pointer-events-none fixed inset-0 z-50 flex items-center justify-center bg-studio-cine-bg/50 backdrop-blur-sm">
          <div className="glass-card flex flex-col items-center gap-2.5 rounded-pane px-10 py-8 text-center">
            <Upload className="h-6 w-6 text-studio-fg" strokeWidth={1.75} />
            <div className="text-sm font-semibold text-studio-fg">
              {t('web.drop_overlay_title')}
            </div>
            <div className="text-xs text-studio-muted">{t('web.drop_overlay_subtitle')}</div>
          </div>
        </div>
      )}

      {/* 克制浮层通知条（拷贝/粘贴/复位/自动测光/导出反馈） */}
      {toast && (
        <div
          role="status"
          aria-live="polite"
          className="glass-popover pointer-events-none fixed bottom-5 right-5 z-40 px-3.5 py-2 text-xs font-medium text-studio-fg"
        >
          {toast}
        </div>
      )}
    </div>
  );
}
