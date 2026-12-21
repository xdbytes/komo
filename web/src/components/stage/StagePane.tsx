import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';
import {
  AlertTriangle,
  Aperture,
  Check,
  Contrast,
  Crop,
  Eye,
  FileImage,
  FolderOpen,
  Info,
  Link2,
  Loader2,
  Lock,
  RotateCcw,
  X,
} from 'lucide-react';
import type {
  CropHandle,
  CropInfo,
  ExportProgress,
  PhotoMeta,
  RenderPhase,
  ZoomMode,
} from '../../engine/types';
import { useI18n } from '../../i18n';
import type { StageMatTone } from '../../state/settings';
import { isMacPlatform } from '../../utils/format';
import { BrandIcon } from '../ui/BrandIcon';
import { GlassBadge, InstrumentDivider, KbdCap, StudioButton } from '../ui/Glass';
import { CropOverlay } from './CropOverlay';

const FIT_MAT_PADDING_PX = 18;
const SETTLE_DELAY_MS = 150;
/**
 * 打开 / 解码提示的出现延迟：在这之内就完成的不弹提示，避免一闪而过。2026-12-02 实测（M1 Pro，Chrome）
 * 6 MP RAW 打开到真 RAW 就绪约 0.45–0.7 s、24 MP 约 1.4 s、61 MP 约 2.8 s；400 ms 时 6 MP 会闪几十毫秒。
 */
const OPENING_HUD_DELAY_MS = 800;
/** 自由缩放最大倍率（与桌面预览 `MAX_ZOOM_SCALE` 一致）。 */
const MAX_ZOOM_SCALE = 8;

/** 解析 `getComputedStyle` 给出的颜色，返回 0..1 的 RGB。 */
function parseCssRgb(value: string): [number, number, number] | null {
  const rgb = /rgba?\(([^)]+)\)/.exec(value);
  if (rgb) {
    const parts = rgb[1].split(/[\s,/]+/).filter(Boolean).map(Number);
    if (parts.length >= 3 && parts.slice(0, 3).every(Number.isFinite)) {
      return [parts[0] / 255, parts[1] / 255, parts[2] / 255];
    }
  }
  const srgb = /color\(srgb\s+([^)]+)\)/.exec(value);
  if (srgb) {
    const parts = srgb[1].split(/[\s/]+/).filter(Boolean).map(Number);
    if (parts.length >= 3 && parts.slice(0, 3).every(Number.isFinite)) {
      return [parts[0], parts[1], parts[2]];
    }
  }
  return null;
}

