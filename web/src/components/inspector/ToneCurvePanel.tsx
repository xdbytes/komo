import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { RotateCcw } from 'lucide-react';
import type {
  CurveChannel,
  CurvePoint,
  HistogramData,
  RenderTransport,
  ToneCurve,
} from '../../engine/types';
import { useI18n } from '../../i18n';
import {
  cloneToneCurve,
  CURVE_CHANNELS,
  CURVE_MAX_POINTS,
  isCurveChannelIdentity,
  resetCurveChannel,
  round4,
  sampleCurveChannel,
  toneCurvesEqual,
  UI_MIN_X_GAP,
} from '../../utils/toneCurve';
import { StudioButton } from '../ui/Glass';

/** 画布四周内边距（CSS 像素），保证端点 `(0, 0)` / `(1, 1)` 的控制圆点完整露出且易于抓取。 */
const PLOT_PAD_PX = 10;
/** 命中已有控制点的像素半径。 */
const HIT_RADIUS_PX = 11;
/** 拖动内点超出画布外沿多少像素时视为拖出删除。 */
const DRAG_DELETE_MARGIN_PX = 28;
/** 曲线重采样点数（与桌面端一致）。 */
const ACTIVE_CURVE_SAMPLES = 129;
const GHOST_CURVE_SAMPLES = 97;

interface DragState {
  pointerId: number;
  channel: CurveChannel;
  index: number;
  before: ToneCurve;
  workingPoints: CurvePoint[];
  pendingDelete: boolean;
}

interface ResolvedCurveColors {
  fg: string;
  mutedFg: string;
  recessedDeep: string;
  histGrid: string;
  histLumaFill: string;
  redOpaque: string;
  greenOpaque: string;
  blueOpaque: string;
  redDot: string;
  greenDot: string;
  blueDot: string;
}

/** 将 `hsla(h, s, l, a)` / `rgba(r, g, b, a)` / 现代空格斜杠语法中的透明度替换为指定 `alpha`。 */
function replaceCssAlpha(color: string, alpha: number): string {
  const trimmed = color.trim();
  const commaMatch = trimmed.match(/^(hsla?|rgba?)\(([^/]+),\s*[\d.]+\s*\)$/i);
  if (commaMatch) {
    const fn = commaMatch[1].toLowerCase().endsWith('a')
      ? commaMatch[1].toLowerCase()
      : `${commaMatch[1].toLowerCase()}a`;
    return `${fn}(${commaMatch[2]}, ${alpha})`;
  }
  const slashMatch = trimmed.match(/^(hsla?|rgba?)\(([^/]+)\/\s*[\d.%-]+\s*\)$/i);
  if (slashMatch) {
    return `${slashMatch[1]}(${slashMatch[2].trim()} / ${alpha})`;
  }
  return trimmed;
}

function readCurveColors(): ResolvedCurveColors {
  if (typeof document === 'undefined') {
    return {
      fg: '',
      mutedFg: '',
      recessedDeep: '',
      histGrid: '',
      histLumaFill: '',
      redOpaque: '',
      greenOpaque: '',
      blueOpaque: '',
      redDot: '',
      greenDot: '',
      blueDot: '',
    };
  }
  const styles = getComputedStyle(document.documentElement);
  const fg = styles.getPropertyValue('--fg').trim();
  const mutedFg = styles.getPropertyValue('--muted-fg').trim();
  const recessedDeep = styles.getPropertyValue('--surface-recessed-deep').trim();
  const histGrid = styles.getPropertyValue('--hist-grid').trim();
  const histLumaFill = styles.getPropertyValue('--hist-luma-fill').trim();
  const histRed = styles.getPropertyValue('--hist-red').trim();
  const histGreen = styles.getPropertyValue('--hist-green').trim();
  const histBlue = styles.getPropertyValue('--hist-blue').trim();
  return {
    fg,
    mutedFg,
    recessedDeep,
    histGrid,
    histLumaFill,
    redOpaque: replaceCssAlpha(histRed, 1),
    greenOpaque: replaceCssAlpha(histGreen, 1),
    blueOpaque: replaceCssAlpha(histBlue, 1),
    redDot: replaceCssAlpha(histRed, 0.95),
    greenDot: replaceCssAlpha(histGreen, 0.95),
    blueDot: replaceCssAlpha(histBlue, 0.95),
  };
}

