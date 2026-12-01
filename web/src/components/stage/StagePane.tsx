import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';
import {
  AlertTriangle,
  Aperture,
  Contrast,
  Eye,
  FileImage,
  FolderOpen,
  Link2,
  Loader2,
  X,
} from 'lucide-react';
import type { ExportProgress, PhotoMeta, RenderPhase, ZoomMode } from '../../engine/types';
import { useI18n } from '../../i18n';
import type { StageMatTone } from '../../state/settings';
import { isMacPlatform } from '../../utils/format';
import { BrandIcon } from '../ui/BrandIcon';
import { GlassBadge, InstrumentDivider, KbdCap, StudioButton } from '../ui/Glass';

const FIT_MAT_PADDING_PX = 18;
const SETTLE_DELAY_MS = 150;

export function StagePane({
  canvasHostRef,
  initError,
  isEngineReady,
  photoMeta,
  photoName,
  recipeSubtitle,
  stageMat,
  onCycleStageMat,
  zoomMode,
  onSetZoomMode,
  compareOriginal,
  onCompareOriginalChange,
  onPanViewport,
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
  photoName: string;
  recipeSubtitle: string | null;
  stageMat: StageMatTone;
  onCycleStageMat: () => void;
  zoomMode: ZoomMode;
  onSetZoomMode: (mode: ZoomMode) => void;
  compareOriginal: boolean;
  onCompareOriginalChange: (active: boolean) => void;
  onPanViewport: (mode: ZoomMode, panX: number, panY: number, phase: RenderPhase) => void;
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

  // 100% 视口平移偏移（物理像素），全走 ref + rAF 避免高频拖曳触发 React 重渲染
  const panRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
  const dragOriginRef = useRef<{ startX: number; startY: number; origX: number; origY: number } | null>(
    null,
  );
  const settleTimerRef = useRef<number | null>(null);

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

  // 切图或退出 100% 时归零平移
  useEffect(() => {
    panRef.current = { x: 0, y: 0 };
  }, [zoomMode, photoMeta?.width, photoMeta?.height]);

  // 计算画布精确 CSS 尺寸：
  // - 适应模式：保留 18 px 装裱呼吸边距，且画布严格贴合照片纵横比（消除 WebGPU clear_color 与任意衬底明暗的色差）
  // - 100% 模式：铺满至 min(photo / dpr, stageBox)
  const dpr = typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1;
  let canvasCssW = Math.max(1, stageBox.w);
  let canvasCssH = Math.max(1, stageBox.h);
  let fitZoomPct: number | null = null;

  if (photoMeta && stageBox.w > 0 && stageBox.h > 0) {
    const pw = Math.max(1, photoMeta.width);
    const ph = Math.max(1, photoMeta.height);
    const availFitW = Math.max(1, stageBox.w - FIT_MAT_PADDING_PX * 2);
    const availFitH = Math.max(1, stageBox.h - FIT_MAT_PADDING_PX * 2);
    const fitScaleCss = Math.min(availFitW / pw, availFitH / ph);
    fitZoomPct = Math.max(1, Math.round(fitScaleCss * dpr * 100));

    if (zoomMode === 'fit') {
      canvasCssW = Math.max(1, Math.round(pw * fitScaleCss));
      canvasCssH = Math.max(1, Math.round(ph * fitScaleCss));
    } else {
      canvasCssW = Math.max(1, Math.min(Math.round(stageBox.w), Math.round(pw / dpr)));
      canvasCssH = Math.max(1, Math.min(Math.round(stageBox.h), Math.round(ph / dpr)));
    }
  }

  const canvasPhysW = Math.max(1, Math.round(canvasCssW * dpr));
  const canvasPhysH = Math.max(1, Math.round(canvasCssH * dpr));

  // 同步 WebGPU Surface 物理像素尺寸
  useEffect(() => {
    if (!isEngineReady || stageBox.w <= 0 || stageBox.h <= 0) return;
    onCanvasResize(canvasPhysW, canvasPhysH);
  }, [isEngineReady, stageBox.w, stageBox.h, canvasPhysW, canvasPhysH, onCanvasResize]);

  const clampPan = useCallback(
    (x: number, y: number) => {
      if (!photoMeta) return { x: 0, y: 0 };
      const maxX = Math.max(0, (photoMeta.width - canvasPhysW) * 0.5);
      const maxY = Math.max(0, (photoMeta.height - canvasPhysH) * 0.5);
      return {
        x: Math.max(-maxX, Math.min(maxX, x)),
        y: Math.max(-maxY, Math.min(maxY, y)),
      };
    },
    [photoMeta, canvasPhysW, canvasPhysH],
  );

  const scheduleSettle = useCallback(
    (mode: ZoomMode) => {
      if (settleTimerRef.current !== null) {
        window.clearTimeout(settleTimerRef.current);
      }
      settleTimerRef.current = window.setTimeout(() => {
        settleTimerRef.current = null;
        onPanViewport(mode, panRef.current.x, panRef.current.y, 'settled');
      }, SETTLE_DELAY_MS);
    },
    [onPanViewport],
  );

  useEffect(() => {
    return () => {
      if (settleTimerRef.current !== null) {
        window.clearTimeout(settleTimerRef.current);
      }
    };
  }, []);

  // 非被动 wheel 监听：支持 100% 下触控板双指平移 + Ctrl 捏合/滚轮缩放切换
  useEffect(() => {
    const el = stageAreaRef.current;
    if (!el || !photoMeta) return;
    const onWheel = (e: WheelEvent) => {
      // 触控板捏合（浏览器派发 ctrlKey = true 的 wheel 事件）
      if (e.ctrlKey || e.metaKey) {
        e.preventDefault();
        if (e.deltaY < -3 && zoomMode !== 'actual') {
          onSetZoomMode('actual');
        } else if (e.deltaY > 3 && zoomMode !== 'fit') {
          onSetZoomMode('fit');
        }
        return;
      }

      if (zoomMode === 'actual') {
        e.preventDefault();
        const curDpr = window.devicePixelRatio || 1;
        const clamped = clampPan(
          panRef.current.x - e.deltaX * curDpr,
          panRef.current.y - e.deltaY * curDpr,
        );
        if (clamped.x !== panRef.current.x || clamped.y !== panRef.current.y) {
          panRef.current = clamped;
          onPanViewport('actual', clamped.x, clamped.y, 'interactive');
          scheduleSettle('actual');
        }
      }
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [photoMeta, zoomMode, clampPan, onPanViewport, onSetZoomMode, scheduleSettle]);

  const matName =
    stageMat === 'neutral-gray'
      ? t('settings.stage_mat_gray')
      : stageMat === 'deep-black'
        ? t('settings.stage_mat_black')
        : t('settings.stage_mat_charcoal');

  const kOpen = isMac ? '⌘O' : 'Ctrl+O';
  const kZoomFit = isMac ? '⌘0' : 'Ctrl+0';
  const kZoom100 = isMac ? '⌘1' : 'Ctrl+1';

  const fitLabel =
    zoomMode === 'fit' && fitZoomPct !== null
      ? `${t('command.zoom_fit_short')} ${fitZoomPct}%`
      : t('command.zoom_fit_short');

  const exportPct =
    exportProgress && exportProgress.totalTiles > 0
      ? Math.round((exportProgress.completedTiles / exportProgress.totalTiles) * 100)
      : 0;

  return (
    <main className="instrument-panel relative z-[1] flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
      {/* 36 px 面板页头 + 底部 CNC 刻槽双线分隔 */}
      <div className="instrument-header flex h-pane-header w-full shrink-0 items-center justify-between gap-2 rounded-t-pane-inner px-3">
        {/* 左侧：光圈图标 + 文件名 + 像素尺寸微标 + EXIF 摘要 + 状态微标 */}
        <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
          <Aperture className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
          <span className="min-w-0 max-w-[180px] truncate text-xs font-semibold text-studio-fg">
            {hasPhoto ? photoName : t('command.preview')}
          </span>

          {photoMeta && (
            <>
              <GlassBadge className="font-mono-nums text-[10.5px]">
                {photoMeta.width} × {photoMeta.height}
              </GlassBadge>

              {photoMeta.shootingSummary && (
                <span className="font-mono-nums hidden truncate text-[11px] text-studio-muted xl:inline">
                  {photoMeta.shootingSummary}
                </span>
              )}

              {photoMeta.is8bit && !photoMeta.isEmbeddedPreview && (
                <span className="hidden shrink-0 rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10.5px] leading-tight text-studio-notice-fg 2xl:inline-flex">
                  {t('editor.eight_bit_notice')}
                </span>
              )}

              {!photoMeta.isEmbeddedPreview && photoMeta.colorSource === 'assumed_srgb' && (
                <span className="hidden shrink-0 rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10.5px] leading-tight text-studio-notice-fg 2xl:inline-flex">
                  {t('editor.assumed_srgb')}
                </span>
              )}

              {!photoMeta.isEmbeddedPreview && photoMeta.colorSource === 'camera_assumed_d65' && (
                <span className="hidden shrink-0 rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10.5px] leading-tight text-studio-notice-fg 2xl:inline-flex">
                  {t('editor.assumed_d65')}
                </span>
              )}

              {sidecarNotSavedReason && (
                <span
                  title={sidecarNotSavedReason}
                  className="inline-flex shrink-0 items-center rounded-badge border border-studio-notice-border bg-studio-notice-bg px-1.5 py-[1px] text-[10.5px] leading-tight text-studio-notice-fg"
                >
                  {t('editor.not_saved')}
                </span>
              )}
            </>
          )}
        </div>

        {/* 右侧：当前完整配方 + 衬底循环按钮 + 适应/100% 分段选择器 + 实体「原图」按住对比键 */}
        <div className="flex shrink-0 items-center gap-1.5">
          {recipeSubtitle && (
            <span
              title={recipeSubtitle}
              className="mr-0.5 hidden max-w-[230px] truncate text-xs text-studio-muted lg:inline xl:max-w-[300px]"
            >
              {recipeSubtitle}
            </span>
          )}

          {hasPhoto && (
            <>
              <StudioButton
                onClick={onCycleStageMat}
                title={t('command.cycle_mat_tooltip', { mat: matName })}
                aria-label={t('settings.stage_mat')}
              >
                <Contrast className="h-[13.5px] w-[13.5px]" strokeWidth={1.75} />
              </StudioButton>

              {/* 双段缩放选择器：适应 XX% | 100% */}
              <div className="instrument-recessed inline-flex shrink-0 items-center gap-[2px] p-[2px]">
                <button
                  type="button"
                  onClick={() => onSetZoomMode('fit')}
                  title={`${t('command.zoom_fit')} (${kZoomFit})`}
                  className={`font-mono-nums rounded-segment border px-1.5 py-[1px] text-[11px] leading-[15px] transition-colors cursor-pointer ${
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
                  className={`font-mono-nums rounded-segment border px-1.5 py-[1px] text-[11px] leading-[15px] transition-colors cursor-pointer ${
                    zoomMode === 'actual'
                      ? 'instrument-keycap-active text-studio-fg font-semibold'
                      : 'border-transparent text-studio-muted hover:text-studio-fg'
                  }`}
                >
                  {t('command.zoom_100')}
                </button>
              </div>

              {/* 「原图」按住对比机械按键 */}
              <button
                type="button"
                title={t('command.compare_original_tooltip')}
                onPointerDown={(e) => {
                  e.currentTarget.setPointerCapture(e.pointerId);
                  onCompareOriginalChange(true);
                }}
                onPointerUp={() => onCompareOriginalChange(false)}
                onPointerCancel={() => onCompareOriginalChange(false)}
                onLostPointerCapture={() => onCompareOriginalChange(false)}
                className={`inline-flex h-[24px] shrink-0 items-center gap-1 px-2 text-xs font-medium cursor-pointer select-none ${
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
                <span>{t('command.compare_original')}</span>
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
      <div className="flex min-h-0 min-w-0 flex-1 flex-col rounded-b-pane-inner bg-studio-bezel p-1.5">
        <div
          ref={stageAreaRef}
          onDoubleClick={() => {
            if (!hasPhoto) return;
            onSetZoomMode(zoomMode === 'fit' ? 'actual' : 'fit');
          }}
          onPointerDown={(e) => {
            if (!hasPhoto || zoomMode !== 'actual' || e.button !== 0 || e.detail >= 2) return;
            e.currentTarget.setPointerCapture(e.pointerId);
            setIsDragging(true);
            dragOriginRef.current = {
              startX: e.clientX,
              startY: e.clientY,
              origX: panRef.current.x,
              origY: panRef.current.y,
            };
          }}
          onPointerMove={(e) => {
            const orig = dragOriginRef.current;
            if (!orig || zoomMode !== 'actual') return;
            const curDpr = window.devicePixelRatio || 1;
            const clamped = clampPan(
              orig.origX + (e.clientX - orig.startX) * curDpr,
              orig.origY + (e.clientY - orig.startY) * curDpr,
            );
            if (clamped.x !== panRef.current.x || clamped.y !== panRef.current.y) {
              panRef.current = clamped;
              onPanViewport('actual', clamped.x, clamped.y, 'interactive');
            }
          }}
          onPointerUp={(e) => {
            if (!dragOriginRef.current) return;
            dragOriginRef.current = null;
            setIsDragging(false);
            if (e.currentTarget.hasPointerCapture(e.pointerId)) {
              e.currentTarget.releasePointerCapture(e.pointerId);
            }
            scheduleSettle('actual');
          }}
          onPointerCancel={() => {
            if (!dragOriginRef.current) return;
            dragOriginRef.current = null;
            setIsDragging(false);
            scheduleSettle('actual');
          }}
          className={`relative flex min-h-0 min-w-0 flex-1 items-center justify-center overflow-hidden rounded-canvas ${
            hasPhoto ? 'bg-studio-stage' : 'bg-studio-bezel'
          } ${
            hasPhoto && zoomMode === 'actual'
              ? isDragging
                ? 'cursor-grabbing'
                : 'cursor-grab'
              : ''
          }`}
        >
          {/* 始终挂载的 WebGPU OffscreenCanvas 宿主 */}
          <div
            ref={canvasHostRef}
            className={`relative shrink-0 overflow-hidden transition-opacity duration-150 ${
              hasPhoto ? 'opacity-100' : 'pointer-events-none opacity-0'
            }`}
            style={{
              width: `${canvasCssW}px`,
              height: `${canvasCssH}px`,
            }}
          />

          {/* 按住「原图」对比时的恒定深炭 HUD 铭牌 */}
          {hasPhoto && compareOriginal && (
            <div className="pointer-events-none absolute left-2.5 top-2.5 flex items-center gap-1.5 rounded-canvas bg-studio-hud-bg px-2 py-1 text-[11px] font-semibold text-studio-hud-fg">
              <span className="h-[5px] w-[5px] rounded-full bg-studio-accent-red" />
              <span className="font-mono-nums">{t('command.compare_original')}</span>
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
          {hasPhoto && (isOpening || photoMeta?.isEmbeddedPreview || buildingStockName) && (
            <div className="pointer-events-none absolute bottom-3 left-3 flex flex-col items-start gap-1.5">
              {(isOpening || photoMeta?.isEmbeddedPreview) && (
                <div
                  className={`flex items-center gap-2 rounded-canvas border px-2.5 py-1 text-[11px] ${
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
    </main>
  );
}