export function StagePane({
  canvasHostRef,
  initError,
  isEngineReady,
  photoMeta,
  effectiveSize,
  canvasSize,
  isCropped,
  cropMode,
  cropInfo,
  cropFineGrid,
  canResetCrop,
  onEnterCrop,
  onCancelCrop,
  onConfirmCrop,
  onResetCrop,
  onCropDragStart,
  onCropDragDelta,
  onCropDragEnd,
  onCropZoom,
  onCropPan,
  onCropViewRectChange,
  photoName,
  recipeSubtitle,
  paperLocked = false,
  onUnlockPaper,
  stageMat,
  onCycleStageMat,
  zoomMode,
  onSetZoomMode,
  zoomStepReq,
  compareOriginal,
  compareOriginalLocked,
  onCompareOriginalChange,
  onUnlockCompareOriginal,
  viewportResetSeq,
  onViewportChange,
  onStageBackdrop,
  onCanvasResize,
  onOpenFileClick,
  onOpenFolderClick,
  isOpening,
  embeddedMs,
  openError,
  onDismissOpenError,
  sidecarNotSavedReason,
  sharedRecipeBanner,
  onResetSharedRecipe,
  onDismissSharedRecipe,
  recoveringDevice,
  buildingStockName,
  exportProgress,
  exportFileName,
  onCancelExport,
}: {
  canvasHostRef: RefObject<HTMLDivElement | null>;
  initError: string | null;
  isEngineReady: boolean;
  photoMeta: PhotoMeta | null;
  /** 当前构图后的有效画面像素尺寸（无裁剪时等于原图尺寸）。 */
  effectiveSize: { width: number; height: number } | null;
  /** 含构图与胶片边框外扩后的完整画布像素尺寸（无裁剪且无边框时等于原图尺寸）。 */
  canvasSize: { width: number; height: number } | null;
  isCropped: boolean;
  cropMode: boolean;
  cropInfo: CropInfo | null;
  cropFineGrid: boolean;
  canResetCrop: boolean;
  onEnterCrop: () => void;
  onCancelCrop: () => void;
  onConfirmCrop: () => void;
  onResetCrop: () => void;
  onCropDragStart: (handle: CropHandle) => void;
  onCropDragDelta: (handle: CropHandle, du: number, dv: number) => void;
  onCropDragEnd: () => void;
  onCropZoom: (factor: number, anchorX: number, anchorY: number) => void;
  onCropPan: (du: number, dv: number) => void;
  onCropViewRectChange: (rect: [number, number, number, number] | null) => void;
  photoName: string;
  recipeSubtitle: string | null;
  paperLocked?: boolean;
  onUnlockPaper?: () => void;
  stageMat: StageMatTone;
  onCycleStageMat: () => void;
  zoomMode: ZoomMode;
  onSetZoomMode: (mode: ZoomMode) => void;
  /** 阶梯缩放请求（`⌘+` / `⌘-`）：每次递增 seq 并附带倍率因子。 */
  zoomStepReq: { seq: number; factor: number };
  compareOriginal: boolean;
  compareOriginalLocked: boolean;
  onCompareOriginalChange: (active: boolean) => void;
  onUnlockCompareOriginal: () => void;
  /** 每次按钮 / 快捷键设定缩放模式时递增，观片舱据此重置倍率与平移。 */
  viewportResetSeq: number;
  onViewportChange: (
    mode: ZoomMode,
    scale: number,
    panX: number,
    panY: number,
    phase: RenderPhase,
  ) => void;
  onStageBackdrop: (r: number, g: number, b: number, fitPadding: number) => void;
  onCanvasResize: (physW: number, physH: number) => void;
  onOpenFileClick: () => void;
  onOpenFolderClick: () => void;
  isOpening: boolean;
  embeddedMs: number | null;
  openError: string | null;
  onDismissOpenError: () => void;
  sidecarNotSavedReason: string | null;
  sharedRecipeBanner: { summary: string; applied: boolean } | null;
  onResetSharedRecipe: () => void;
  onDismissSharedRecipe: () => void;
  recoveringDevice: boolean;
  buildingStockName: string | null;
  exportProgress: ExportProgress | null;
  exportFileName: string;
  onCancelExport: () => void;
}) {
  const { t } = useI18n();
  const isMac = isMacPlatform();
  const hasPhoto = Boolean(photoMeta);

  const stageAreaRef = useRef<HTMLDivElement | null>(null);
  const [stageBox, setStageBox] = useState<{ w: number; h: number }>({ w: 0, h: 0 });
  const [isDragging, setIsDragging] = useState(false);
  const [photoInfoOpen, setPhotoInfoOpen] = useState(false);

  // 切图或进入裁剪模式时自动收起照片信息浮层，避免遮挡画面；按 Esc 也可关闭浮层
  useEffect(() => {
    setPhotoInfoOpen(false);
  }, [photoName, cropMode, hasPhoto]);

  useEffect(() => {
    if (!photoInfoOpen) return;
    const onEsc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        setPhotoInfoOpen(false);
      }
    };
    window.addEventListener('keydown', onEsc);
    return () => window.removeEventListener('keydown', onEsc);
  }, [photoInfoOpen]);

  // 打开中 / 内嵌预览等真 RAW 时的左下角提示：超过 OPENING_HUD_DELAY_MS 还没好才显示（出错提示不延迟）
  const isWaitingPhoto = isOpening || Boolean(photoMeta?.isEmbeddedPreview);
  const [openingHudVisible, setOpeningHudVisible] = useState(false);
  useEffect(() => {
    if (!isWaitingPhoto) {
      setOpeningHudVisible(false);
      return;
    }
    const timer = window.setTimeout(() => setOpeningHudVisible(true), OPENING_HUD_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [isWaitingPhoto]);
  const embeddedFailed = Boolean(openError && photoMeta?.isEmbeddedPreview);
  const showOpeningHud = isWaitingPhoto && (openingHudVisible || embeddedFailed);

  // 视口变换（与桌面预览同一套规则）：倍率 = 屏幕物理像素 / 源图像素；平移 = 照片中心相对画布中心的物理像素偏移。
  // 拖动、捏合等高频交互全走 ref，直接发给引擎，不触发 App 重渲染。
  const viewRef = useRef<{ mode: ZoomMode; scale: number; panX: number; panY: number }>({
    mode: 'fit',
    scale: 1,
    panX: 0,
    panY: 0,
  });
  const dragOriginRef = useRef<{
    startX: number;
    startY: number;
    origX: number;
    origY: number;
    scale: number;
  } | null>(null);
  const settleTimerRef = useRef<number | null>(null);
  const [customPct, setCustomPct] = useState<number | null>(null);
  const pctRafRef = useRef<number | null>(null);

  // 监听舞台容器尺寸变化
  useLayoutEffect(() => {
    const el = stageAreaRef.current;
    if (!el) return;
    const update = () => {
      const rect = el.getBoundingClientRect();
      setStageBox((prev) =>
        Math.abs(prev.w - rect.width) < 0.5 && Math.abs(prev.h - rect.height) < 0.5
          ? prev
          : { w: rect.width, h: rect.height },
      );
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // 画布始终铺满观片舱（切换缩放不改 Surface 尺寸，避免重配置闪烁）；照片落位、装裱留白与画面外衬底由引擎绘制。
  const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
  const canvasCssW = Math.max(1, Math.round(stageBox.w));
  const canvasCssH = Math.max(1, Math.round(stageBox.h));
  const canvasPhysW = Math.max(1, Math.round(canvasCssW * dpr));
  const canvasPhysH = Math.max(1, Math.round(canvasCssH * dpr));
  const fitPaddingPhys = FIT_MAT_PADDING_PX * dpr;

  // 有效画布尺寸（开启边框时为外扩后的画布，与引擎 `Scheduler::canvas_layout` 一致）
  const activeW = canvasSize?.width ?? photoMeta?.width ?? 0;
  const activeH = canvasSize?.height ?? photoMeta?.height ?? 0;

  // 「适应」倍率（与引擎 `fit_scale` 同一公式）
  const fitScale =
    photoMeta && activeW > 0 && activeH > 0 && stageBox.w > 0 && stageBox.h > 0
      ? Math.min(
          Math.max(1, canvasPhysW - fitPaddingPhys * 2) / activeW,
          Math.max(1, canvasPhysH - fitPaddingPhys * 2) / activeH,
        )
      : null;
  const fitZoomPct = fitScale !== null ? Math.max(1, Math.round(fitScale * 100)) : null;
  const fitScaleRef = useRef(1);
  fitScaleRef.current = fitScale ?? 1;

  // 同步 WebGPU Surface 物理像素尺寸
  useEffect(() => {
    if (!isEngineReady || stageBox.w <= 0 || stageBox.h <= 0) return;
    onCanvasResize(canvasPhysW, canvasPhysH);
  }, [isEngineReady, stageBox.w, stageBox.h, canvasPhysW, canvasPhysH, onCanvasResize]);

  // 画面外衬底色跟随页面实际衬底（主题、衬底切换时重读），保证铺满画布后与观片舱零色差
  useEffect(() => {
    const el = stageAreaRef.current;
    if (!el || !isEngineReady || !hasPhoto) return;
    const push = () => {
      const rgb = parseCssRgb(getComputedStyle(el).backgroundColor);
      if (rgb) onStageBackdrop(rgb[0], rgb[1], rgb[2], fitPaddingPhys);
    };
    push();
    const mo = new MutationObserver(push);
    mo.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['class', 'data-theme', 'data-stage-mat', 'style'],
    });
    return () => mo.disconnect();
  }, [isEngineReady, hasPhoto, stageMat, fitPaddingPhys, onStageBackdrop]);

  // 外部（按钮、快捷键）设定了缩放模式：重置为对应的倍率并居中（App 已把同样的视口发给引擎）
  const zoomModePropRef = useRef(zoomMode);
  zoomModePropRef.current = zoomMode;
  useEffect(() => {
    const mode = zoomModePropRef.current;
    viewRef.current = {
      mode,
      scale: mode === 'actual' ? 1 : fitScaleRef.current,
      panX: 0,
      panY: 0,
    };
    setCustomPct(null);
  }, [viewportResetSeq]);

  useEffect(() => {
    viewRef.current = { mode: 'fit', scale: fitScaleRef.current, panX: 0, panY: 0 };
    setCustomPct(null);
  }, [photoMeta?.width, photoMeta?.height]);

  const effectiveScale = useCallback(() => {
    const v = viewRef.current;
    return v.mode === 'fit' ? fitScaleRef.current : v.mode === 'actual' ? 1 : v.scale;
  }, []);

  // 严格贴合照片边界的防丢失约束（与桌面 `clamp_pan_offset` 一致）：
  // 某轴向画面小于等于视口时锁定居中（0），超过视口时正好停在边缘像素不露出大片空白。
  const clampPan = useCallback(
    (scale: number, x: number, y: number) => {
      if (!photoMeta || activeW <= 0 || activeH <= 0) return { x: 0, y: 0 };
      const pw = activeW * scale;
      const ph = activeH * scale;
      const maxX = Math.max(0, (pw - canvasPhysW) * 0.5);
      const maxY = Math.max(0, (ph - canvasPhysH) * 0.5);
      return {
        x: Math.max(-maxX, Math.min(maxX, x)),
        y: Math.max(-maxY, Math.min(maxY, y)),
      };
    },
    [photoMeta, activeW, activeH, canvasPhysW, canvasPhysH],
  );

  /** 当前是否允许平移：仅在非裁剪模式、非 Fit 状态且画面至少有一侧超出视口时允许抓手平移（与桌面 `can_pan` 一致）。 */
  const canPanNow = useCallback(() => {
    if (cropMode || !photoMeta || activeW <= 0 || activeH <= 0) return false;
    const v = viewRef.current;
    if (v.mode === 'fit') return false;
    const s = effectiveScale();
    return activeW * s > canvasPhysW + 1 || activeH * s > canvasPhysH + 1;
  }, [cropMode, photoMeta, activeW, activeH, effectiveScale, canvasPhysW, canvasPhysH]);

  const isPannable = (() => {
    if (cropMode || !photoMeta || activeW <= 0 || activeH <= 0 || zoomMode === 'fit') return false;
    const s = zoomMode === 'actual' ? 1 : (customPct !== null ? customPct / 100 : effectiveScale());
    return activeW * s > canvasPhysW + 1 || activeH * s > canvasPhysH + 1;
  })();

  const scheduleSettle = useCallback(() => {
    if (settleTimerRef.current !== null) {
      window.clearTimeout(settleTimerRef.current);
    }
    settleTimerRef.current = window.setTimeout(() => {
      settleTimerRef.current = null;
      const v = viewRef.current;
      onViewportChange(v.mode, v.scale, v.panX, v.panY, 'settled');
    }, SETTLE_DELAY_MS);
  }, [onViewportChange]);

  useEffect(() => {
    return () => {
      if (settleTimerRef.current !== null) {
        window.clearTimeout(settleTimerRef.current);
      }
      if (pctRafRef.current !== null) {
        window.cancelAnimationFrame(pctRafRef.current);
      }
    };
  }, []);

  /** 提交新的视口：吸附到适应 / 100%（与桌面 `sync_zoom_mode` 一致），发给引擎，倍率读数按帧合并刷新。 */
  const commitView = useCallback(
    (scale: number, panX: number, panY: number, phase: RenderPhase) => {
      const fit = fitScaleRef.current;
      const centered = Math.abs(panX) < 0.5 && Math.abs(panY) < 0.5;
      let mode: ZoomMode;
      if (centered && Math.abs(scale - fit) / Math.max(fit, 1e-6) < 0.005) {
        mode = 'fit';
        scale = fit;
        panX = 0;
        panY = 0;
      } else if (Math.abs(scale - 1) < 0.005) {
        mode = 'actual';
        scale = 1;
      } else {
        mode = 'custom';
      }
      viewRef.current = { mode, scale, panX, panY };
      onViewportChange(mode, scale, panX, panY, phase);
      if (pctRafRef.current === null) {
        pctRafRef.current = window.requestAnimationFrame(() => {
          pctRafRef.current = null;
          const v = viewRef.current;
          setCustomPct(v.mode === 'custom' ? Math.max(1, Math.round(v.scale * 100)) : null);
        });
      }
    },
    [onViewportChange],
  );

  /** 以画布上某点（视口 CSS 坐标）为锚点缩放到新倍率。 */
  const zoomToScale = useCallback(
    (target: number, clientX: number, clientY: number, phase: RenderPhase) => {
      const el = stageAreaRef.current;
      if (!el || !photoMeta) return;
      const fit = fitScaleRef.current;
      const minScale = Math.min(0.1, Math.max(0.02, fit * 0.25));
      const oldScale = effectiveScale();
      const newScale = Math.min(MAX_ZOOM_SCALE, Math.max(minScale, target));
      if (Math.abs(newScale - oldScale) < 1e-6) return;
      const rect = el.getBoundingClientRect();
      const curDpr = window.devicePixelRatio || 1;
      const ax = (clientX - rect.left) * curDpr - canvasPhysW * 0.5;
      const ay = (clientY - rect.top) * curDpr - canvasPhysH * 0.5;
      const v = viewRef.current;
      const oldPanX = v.mode === 'fit' ? 0 : v.panX;
      const oldPanY = v.mode === 'fit' ? 0 : v.panY;
      const ratio = newScale / Math.max(oldScale, 1e-6);
      const pan = clampPan(newScale, ax - (ax - oldPanX) * ratio, ay - (ay - oldPanY) * ratio);
      commitView(newScale, pan.x, pan.y, phase);
    },
    [photoMeta, canvasPhysW, canvasPhysH, clampPan, commitView, effectiveScale],
  );

  // 阶梯缩放（⌘+ / ⌘-）：以观片舱中心为锚点缩放（与桌面 `zoom_step` 一致）
  const lastZoomStepSeqRef = useRef(0);
  useEffect(() => {
    if (zoomStepReq.seq === 0 || zoomStepReq.seq === lastZoomStepSeqRef.current) return;
    lastZoomStepSeqRef.current = zoomStepReq.seq;
    const el = stageAreaRef.current;
    if (!el || !photoMeta) return;
    const rect = el.getBoundingClientRect();
    zoomToScale(
      effectiveScale() * zoomStepReq.factor,
      rect.left + rect.width * 0.5,
      rect.top + rect.height * 0.5,
      'settled',
    );
  }, [zoomStepReq, photoMeta, effectiveScale, zoomToScale]);

  // 非被动 wheel 监听：普通离散鼠标滚轮直接以光标为锚点缩放（与桌面一致）；
  // 触控板捏合 / Ctrl(⌘)+滚轮缩放；仅放大超出视口时双指平滑平移。裁剪模式下屏蔽缩放和平移冲突。
  useEffect(() => {
    const el = stageAreaRef.current;
    if (!el || !photoMeta || cropMode) return;
    const onWheel = (e: WheelEvent) => {
      const isDiscreteMouseWheel =
        !e.ctrlKey &&
        !e.metaKey &&
        (e.deltaMode === 1 ||
          (e.deltaX === 0 && Math.abs(e.deltaY) >= 50 && Number.isInteger(e.deltaY)));

      if (e.ctrlKey || e.metaKey || isDiscreteMouseWheel) {
        e.preventDefault();
        let factor: number;
        if (e.deltaMode === 1) {
          factor = Math.exp(-e.deltaY * 0.14);
        } else if (Math.abs(e.deltaY) >= 50 && Number.isInteger(e.deltaY)) {
          // 鼠标滚轮一格（像素模式下常见 ±100）：每格约 15%
          factor = Math.exp(-Math.sign(e.deltaY) * 0.14);
        } else {
          factor = Math.exp(-e.deltaY / 100);
        }
        factor = Math.min(2, Math.max(0.5, factor));
        zoomToScale(effectiveScale() * factor, e.clientX, e.clientY, 'interactive');
        scheduleSettle();
        return;
      }

      if (canPanNow()) {
        const v = viewRef.current;
        e.preventDefault();
        const curDpr = window.devicePixelRatio || 1;
        const clamped = clampPan(v.scale, v.panX - e.deltaX * curDpr, v.panY - e.deltaY * curDpr);
        if (clamped.x !== v.panX || clamped.y !== v.panY) {
          commitView(v.scale, clamped.x, clamped.y, 'interactive');
          scheduleSettle();
        }
      }
    };

    // Safari 触控板捏合走非标准 gesture* 事件（scale 为本次手势累计倍率）
    let gestureLast = 1;
    const onGestureStart = (e: Event) => {
      e.preventDefault();
      gestureLast = 1;
    };
    const onGestureChange = (e: Event) => {
      e.preventDefault();
      const g = e as Event & { scale?: number; clientX?: number; clientY?: number };
      const gs = typeof g.scale === 'number' && g.scale > 0 ? g.scale : 1;
      const factor = gs / gestureLast;
      gestureLast = gs;
      const rect = el.getBoundingClientRect();
      zoomToScale(
        effectiveScale() * factor,
        g.clientX ?? rect.left + rect.width / 2,
        g.clientY ?? rect.top + rect.height / 2,
        'interactive',
      );
      scheduleSettle();
    };
    const onGestureEnd = (e: Event) => {
      e.preventDefault();
      scheduleSettle();
    };

    el.addEventListener('wheel', onWheel, { passive: false });
    el.addEventListener('gesturestart', onGestureStart, { passive: false } as AddEventListenerOptions);
    el.addEventListener('gesturechange', onGestureChange, { passive: false } as AddEventListenerOptions);
    el.addEventListener('gestureend', onGestureEnd, { passive: false } as AddEventListenerOptions);
    return () => {
      el.removeEventListener('wheel', onWheel);
      el.removeEventListener('gesturestart', onGestureStart);
      el.removeEventListener('gesturechange', onGestureChange);
      el.removeEventListener('gestureend', onGestureEnd);
    };
  }, [cropMode, photoMeta, canPanNow, clampPan, commitView, effectiveScale, scheduleSettle, zoomToScale]);

  // 观片舱尺寸或边框外扩画布变化时，自由倍率 / 100% 下把平移重新夹回边界
  useEffect(() => {
    const v = viewRef.current;
    if (v.mode === 'fit' || !photoMeta) return;
    const clamped = clampPan(v.scale, v.panX, v.panY);
    if (clamped.x !== v.panX || clamped.y !== v.panY) {
      commitView(v.scale, clamped.x, clamped.y, 'settled');
    }
  }, [canvasPhysW, canvasPhysH, activeW, activeH, photoMeta, clampPan, commitView]);

  const matName =
    stageMat === 'neutral-gray'
      ? t('settings.stage_mat_gray')
      : stageMat === 'deep-black'
        ? t('settings.stage_mat_black')
        : t('settings.stage_mat_charcoal');

  const kOpen = isMac ? '⌘O' : 'Ctrl+O';
  const kZoomFit = isMac ? '⌘0' : 'Ctrl+0';
  const kZoom100 = isMac ? '⌘1' : 'Ctrl+1';

  const compactHeader = stageBox.w > 0 && stageBox.w < 460;
  const ultraCompactHeader = stageBox.w > 0 && stageBox.w < 300;

  const fitLabel =
    !ultraCompactHeader && zoomMode === 'fit' && fitZoomPct !== null
      ? `${t('command.zoom_fit_short')} ${fitZoomPct}%`
      : t('command.zoom_fit_short');

  const exportPct =
    exportProgress && exportProgress.totalTiles > 0
      ? Math.round((exportProgress.completedTiles / exportProgress.totalTiles) * 100)
      : 0;

  return (
    <main className="instrument-panel relative z-[1] flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
      {/* 36 px 面板页头 + 底部 CNC 刻槽双线分隔（UX-09：左区精简为文件名 + 按需信息按钮 + 必要状态；右区专注衬底、缩放、裁剪与原图对比） */}
      <div
        className={`instrument-header flex h-pane-header w-full shrink-0 items-center justify-between rounded-t-pane-inner ${
          ultraCompactHeader ? 'gap-1 px-2' : 'gap-2 px-3'
        }`}
      >
        {/* 左侧：光圈图标 + 文件名 + 按需照片信息 / EXIF 开关 + 必要提醒微标 */}
        <div
          className={`flex min-w-0 items-center gap-1.5 overflow-hidden ${
            ultraCompactHeader ? 'shrink' : 'flex-1'
          }`}
        >
          {!ultraCompactHeader && (
            <Aperture className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
          )}
          {!ultraCompactHeader && (
            <span
              title={hasPhoto ? photoName : undefined}
              className="min-w-0 max-w-[220px] truncate text-xs font-semibold text-studio-fg"
            >
              {hasPhoto ? photoName : t('command.preview')}
            </span>
          )}

          {photoMeta && !cropMode && !ultraCompactHeader && (
            <StudioButton
              onClick={() => setPhotoInfoOpen((v) => !v)}
              title={t('editor.photo_info_tooltip')}
              aria-label={t('editor.photo_info')}
              aria-expanded={photoInfoOpen}
              className={`h-[20px] px-1 ${
                photoInfoOpen ? 'instrument-keycap-active text-studio-fg' : 'text-studio-muted'
              }`}
            >
              <Info className="h-3 w-3" strokeWidth={1.75} />
            </StudioButton>
          )}

          {photoMeta && !ultraCompactHeader && (
            <>
              {photoMeta.is8bit && !photoMeta.isEmbeddedPreview && (
                <span className="hidden shrink-0 rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10px] leading-tight text-studio-notice-fg xl:inline-flex">
                  {t('editor.eight_bit_notice')}
                </span>
              )}

              {!photoMeta.isEmbeddedPreview && photoMeta.colorSource === 'assumed_srgb' && (
                <span className="hidden shrink-0 rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10px] leading-tight text-studio-notice-fg 2xl:inline-flex">
                  {t('editor.assumed_srgb')}
                </span>
              )}

              {!photoMeta.isEmbeddedPreview && photoMeta.colorSource === 'camera_assumed_d65' && (
                <span className="hidden shrink-0 rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10px] leading-tight text-studio-notice-fg 2xl:inline-flex">
                  {t('editor.assumed_d65')}
                </span>
              )}

              {sidecarNotSavedReason && (
                <span
                  title={sidecarNotSavedReason}
                  className="inline-flex shrink-0 items-center rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10px] leading-tight text-studio-notice-fg"
                >
                  {t('editor.not_saved')}
                </span>
              )}
            </>
          )}
        </div>

        {/* 右侧：裁剪模式下为复位/取消/确认（极窄视口交由右侧裁剪面板固定底栏承载，避免重复裁切）；常规模式下专注衬底 + 缩放 + 裁剪 + 原图对比 */}
        <div
          className={`flex shrink-0 items-center ${ultraCompactHeader ? 'w-full justify-between gap-1' : 'gap-1.5'}`}
        >
          {hasPhoto && cropMode && !ultraCompactHeader && (
            <>
              <StudioButton
                onClick={onResetCrop}
                disabled={!canResetCrop}
                title={t('crop.reset_tooltip')}
                className="h-[24px] px-2 text-xs"
              >
                <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.75} />
                {!compactHeader && <span>{t('crop.reset')}</span>}
              </StudioButton>
              <StudioButton
                variant="outline"
                onClick={onCancelCrop}
                title={t('crop.cancel_tooltip')}
                className="h-[24px] px-2.5 text-xs"
              >
                <span>{t('crop.cancel')}</span>
              </StudioButton>
              <StudioButton
                variant="outline"
                onClick={onConfirmCrop}
                title={t('crop.confirm_tooltip')}
                className="h-[24px] px-2.5 text-xs font-semibold text-studio-fg"
              >
                <Check className="h-3.5 w-3.5" strokeWidth={2} />
                <span>{t('crop.confirm')}</span>
              </StudioButton>
            </>
          )}

          {hasPhoto && cropMode && ultraCompactHeader && (
            <span className="truncate text-xs font-semibold text-studio-fg">
              {t('crop.panel_title')}
            </span>
          )}

          {hasPhoto && !cropMode && (
            <>
              <StudioButton
                onClick={onCycleStageMat}
                title={t('command.cycle_mat_tooltip', { mat: matName })}
                aria-label={t('settings.stage_mat')}
              >
                <Contrast className="h-[13.5px] w-[13.5px]" strokeWidth={1.75} />
              </StudioButton>

              {/* 自由倍率读数（捏合 / Ctrl+滚轮缩放后） */}
              {!ultraCompactHeader && zoomMode === 'custom' && customPct !== null && (
                <span className="font-mono-nums min-w-[36px] text-right text-[11px] text-studio-muted">
                  {customPct}%
                </span>
              )}

              {/* 双段缩放选择器：适应 XX% | 100% */}
              <div className="instrument-recessed inline-flex shrink-0 items-center gap-[2px] p-[2px]">
                <button
                  type="button"
                  onClick={() => onSetZoomMode('fit')}
                  title={`${t('command.zoom_fit')} (${kZoomFit})`}
                  className={`font-mono-nums rounded-segment border py-[1px] leading-[15px] transition-colors cursor-pointer ${
                    ultraCompactHeader ? 'px-1 text-[10px]' : 'px-1.5 text-[11px]'
                  } ${
                    zoomMode === 'fit'
                      ? 'instrument-keycap-active text-studio-fg font-semibold'
                      : 'border-transparent text-studio-muted hover:text-studio-fg'
                  }`}
                >
                  {fitLabel}
                </button>
                <button
                  type="button"
                  onClick={() => onSetZoomMode('actual')}
                  title={`${t('command.zoom_toggle_tooltip')} (${kZoom100})`}
                  className={`font-mono-nums rounded-segment border py-[1px] leading-[15px] transition-colors cursor-pointer ${
                    ultraCompactHeader ? 'px-1 text-[10px]' : 'px-1.5 text-[11px]'
                  } ${
                    zoomMode === 'actual'
                      ? 'instrument-keycap-active text-studio-fg font-semibold'
                      : 'border-transparent text-studio-muted hover:text-studio-fg'
                  }`}
                >
                  {t('command.zoom_100')}
                </button>
              </div>

              {/* 裁剪模式入口机械键帽（C），非默认构图时亮 4.5 px 正红状态点 */}
              <button
                type="button"
                onClick={onEnterCrop}
                title={t('command.crop_tooltip')}
                aria-label={t('command.crop')}
                className={`inline-flex h-[24px] shrink-0 items-center gap-1 text-xs font-medium cursor-pointer select-none ${
                  compactHeader ? 'px-1.5' : 'px-2'
                } ${
                  isCropped
                    ? 'instrument-keycap-active !rounded-control text-studio-fg'
                    : 'instrument-keycap text-studio-muted hover:text-studio-fg'
                }`}
              >
                <Crop className="h-3.5 w-3.5" strokeWidth={1.75} />
                {!compactHeader && <span>{t('command.crop')}</span>}
                {isCropped && (
                  <span className="h-[4.5px] w-[4.5px] rounded-full bg-studio-accent-red" />
                )}
              </button>

              {/* 「原图」对比机械按键（按住瞬时对比；已通过 Y 锁定时点击解除） */}
              <button
                type="button"
                title={t('command.compare_original_tooltip')}
                aria-label={t('command.compare_original')}
                onPointerDown={(e) => {
                  if (compareOriginalLocked) {
                    onUnlockCompareOriginal();
                    return;
                  }
                  e.currentTarget.setPointerCapture(e.pointerId);
                  onCompareOriginalChange(true);
                }}
                onPointerUp={() => {
                  if (!compareOriginalLocked) onCompareOriginalChange(false);
                }}
                onPointerCancel={() => {
                  if (!compareOriginalLocked) onCompareOriginalChange(false);
                }}
                onLostPointerCapture={() => {
                  if (!compareOriginalLocked) onCompareOriginalChange(false);
                }}
                className={`inline-flex h-[24px] shrink-0 items-center gap-1 text-xs font-medium cursor-pointer select-none ${
                  compactHeader ? 'px-1.5' : 'px-2'
                } ${
                  compareOriginal
                    ? 'instrument-keycap-active !rounded-control text-studio-fg'
                    : 'instrument-keycap text-studio-muted hover:text-studio-fg'
                }`}
              >
                {compareOriginal ? (
                  <span className="h-[4.5px] w-[4.5px] rounded-full bg-studio-accent-red" />
                ) : (
                  <Eye className="h-3.5 w-3.5" strokeWidth={1.75} />
                )}
                {!compactHeader && <span>{t('command.compare_original')}</span>}
              </button>
            </>
          )}
        </div>
      </div>
      <InstrumentDivider />

      {/* WebGPU 设备丢失自动重建提示条 */}
      {recoveringDevice && (
        <div className="glass-header flex shrink-0 items-center gap-2 border-b border-studio-notice-border bg-studio-notice-bg px-3.5 py-1.5 text-xs text-studio-notice-fg">
          <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" strokeWidth={1.75} />
          <span className="truncate">{t('web.device_lost_recovering')}</span>
        </div>
      )}

      {/* 纯本地 URL Hash 分享配方提示条 */}
      {sharedRecipeBanner && (
        <div className="glass-header flex shrink-0 items-center justify-between gap-2 border-b border-studio-divider px-3.5 py-1.5 text-xs">
          <div className="flex min-w-0 items-center gap-2">
            <Link2 className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <span className="truncate text-studio-fg">
              {sharedRecipeBanner.applied
                ? t('web.recipe_applied_banner', { recipe: sharedRecipeBanner.summary })
                : t('web.recipe_pending_banner', { recipe: sharedRecipeBanner.summary })}
            </span>
          </div>
          <div className="flex shrink-0 items-center gap-1">
            {sharedRecipeBanner.applied && hasPhoto && (
              <StudioButton
                variant="outline"
                onClick={onResetSharedRecipe}
                className="h-[22px] px-2 text-[11px]"
              >
                {t('command.reset_all')}
              </StudioButton>
            )}
            <button
              type="button"
              onClick={onDismissSharedRecipe}
              aria-label={t('command.close')}
              className="rounded-badge p-0.5 text-studio-muted transition-colors hover:bg-studio-hover hover:text-studio-fg cursor-pointer"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

      {/* 非阻塞分块导出进度条 */}
      {exportProgress && (
        <div className="glass-header flex shrink-0 items-center justify-between gap-3 border-b border-studio-divider px-3.5 py-1.5">
          <div className="flex min-w-0 flex-1 items-center gap-3">
            <span className="font-mono-nums shrink-0 text-xs font-medium text-studio-fg">
              {exportProgress.totalTiles > 0
                ? t('export.progress_status', {
                    name: exportFileName,
                    done: exportProgress.completedTiles,
                    total: exportProgress.totalTiles,
                  })
                : t('export.preparing', { name: exportFileName })}
            </span>
            <div className="h-1.5 max-w-[240px] flex-1 overflow-hidden rounded-full bg-studio-slider-track">
              <div
                className="h-full rounded-full bg-studio-primary transition-[width] duration-100"
                style={{ width: `${exportPct}%` }}
              />
            </div>
          </div>
          <StudioButton variant="outline" onClick={onCancelExport} className="h-[22px] px-2 text-[11px]">
            {t('command.cancel')}
          </StudioButton>
        </div>
      )}

      {/* 解码失败清晰告警横幅 */}
      {openError && (
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-studio-danger-border bg-studio-danger-bg px-3.5 py-1.5 text-xs text-studio-danger-fg">
          <div className="flex min-w-0 items-center gap-2">
            <AlertTriangle className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
            <span className="truncate">
              {photoMeta?.isEmbeddedPreview
                ? t('web.raw_decode_failed_banner', { detail: openError })
                : `${t('editor.open_failed_title', { name: photoName })} — ${openError}`}
            </span>
          </div>
          <button
            type="button"
            onClick={onDismissOpenError}
            aria-label={t('command.close')}
            className="shrink-0 rounded-badge p-0.5 text-studio-danger-fg/80 transition-colors hover:bg-studio-hover hover:text-studio-danger-fg cursor-pointer"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {/* 深炭阳极氧化光学观片舱（浅色 #212121 / 深色 #0B0B0B 外框隔离机身，内嵌 100% 不透明中性画布衬底） */}
      <div
        className={`flex min-h-0 min-w-0 flex-1 flex-col bg-studio-bezel p-1.5 ${
          hasPhoto ? '' : 'rounded-b-pane-inner'
        }`}
      >
        <div
          ref={stageAreaRef}
          onDoubleClick={(e) => {
            if (!hasPhoto || cropMode) return;
            // 适应或缩小状态：以双击位置为锚点切到 100%；已在 100% 或放大状态：复位适应
            if (viewRef.current.mode === 'fit' || effectiveScale() < 0.98) {
              zoomToScale(1, e.clientX, e.clientY, 'settled');
            } else {
              onSetZoomMode('fit');
            }
          }}
          onPointerDown={(e) => {
            // 适应视口或裁剪模式下禁止抓手平移（与桌面 `on_mouse_down` 一致）。
            if (!hasPhoto || cropMode || e.button !== 0 || e.detail >= 2 || !canPanNow()) {
              return;
            }
            const v = viewRef.current;
            e.currentTarget.setPointerCapture(e.pointerId);
            setIsDragging(true);
            dragOriginRef.current = {
              startX: e.clientX,
              startY: e.clientY,
              origX: v.panX,
              origY: v.panY,
              scale: effectiveScale(),
            };
          }}
          onPointerMove={(e) => {
            const orig = dragOriginRef.current;
            if (!orig) return;
            const v = viewRef.current;
            const curDpr = window.devicePixelRatio || 1;
            const clamped = clampPan(
              orig.scale,
              orig.origX + (e.clientX - orig.startX) * curDpr,
              orig.origY + (e.clientY - orig.startY) * curDpr,
            );
            if (
              v.mode === 'fit' ||
              clamped.x !== v.panX ||
              clamped.y !== v.panY ||
              orig.scale !== v.scale
            ) {
              commitView(orig.scale, clamped.x, clamped.y, 'interactive');
            }
          }}
          onPointerUp={(e) => {
            if (!dragOriginRef.current) return;
            dragOriginRef.current = null;
            setIsDragging(false);
            if (e.currentTarget.hasPointerCapture(e.pointerId)) {
              e.currentTarget.releasePointerCapture(e.pointerId);
            }
            if (settleTimerRef.current !== null) {
              window.clearTimeout(settleTimerRef.current);
              settleTimerRef.current = null;
            }
            const v = viewRef.current;
            onViewportChange(v.mode, v.scale, v.panX, v.panY, 'settled');
          }}
          onPointerCancel={() => {
            if (!dragOriginRef.current) return;
            dragOriginRef.current = null;
            setIsDragging(false);
            if (settleTimerRef.current !== null) {
              window.clearTimeout(settleTimerRef.current);
              settleTimerRef.current = null;
            }
            const v = viewRef.current;
            onViewportChange(v.mode, v.scale, v.panX, v.panY, 'settled');
          }}
          className={`relative flex min-h-0 min-w-0 flex-1 items-center justify-center overflow-hidden rounded-canvas ${
            hasPhoto ? 'bg-studio-stage' : 'bg-studio-bezel'
          } ${
            isPannable
              ? isDragging
                ? 'cursor-grabbing'
                : 'cursor-grab'
              : ''
          }`}
        >
          {/* 始终挂载的 WebGPU OffscreenCanvas 宿主 */}
          <div
            ref={canvasHostRef}
            className={`absolute left-0 top-0 overflow-hidden transition-opacity duration-150 ${
              hasPhoto ? 'opacity-100' : 'pointer-events-none opacity-0'
            }`}
            style={{
              width: `${canvasCssW}px`,
              height: `${canvasCssH}px`,
            }}
          />

          {/* 裁剪交互覆盖层：直接叠在 WebGPU 零拷贝渲染层之上，纯 SVG 矢量交互 */}
          {hasPhoto && cropMode && cropInfo && stageBox.w > 0 && stageBox.h > 0 && (
            <CropOverlay
              stageCssW={canvasCssW}
              stageCssH={canvasCssH}
              fitPaddingCss={FIT_MAT_PADDING_PX}
              cropInfo={cropInfo}
              fineGrid={cropFineGrid}
              onDragStart={onCropDragStart}
              onDragDelta={onCropDragDelta}
              onDragEnd={onCropDragEnd}
              onCropZoom={onCropZoom}
              onCropPan={onCropPan}
              onCropViewRectChange={onCropViewRectChange}
            />
          )}

          {/* 对比原图时的恒定深炭 HUD 铭牌（区分瞬时按住与 Y 锁定态） */}
          {hasPhoto && !cropMode && compareOriginal && (
            <div className="pointer-events-none absolute left-2.5 top-2.5 flex items-center gap-1.5 rounded-canvas bg-studio-hud-bg px-2 py-1 text-[11px] font-semibold text-studio-hud-fg">
              <span className="h-[5px] w-[5px] rounded-full bg-studio-accent-red" />
              <span className="font-mono-nums">
                {compareOriginalLocked
                  ? t('command.compare_original_locked')
                  : t('command.compare_original')}
              </span>
            </div>
          )}

          {/* 按需照片信息 / EXIF 详情浮层（点击页头信息按钮呼出，不常驻占用页头） */}
          {hasPhoto && photoMeta && !cropMode && photoInfoOpen && (
            <div className="instrument-card absolute left-2.5 top-2.5 z-20 flex w-[308px] max-w-[calc(100%-20px)] flex-col gap-2 p-2.5 text-left">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11px] font-semibold text-studio-fg">
                  {t('editor.photo_info')}
                </span>
                <button
                  type="button"
                  onClick={() => setPhotoInfoOpen(false)}
                  aria-label={t('command.close')}
                  className="rounded-badge p-0.5 text-studio-muted transition-colors hover:bg-studio-hover hover:text-studio-fg cursor-pointer"
                >
                  <X className="h-3 w-3" strokeWidth={1.75} />
                </button>
              </div>
              <InstrumentDivider />
              <div className="flex flex-col gap-1.5 text-[11px]">
                <div className="truncate font-medium text-studio-fg" title={photoName}>
                  {photoName}
                </div>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-studio-tertiary">{t('editor.dimensions_label')}</span>
                  <span className="font-mono-nums text-studio-fg">
                    {effectiveSize?.width ?? photoMeta.width} ×{' '}
                    {effectiveSize?.height ?? photoMeta.height}
                  </span>
                </div>
                <div className="flex items-start justify-between gap-2">
                  <span className="shrink-0 text-studio-tertiary">{t('editor.exif_label')}</span>
                  <span className="font-mono-nums text-right text-studio-muted">
                    {photoMeta.shootingSummary || t('editor.exif_unavailable')}
                  </span>
                </div>
                {recipeSubtitle && (
                  <div className="flex items-start justify-between gap-2">
                    <span className="shrink-0 text-studio-tertiary">
                      {t('editor.recipe_label')}
                    </span>
                    <span className="text-right text-studio-muted">{recipeSubtitle}</span>
                  </div>
                )}
                {(photoMeta.is8bit ||
                  photoMeta.colorSource === 'assumed_srgb' ||
                  photoMeta.colorSource === 'camera_assumed_d65' ||
                  Boolean(sidecarNotSavedReason)) && (
                  <div className="mt-0.5 flex flex-wrap gap-1">
                    {photoMeta.is8bit && !photoMeta.isEmbeddedPreview && (
                      <span className="rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10px] text-studio-notice-fg">
                        {t('editor.eight_bit_notice')}
                      </span>
                    )}
                    {!photoMeta.isEmbeddedPreview && photoMeta.colorSource === 'assumed_srgb' && (
                      <span className="rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10px] text-studio-notice-fg">
                        {t('editor.assumed_srgb')}
                      </span>
                    )}
                    {!photoMeta.isEmbeddedPreview &&
                      photoMeta.colorSource === 'camera_assumed_d65' && (
                        <span className="rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10px] text-studio-notice-fg">
                          {t('editor.assumed_d65')}
                        </span>
                      )}
                    {sidecarNotSavedReason && (
                      <span className="rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10px] text-studio-notice-fg">
                        {t('editor.not_saved')}
                      </span>
                    )}
                  </div>
                )}
              </div>
            </div>
          )}

          {/* WebGPU 初始化失败态 */}
          {initError && (
            <div className="absolute inset-0 flex items-center justify-center p-6">
              <div className="instrument-card flex w-full max-w-[440px] flex-col items-center gap-3 px-7 py-6 text-center">
                <AlertTriangle className="h-7 w-7 text-studio-accent-red" strokeWidth={1.6} />
                <div className="text-sm font-semibold text-studio-fg">
                  {t('web.init_failed_title')}
                </div>
                <div className="text-xs leading-relaxed text-studio-muted">{initError}</div>
                <div className="text-[11px] text-studio-muted">{t('web.init_failed_hint')}</div>
              </div>
            </div>
          )}

          {/* 初始化中或首次打开无内嵌预览加载卡 */}
          {!initError && !hasPhoto && (!isEngineReady || isOpening) && (
            <div className="absolute inset-0 flex items-center justify-center p-6">
              <div className="instrument-card flex flex-col items-center gap-3 px-8 py-6">
                <Loader2 className="h-5 w-5 animate-spin text-studio-fg" strokeWidth={1.75} />
                <span className="text-xs text-studio-muted">
                  {isOpening
                    ? t('editor.opening', { name: photoName })
                    : t('web.init_engine')}
                </span>
              </div>
            </div>
          )}

          {/* 居中工业机械待机欢迎卡 */}
          {!initError && isEngineReady && !hasPhoto && !isOpening && (
            <div className="absolute inset-0 flex items-center justify-center p-6">
              <div className="instrument-card flex w-full max-w-[450px] flex-col items-center gap-4 px-8 py-7 text-center">
                <BrandIcon size={50} className="rounded-[7px]" />

                <div className="flex flex-col items-center gap-1.5">
                  <h1 className="text-[15px] font-semibold tracking-[-0.01em] text-studio-fg">
                    {t('editor.empty_title')}
                  </h1>
                  <p className="text-xs leading-relaxed text-studio-muted">{t('editor.empty_hint')}</p>
                </div>

                <div className="flex flex-wrap justify-center gap-1.5">
                  {['DNG', 'RAW', '16-bit TIFF', 'JPEG · PNG'].map((chip) => (
                    <GlassBadge key={chip} className="font-mono-nums px-2 py-0.5 text-[10.5px]">
                      {chip}
                    </GlassBadge>
                  ))}
                </div>

                <div className="mt-0.5 flex flex-wrap items-center justify-center gap-2">
                  <StudioButton variant="primary" onClick={onOpenFileClick} className="h-[30px] px-3.5">
                    <FileImage className="h-3.5 w-3.5" strokeWidth={1.75} />
                    <span>{t('command.open')}</span>
                  </StudioButton>
                  <StudioButton variant="outline" onClick={onOpenFolderClick} className="h-[30px] px-3">
                    <FolderOpen className="h-3.5 w-3.5" strokeWidth={1.75} />
                    <span>{t('browser.open_folder')}</span>
                  </StudioButton>
                </div>

                <div className="flex w-full flex-col gap-3">
                  <InstrumentDivider />
                  <div className="flex w-full flex-wrap items-center justify-center gap-3">
                    <div className="flex items-center gap-1.5">
                      <KbdCap>{kOpen}</KbdCap>
                      <span className="text-xs text-studio-muted">{t('command.open_short')}</span>
                    </div>
                    <div className="flex items-center gap-1.5">
                      <KbdCap>{kZoom100}</KbdCap>
                      <span className="text-xs text-studio-muted">{t('command.zoom_100')}</span>
                    </div>
                    <div className="flex items-center gap-1.5">
                      <KbdCap>\</KbdCap>
                      <span className="text-xs text-studio-muted">{t('command.compare_original')}</span>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          )}

          {/* 左下恒定深炭 HUD 状态铭牌：RAW 内嵌预览先显 / 单线程冷建 LUT 提示 */}
          {hasPhoto && (showOpeningHud || buildingStockName) && (
            <div className="pointer-events-none absolute bottom-3 left-3 flex flex-col items-start gap-1.5">
              {showOpeningHud && (
                <div
                  className={`hud-fade-in flex items-center gap-2 rounded-canvas border px-2.5 py-1 text-[11px] ${
                    openError && photoMeta?.isEmbeddedPreview
                      ? 'border-studio-danger-border bg-studio-danger-bg text-studio-danger-fg'
                      : 'border-white/10 bg-studio-hud-bg text-studio-hud-fg'
                  }`}
                >
                  {!(openError && photoMeta?.isEmbeddedPreview) && (
                    <Loader2 className="h-3 w-3 animate-spin" />
                  )}
                  <span className="font-mono-nums">
                    {openError && photoMeta?.isEmbeddedPreview
                      ? t('web.embedded_preview_failed_badge')
                      : photoMeta?.isEmbeddedPreview
                        ? t('web.embedded_preview_loading', {
                            ms: embeddedMs !== null ? embeddedMs.toFixed(0) : '—',
                          })
                        : t('editor.opening', { name: photoName })}
                  </span>
                </div>
              )}

              {buildingStockName && (
                <div className="flex items-center gap-2 rounded-canvas border border-white/10 bg-studio-hud-bg px-2.5 py-1 text-[11px] text-studio-hud-fg">
                  <Loader2 className="h-3 w-3 animate-spin" />
                  <span>{t('web.lut_building', { name: buildingStockName })}</span>
                </div>
              )}
            </div>
          )}
        </div>
      </div>

      {/* 观片舱下沿低对比度配方状态栏（UX-09：置于成像区之外，展示当前胶片与相纸配方 + 有效像素尺寸） */}
      {hasPhoto && photoMeta && (
        <>
          <InstrumentDivider />
          <div className="instrument-header flex h-[26px] w-full shrink-0 items-center justify-between gap-3 rounded-b-pane-inner px-3">
            <div className="flex min-w-0 flex-1 items-center gap-1.5">
              {recipeSubtitle && (
                <span
                  title={recipeSubtitle}
                  className="min-w-0 truncate text-[11px] text-studio-muted"
                >
                  {recipeSubtitle}
                </span>
              )}
              {paperLocked && onUnlockPaper && (
                <button
                  type="button"
                  onClick={onUnlockPaper}
                  title={t('inspector.paper_locked_tooltip')}
                  aria-label={t('inspector.paper_locked_tooltip')}
                  className="inline-flex shrink-0 items-center gap-0.5 rounded-badge px-1 py-[1px] text-[9.5px] text-studio-tertiary transition-colors hover:bg-studio-hover hover:text-studio-fg cursor-pointer"
                >
                  <Lock className="h-[9.5px] w-[9.5px] text-studio-accent-red" strokeWidth={2} />
                </button>
              )}
            </div>
            <div className="flex shrink-0 items-center gap-2.5">
              {photoMeta.shootingSummary && (
                <span
                  title={photoMeta.shootingSummary}
                  className="font-mono-nums hidden max-w-[260px] truncate text-[10.5px] text-studio-tertiary lg:inline"
                >
                  {photoMeta.shootingSummary}
                </span>
              )}
              <span
                className={`font-mono-nums shrink-0 text-[10.5px] ${
                  isCropped ? 'font-medium text-studio-fg' : 'text-studio-tertiary'
                }`}
              >
                {effectiveSize?.width ?? photoMeta.width} ×{' '}
                {effectiveSize?.height ?? photoMeta.height}
              </span>
            </div>
          </div>
        </>
      )}
    </main>
  );
}