function channelStrokeColor(ch: CurveChannel, colors: ResolvedCurveColors): string {
  switch (ch) {
    case 'rgb':
      return colors.fg;
    case 'r':
      return colors.redOpaque;
    case 'g':
      return colors.greenOpaque;
    case 'b':
      return colors.blueOpaque;
  }
}

function channelDotColor(ch: CurveChannel, colors: ResolvedCurveColors): string {
  switch (ch) {
    case 'rgb':
      return colors.mutedFg;
    case 'r':
      return colors.redDot;
    case 'g':
      return colors.greenDot;
    case 'b':
      return colors.blueDot;
  }
}

function channelModifiedMask(curve: ToneCurve): number {
  let mask = 0;
  if (!isCurveChannelIdentity(curve, 'rgb')) mask |= 1;
  if (!isCurveChannelIdentity(curve, 'r')) mask |= 2;
  if (!isCurveChannelIdentity(curve, 'g')) mask |= 4;
  if (!isCurveChannelIdentity(curve, 'b')) mask |= 8;
  return mask;
}

/**
 * 工业仪器四通道色调曲线编辑面板（1:1 对齐 `crates/komo-desktop/src/ui/curve.rs`）：
 * - 顶部为 CNC 凹槽通道切换器（`RGB / R / G / B`；黑白负片仅显示 `RGB` 主曲线提示）+ 单通道复位按钮；
 * - 主体为 `instrument-recessed-deep` 深 CNC 示波窗（4×4 网格、对角参考线、实时直方图背景、
 *   非激活非恒等通道浅色虚影、当前通道 Fritsch–Carlson 单调三次样条与圆形控制句柄）；
 * - 交互：单击加点并可一气拖动、拖动控制点实时预览、松手提交撤销步；
 *   内点双击、右键或拖出画布 28 px 外可删除，端点双击或右键归位 `(0, 0)` / `(1, 1)`。
 */
export const ToneCurvePanel = memo(function ToneCurvePanel({
  transport,
  themeKey,
  curve,
  isBw,
  disabled,
  onPreviewCurve,
  onCommitCurve,
}: {
  transport: RenderTransport | null;
  themeKey: string;
  curve: ToneCurve;
  isBw: boolean;
  disabled: boolean;
  onPreviewCurve: (next: ToneCurve) => void;
  onCommitCurve: (next: ToneCurve) => void;
}) {
  const { t } = useI18n();
  const [channel, setChannel] = useState<CurveChannel>('rgb');
  const activeChannel: CurveChannel = isBw ? 'rgb' : channel;

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const histRef = useRef<HistogramData | null>(null);
  const localCurveRef = useRef<ToneCurve>(curve);
  const dragRef = useRef<DragState | null>(null);
  const hoveredRef = useRef<number | null>(null);
  const selectedRef = useRef<number | null>(null);
  const disabledRef = useRef(disabled);
  disabledRef.current = disabled;
  const colorsRef = useRef<ResolvedCurveColors>(readCurveColors());

  const [colors, setColors] = useState<ResolvedCurveColors>(() => colorsRef.current);
  const [modMask, setModMask] = useState<number>(() => channelModifiedMask(curve));
  const [cursorMode, setCursorMode] = useState<'default' | 'crosshair' | 'grab' | 'grabbing'>(
    disabled ? 'default' : 'crosshair',
  );
  const [readout, setReadout] = useState<[number, number] | null>(null);

  const syncCursor = useCallback(
    (isDragging: boolean, hovered: number | null) => {
      const next = disabled
        ? 'default'
        : isDragging
          ? 'grabbing'
          : hovered !== null
            ? 'grab'
            : 'crosshair';
      setCursorMode((prev) => (prev === next ? prev : next));
    },
    [disabled],
  );

  const syncReadout = useCallback((pt: CurvePoint | null) => {
    if (!pt) {
      setReadout((prev) => (prev === null ? prev : null));
      return;
    }
    const inVal = Math.round(pt[0] * 255);
    const outVal = Math.round(pt[1] * 255);
    setReadout((prev) =>
      prev && prev[0] === inVal && prev[1] === outVal ? prev : [inVal, outVal],
    );
  }, []);

  const paint = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;
    const cssW = canvas.clientWidth || 272;
    const cssH = canvas.clientHeight || 252;
    const pxW = Math.max(1, Math.round(cssW * dpr));
    const pxH = Math.max(1, Math.round(cssH * dpr));
    if (canvas.width !== pxW || canvas.height !== pxH) {
      canvas.width = pxW;
      canvas.height = pxH;
    }

    const left = PLOT_PAD_PX;
    const top = PLOT_PAD_PX;
    const w = Math.max(1, cssW - PLOT_PAD_PX * 2);
    const h = Math.max(1, cssH - PLOT_PAD_PX * 2);
    const c = colorsRef.current;
    const cur = localCurveRef.current;
    const ch = isBw ? 'rgb' : channel;

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, cssW, cssH);

    // 1. 4×4 精密网格线 + 绘图外框微线
    for (const frac of [0, 0.25, 0.5, 0.75, 1]) {
      const gx = Math.round(left + w * frac);
      const gy = Math.round(top + h * frac);
      ctx.save();
      ctx.fillStyle = c.histGrid;
      if (frac === 0 || frac === 1) ctx.globalAlpha = 0.65;
      ctx.fillRect(gx, top, 1, h);
      ctx.fillRect(left, gy, w, 1);
      ctx.restore();
    }

    // 2. 当前通道的实时直方图背景（横轴与 sRGB 感知曲线 1:1 对齐）
    const hist = histRef.current;
    if (hist && hist.luma.length > 1) {
      const bins = ch === 'rgb' ? hist.luma : ch === 'r' ? hist.r : ch === 'g' ? hist.g : hist.b;
      const n = bins.length;
      const step = w / (n - 1);
      const yBot = top + h;
      const usableH = h * 0.88;

      ctx.save();
      ctx.beginPath();
      ctx.moveTo(left, yBot);
      for (let i = 0; i < n; i++) {
        const x = left + i * step;
        const v = Math.max(0, Math.min(1, bins[i] ?? 0));
        ctx.lineTo(x, yBot - v * usableH);
      }
      ctx.lineTo(left + w, yBot);
      ctx.closePath();
      if (ch === 'rgb') {
        ctx.fillStyle = c.histLumaFill;
      } else {
        ctx.fillStyle = channelStrokeColor(ch, c);
        ctx.globalAlpha = 0.16;
      }
      ctx.fill();
      ctx.restore();
    }

    // 3. 对角恒等参考线 y = x
    ctx.save();
    ctx.beginPath();
    ctx.moveTo(left, top + h);
    ctx.lineTo(left + w, top);
    ctx.strokeStyle = c.histGrid;
    ctx.lineWidth = 1;
    ctx.stroke();
    ctx.restore();

    const strokeSpline = (
      pts: readonly CurvePoint[],
      samples: number,
      width: number,
      color: string,
      alpha: number,
    ) => {
      const ys = sampleCurveChannel(pts, samples);
      if (ys.length < 2) return;
      const denom = samples - 1;
      ctx.save();
      ctx.beginPath();
      for (let i = 0; i < ys.length; i++) {
        const x = left + (i / denom) * w;
        const y = top + (1 - ys[i]) * h;
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.strokeStyle = color;
      ctx.lineWidth = width;
      ctx.lineJoin = 'round';
      ctx.lineCap = 'round';
      ctx.globalAlpha = alpha;
      ctx.stroke();
      ctx.restore();
    };

    // 4. 彩色胶片下叠加其余非恒等通道浅色参考曲线
    if (!isBw) {
      for (const other of CURVE_CHANNELS) {
        if (other === ch || isCurveChannelIdentity(cur, other)) continue;
        strokeSpline(cur[other], GHOST_CURVE_SAMPLES, 1, channelStrokeColor(other, c), 0.36);
      }
    }

    // 5. 当前激活通道主曲线
    const activePts = cur[ch];
    const strokeCol = channelStrokeColor(ch, c);
    strokeSpline(activePts, ACTIVE_CURVE_SAMPLES, 1.75, strokeCol, 1);

    // 6. 控制点句柄圆环
    const drag = dragRef.current;
    const hovered = hoveredRef.current;
    const selected = selectedRef.current;
    for (let i = 0; i < activePts.length; i++) {
      const [pxNorm, pyNorm] = activePts[i];
      const cx = left + pxNorm * w;
      const cy = top + (1 - pyNorm) * h;
      const isDragging = drag !== null && !drag.pendingDelete && drag.index === i;
      const isHot = isDragging || hovered === i || selected === i;
      const radius = isHot ? 5 : 4;

      ctx.save();
      ctx.beginPath();
      ctx.arc(cx, cy, radius, 0, Math.PI * 2);
      if (isDragging) {
        ctx.fillStyle = strokeCol;
        ctx.fill();
        ctx.strokeStyle = c.recessedDeep;
        ctx.lineWidth = 1.5;
        ctx.stroke();
      } else {
        ctx.fillStyle = c.recessedDeep;
        ctx.fill();
        ctx.strokeStyle = strokeCol;
        ctx.lineWidth = isHot ? 2 : 1.5;
        ctx.stroke();
      }
      ctx.restore();
    }

    ctx.restore();
  }, [channel, isBw]);

  // 主题变化时刷新解析后的 CSS 令牌并重绘
  useEffect(() => {
    const resolved = readCurveColors();
    colorsRef.current = resolved;
    setColors(resolved);
    paint();
  }, [themeKey, paint]);

  // 外部曲线状态变更（打开照片、撤销重做、重置、粘贴）时同步
  useEffect(() => {
    if (dragRef.current) return;
    localCurveRef.current = curve;
    selectedRef.current = null;
    hoveredRef.current = null;
    setModMask(channelModifiedMask(curve));
    syncReadout(null);
    syncCursor(false, null);
    paint();
  }, [curve, paint, syncCursor, syncReadout]);

  // 黑白切回时归位 RGB 通道
  useEffect(() => {
    if (isBw && channel !== 'rgb') {
      setChannel('rgb');
    }
    dragRef.current = null;
    hoveredRef.current = null;
    selectedRef.current = null;
    syncReadout(null);
    syncCursor(false, null);
    paint();
  }, [isBw, channel, paint, syncCursor, syncReadout]);

  // 禁用（无照片）时清空直方图底图与交互状态
  useEffect(() => {
    if (disabled) {
      histRef.current = null;
      dragRef.current = null;
      hoveredRef.current = null;
      selectedRef.current = null;
      syncReadout(null);
      syncCursor(false, null);
      paint();
    }
  }, [disabled, paint, syncCursor, syncReadout]);

  // 订阅实时直方图流（零父树重渲染）
  useEffect(() => {
    if (!transport) return;
    return transport.onHistogram((hist) => {
      if (disabledRef.current) return;
      histRef.current = hist;
      paint();
    });
  }, [transport, paint]);

  // 容器尺寸变化时重绘高清 canvas
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(() => paint());
    ro.observe(canvas);
    return () => ro.disconnect();
  }, [paint]);

  const getPlotMetrics = (canvas: HTMLCanvasElement) => {
    const rect = canvas.getBoundingClientRect();
    const w = Math.max(1, rect.width - PLOT_PAD_PX * 2);
    const h = Math.max(1, rect.height - PLOT_PAD_PX * 2);
    return { rect, left: PLOT_PAD_PX, top: PLOT_PAD_PX, w, h };
  };

  const clientToData = (canvas: HTMLCanvasElement, clientX: number, clientY: number): CurvePoint => {
    const { rect, left, top, w, h } = getPlotMetrics(canvas);
    const localX = clientX - rect.left;
    const localY = clientY - rect.top;
    const x = Math.max(0, Math.min(1, (localX - left) / w));
    const y = Math.max(0, Math.min(1, 1 - (localY - top) / h));
    return [round4(x), round4(y)];
  };

  const hitPoint = (
    canvas: HTMLCanvasElement,
    pts: readonly CurvePoint[],
    clientX: number,
    clientY: number,
  ): number | null => {
    const { rect, left, top, w, h } = getPlotMetrics(canvas);
    const localX = clientX - rect.left;
    const localY = clientY - rect.top;
    let bestIdx: number | null = null;
    let bestDist = Infinity;
    for (let i = 0; i < pts.length; i++) {
      const cx = left + pts[i][0] * w;
      const cy = top + (1 - pts[i][1]) * h;
      const dist = Math.hypot(localX - cx, localY - cy);
      if (dist <= HIT_RADIUS_PX && dist < bestDist) {
        bestIdx = i;
        bestDist = dist;
      }
    }
    return bestIdx;
  };

  const isOutsideDeleteZone = (
    canvas: HTMLCanvasElement,
    clientX: number,
    clientY: number,
  ): boolean => {
    const rect = canvas.getBoundingClientRect();
    return (
      clientX < rect.left - DRAG_DELETE_MARGIN_PX ||
      clientX > rect.right + DRAG_DELETE_MARGIN_PX ||
      clientY < rect.top - DRAG_DELETE_MARGIN_PX ||
      clientY > rect.bottom + DRAG_DELETE_MARGIN_PX
    );
  };

  const applyDragPreview = useCallback(() => {
    const drag = dragRef.current;
    if (!drag) return;
    const nextPts = drag.workingPoints.map(([x, y]): CurvePoint => [x, y]);
    if (drag.pendingDelete && drag.index > 0 && drag.index + 1 < nextPts.length) {
      nextPts.splice(drag.index, 1);
    }
    const next = cloneToneCurve(drag.before);
    next[drag.channel] = nextPts;
    if (!toneCurvesEqual(localCurveRef.current, next)) {
      localCurveRef.current = next;
      const mask = channelModifiedMask(next);
      setModMask((prev) => (prev === mask ? prev : mask));
      onPreviewCurve(next);
    }
    syncReadout(drag.pendingDelete ? null : drag.workingPoints[drag.index] ?? null);
    paint();
  }, [onPreviewCurve, paint, syncReadout]);

  const removeOrResetPoint = useCallback(
    (ch: CurveChannel, idx: number) => {
      const cur = localCurveRef.current;
      const next = cloneToneCurve(cur);
      const pts = next[ch];
      if (idx < 0 || idx >= pts.length) return;
      if (idx === 0) {
        pts[0] = [0, 0];
      } else if (idx === pts.length - 1) {
        pts[idx] = [1, 1];
      } else {
        pts.splice(idx, 1);
      }
      if (!toneCurvesEqual(next, cur)) {
        localCurveRef.current = next;
        selectedRef.current = null;
        hoveredRef.current = null;
        setModMask(channelModifiedMask(next));
        syncReadout(null);
        syncCursor(false, null);
        onCommitCurve(next);
        paint();
      }
    },
    [onCommitCurve, paint, syncCursor, syncReadout],
  );

  const finishDrag = useCallback(
    (canvas: HTMLCanvasElement | null, pointerId?: number) => {
      const drag = dragRef.current;
      if (!drag) return;
      if (pointerId !== undefined && drag.pointerId !== pointerId) return;
      dragRef.current = null;
      if (canvas && canvas.hasPointerCapture(drag.pointerId)) {
        canvas.releasePointerCapture(drag.pointerId);
      }
      const finalPts = drag.workingPoints.map(([x, y]): CurvePoint => [x, y]);
      if (drag.pendingDelete && drag.index > 0 && drag.index + 1 < finalPts.length) {
        finalPts.splice(drag.index, 1);
        selectedRef.current = null;
        hoveredRef.current = null;
        syncReadout(null);
      } else {
        selectedRef.current = drag.index;
        syncReadout(finalPts[drag.index] ?? null);
      }
      const next = cloneToneCurve(drag.before);
      next[drag.channel] = finalPts;
      localCurveRef.current = next;
      setModMask(channelModifiedMask(next));
      syncCursor(false, hoveredRef.current);
      paint();
      if (!toneCurvesEqual(next, drag.before)) {
        onCommitCurve(next);
      }
    },
    [onCommitCurve, paint, syncCursor, syncReadout],
  );

  const handlePointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (disabled || e.button !== 0) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    e.preventDefault();

    const ch = activeChannel;
    const pts = localCurveRef.current[ch];

    // 双击已有控制点：内点删除，端点归位；双击空白处不加点
    if (e.detail >= 2) {
      dragRef.current = null;
      const idx = hitPoint(canvas, pts, e.clientX, e.clientY);
      if (idx !== null) {
        removeOrResetPoint(ch, idx);
      }
      return;
    }

    const hit = hitPoint(canvas, pts, e.clientX, e.clientY);
    if (hit !== null) {
      selectedRef.current = hit;
      hoveredRef.current = hit;
      dragRef.current = {
        pointerId: e.pointerId,
        channel: ch,
        index: hit,
        before: cloneToneCurve(localCurveRef.current),
        workingPoints: pts.map(([x, y]): CurvePoint => [x, y]),
        pendingDelete: false,
      };
      canvas.setPointerCapture(e.pointerId);
      syncCursor(true, hit);
      syncReadout(pts[hit]);
      paint();
      return;
    }

    // 单击空白处：点数未满且与邻点横向间距足够时插入新控制点，并直接进入拖动
    if (pts.length >= CURVE_MAX_POINTS) return;
    const [x, y] = clientToData(canvas, e.clientX, e.clientY);
    let insertIdx = 0;
    while (insertIdx < pts.length && pts[insertIdx][0] < x) {
      insertIdx++;
    }
    const leftOk = insertIdx === 0 || x - pts[insertIdx - 1][0] >= UI_MIN_X_GAP;
    const rightOk = insertIdx >= pts.length || pts[insertIdx][0] - x >= UI_MIN_X_GAP;
    if (!leftOk || !rightOk) return;

    const before = cloneToneCurve(localCurveRef.current);
    const working = pts.map(([px, py]): CurvePoint => [px, py]);
    working.splice(insertIdx, 0, [x, y]);
    selectedRef.current = insertIdx;
    hoveredRef.current = insertIdx;
    dragRef.current = {
      pointerId: e.pointerId,
      channel: ch,
      index: insertIdx,
      before,
      workingPoints: working,
      pendingDelete: false,
    };
    canvas.setPointerCapture(e.pointerId);
    syncCursor(true, insertIdx);
    applyDragPreview();
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (disabled) return;
    const canvas = canvasRef.current;
    if (!canvas) return;

    const drag = dragRef.current;
    if (drag && drag.pointerId === e.pointerId) {
      const len = drag.workingPoints.length;
      const isInterior = drag.index > 0 && drag.index + 1 < len;
      if (isInterior && isOutsideDeleteZone(canvas, e.clientX, e.clientY)) {
        if (!drag.pendingDelete) {
          drag.pendingDelete = true;
          applyDragPreview();
        }
        return;
      }
      drag.pendingDelete = false;
      const [rawX, rawY] = clientToData(canvas, e.clientX, e.clientY);
      const minX =
        drag.index === 0 ? 0 : Math.min(1, drag.workingPoints[drag.index - 1][0] + UI_MIN_X_GAP);
      const maxX =
        drag.index + 1 >= len
          ? 1
          : Math.max(0, drag.workingPoints[drag.index + 1][0] - UI_MIN_X_GAP);
      const x = round4(Math.max(minX, Math.min(Math.max(minX, maxX), rawX)));
      const y = round4(Math.max(0, Math.min(1, rawY)));
      drag.workingPoints[drag.index] = [x, y];
      applyDragPreview();
      return;
    }

    const pts = localCurveRef.current[activeChannel];
    const hit = hitPoint(canvas, pts, e.clientX, e.clientY);
    if (hoveredRef.current !== hit) {
      hoveredRef.current = hit;
      syncCursor(false, hit);
      const activeIdx = hit ?? selectedRef.current;
      syncReadout(activeIdx !== null ? pts[activeIdx] ?? null : null);
      paint();
    }
  };

  const handlePointerUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    finishDrag(canvasRef.current, e.pointerId);
  };

  const handlePointerLeave = () => {
    if (dragRef.current) return;
    if (hoveredRef.current !== null) {
      hoveredRef.current = null;
      syncCursor(false, null);
      const sel = selectedRef.current;
      const pts = localCurveRef.current[activeChannel];
      syncReadout(sel !== null ? pts[sel] ?? null : null);
      paint();
    }
  };

  const handleContextMenu = (e: React.MouseEvent<HTMLCanvasElement>) => {
    e.preventDefault();
    if (disabled) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ch = activeChannel;
    const hit = hitPoint(canvas, localCurveRef.current[ch], e.clientX, e.clientY);
    if (hit !== null) {
      dragRef.current = null;
      removeOrResetPoint(ch, hit);
    }
  };

  const handleResetActiveChannel = () => {
    if (disabled) return;
    const ch = activeChannel;
    if (isCurveChannelIdentity(localCurveRef.current, ch)) return;
    dragRef.current = null;
    hoveredRef.current = null;
    selectedRef.current = null;
    const next = resetCurveChannel(localCurveRef.current, ch);
    localCurveRef.current = next;
    setModMask(channelModifiedMask(next));
    syncReadout(null);
    syncCursor(false, null);
    paint();
    onCommitCurve(next);
  };

  const channelMeta = useMemo(
    () =>
      [
        {
          id: 'rgb' as const,
          bit: 1,
          label: t('curve.channel_rgb'),
          tooltip: t('curve.channel_rgb_tooltip'),
        },
        {
          id: 'r' as const,
          bit: 2,
          label: t('curve.channel_r'),
          tooltip: t('curve.channel_r_tooltip'),
        },
        {
          id: 'g' as const,
          bit: 4,
          label: t('curve.channel_g'),
          tooltip: t('curve.channel_g_tooltip'),
        },
        {
          id: 'b' as const,
          bit: 8,
          label: t('curve.channel_b'),
          tooltip: t('curve.channel_b_tooltip'),
        },
      ] as const,
    [t],
  );

  const activeBit =
    activeChannel === 'rgb' ? 1 : activeChannel === 'r' ? 2 : activeChannel === 'g' ? 4 : 8;
  const activeModified = !disabled && (modMask & activeBit) !== 0;

  const cursorClass =
    cursorMode === 'grabbing'
      ? 'cursor-grabbing'
      : cursorMode === 'grab'
        ? 'cursor-grab'
        : cursorMode === 'crosshair'
          ? 'cursor-crosshair'
          : 'cursor-default';

  return (
    <div className="flex w-full flex-col gap-2">
      {/* 顶部栏：通道分段选择器（彩胶片 RGB/R/G/B，黑白胶片仅显示 RGB + 提示）+ 单通道复位 */}
      <div className="flex w-full items-center justify-between gap-1.5">
        {isBw ? (
          <div className="flex min-w-0 items-center gap-1.5">
            <span className="instrument-badge inline-flex items-center gap-1 px-1.5 py-[1.5px]">
              <span
                className="h-[5px] w-[5px] shrink-0 rounded-full"
                style={{ backgroundColor: channelDotColor('rgb', colors) }}
              />
              <span className="text-[10.5px] font-medium text-studio-fg">
                {t('curve.channel_rgb')}
              </span>
            </span>
            <span className="truncate text-[10px] text-studio-tertiary">
              {t('curve.bw_only_rgb')}
            </span>
          </div>
        ) : (
          <div
            role="radiogroup"
            aria-label={t('inspector.curve_section')}
            className="instrument-recessed flex flex-1 items-center gap-[2px] p-[2px]"
          >
            {channelMeta.map((item) => {
              const selected = item.id === activeChannel;
              const modified = !disabled && (modMask & item.bit) !== 0;
              return (
                <button
                  key={item.id}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  title={item.tooltip}
                  disabled={disabled}
                  onClick={() => {
                    if (!disabled && item.id !== channel) {
                      setChannel(item.id);
                    }
                  }}
                  className={`flex h-[20px] flex-1 items-center justify-center gap-1 rounded-segment transition-colors duration-75 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring ${
                    disabled ? 'cursor-default opacity-45' : 'cursor-pointer'
                  } ${
                    selected
                      ? 'instrument-keycap-active text-studio-fg font-medium'
                      : 'border border-transparent text-studio-muted hover:text-studio-fg'
                  }`}
                >
                  <span
                    className="h-[5.5px] w-[5.5px] shrink-0 rounded-full"
                    style={{ backgroundColor: channelDotColor(item.id, colors) }}
                  />
                  <span className="text-[10.5px] leading-none">{item.label}</span>
                  {modified && (
                    <span className="h-[3.5px] w-[3.5px] shrink-0 rounded-full bg-studio-accent-red" />
                  )}
                </button>
              );
            })}
          </div>
        )}

        {activeModified && (
          <StudioButton
            onClick={handleResetActiveChannel}
            title={t('curve.reset_channel')}
            aria-label={t('curve.reset_channel')}
            className="h-[20px] px-1"
          >
            <RotateCcw className="h-[11px] w-[11px]" strokeWidth={1.75} />
          </StudioButton>
        )}
      </div>

      {/* 曲线示波窗画布（大尺寸近方形光学示波窗，充分利用右栏空间） */}
      <div
        className={`instrument-recessed-deep relative h-[252px] w-full overflow-hidden select-none ${
          disabled ? 'opacity-50' : ''
        }`}
      >
        <canvas
          ref={canvasRef}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onPointerCancel={handlePointerUp}
          onPointerLeave={handlePointerLeave}
          onContextMenu={handleContextMenu}
          className={`block h-full w-full touch-none ${cursorClass}`}
        />
      </div>

      {/* 底部精密坐标读数条 / 交互提示 */}
      <div className="instrument-recessed flex h-[22px] w-full items-center justify-between gap-1.5 px-2">
        {readout ? (
          <>
            <span className="inline-flex items-center gap-1">
              <span
                className="h-[5px] w-[5px] shrink-0 rounded-full"
                style={{ backgroundColor: channelDotColor(activeChannel, colors) }}
              />
              <span className="text-[10px] font-medium text-studio-muted">
                {channelMeta.find((c) => c.id === activeChannel)?.label ?? t('curve.channel_rgb')}
              </span>
            </span>
            <span className="font-mono-nums text-[10.5px] font-medium text-studio-fg">
              {t('curve.readout', { in_val: readout[0], out_val: readout[1] })}
            </span>
          </>
        ) : (
          <span
            className={`truncate text-[9.5px] text-studio-tertiary ${disabled ? 'opacity-45' : ''}`}
          >
            {t('curve.hint')}
          </span>
        )}
      </div>
    </div>
  );
});
