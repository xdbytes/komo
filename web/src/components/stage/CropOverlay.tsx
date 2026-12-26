import { useCallback, useEffect, useRef, useState } from 'react';
import type { CropHandle, CropInfo } from '../../engine/types';

const CROP_VIEW_ANIM_MS = 200;

function hitTestCropHandle(
  x: number,
  y: number,
  left: number,
  top: number,
  width: number,
  height: number,
): CropHandle | null {
  const w = Math.max(1, width);
  const h = Math.max(1, height);
  const right = left + w;
  const bottom = top + h;
  const cornerR = Math.max(6, Math.min(14, w * 0.35, h * 0.35));
  const edgeR = Math.max(5, Math.min(10, w * 0.25, h * 0.25));

  const near = (ax: number, ay: number) => Math.abs(x - ax) <= cornerR && Math.abs(y - ay) <= cornerR;
  if (near(left, top)) return 'top_left';
  if (near(right, top)) return 'top_right';
  if (near(left, bottom)) return 'bottom_left';
  if (near(right, bottom)) return 'bottom_right';

  if (x >= left - edgeR && x <= right + edgeR) {
    if (Math.abs(y - top) <= edgeR) return 'top';
    if (Math.abs(y - bottom) <= edgeR) return 'bottom';
  }
  if (y >= top - edgeR && y <= bottom + edgeR) {
    if (Math.abs(x - left) <= edgeR) return 'left';
    if (Math.abs(x - right) <= edgeR) return 'right';
  }
  if (x >= left && x <= right && y >= top && y <= bottom) {
    return 'move';
  }
  return null;
}

function cursorForHandle(handle: CropHandle | null, dragging: boolean): string {
  switch (handle) {
    case 'top_left':
    case 'bottom_right':
      return 'nwse-resize';
    case 'top_right':
    case 'bottom_left':
      return 'nesw-resize';
    case 'left':
    case 'right':
      return 'ew-resize';
    case 'top':
    case 'bottom':
      return 'ns-resize';
    case 'move':
      return dragging ? 'grabbing' : 'grab';
    default:
      return 'default';
  }
}

export function CropOverlay({
  stageCssW,
  stageCssH,
  fitPaddingCss,
  cropInfo,
  fineGrid,
  onDragStart,
  onDragDelta,
  onDragEnd,
  onCropZoom,
  onCropPan,
  onCropViewRectChange,
}: {
  stageCssW: number;
  stageCssH: number;
  fitPaddingCss: number;
  cropInfo: CropInfo;
  fineGrid: boolean;
  onDragStart: (handle: CropHandle) => void;
  onDragDelta: (handle: CropHandle, du: number, dv: number) => void;
  onDragEnd: () => void;
  onCropZoom: (factor: number, anchorX: number, anchorY: number) => void;
  onCropPan: (du: number, dv: number) => void;
  onCropViewRectChange: (rect: [number, number, number, number] | null) => void;
}) {
  const overlayRef = useRef<HTMLDivElement | null>(null);
  const [hoverHandle, setHoverHandle] = useState<CropHandle | null>(null);
  const [dragHandle, setDragHandle] = useState<CropHandle | null>(null);
  const [frozenViewRect, setFrozenViewRect] = useState<[number, number, number, number] | null>(
    null,
  );
  const [animViewRect, setAnimViewRect] = useState<[number, number, number, number] | null>(null);
  const animRafRef = useRef<number | null>(null);
  const cropRectRef = useRef<[number, number, number, number]>(cropInfo.cropRect);
  cropRectRef.current = cropInfo.cropRect;

  const dragRef = useRef<{
    handle: CropHandle;
    startX: number;
    startY: number;
    stageW: number;
    stageH: number;
  } | null>(null);

  const cancelViewAnim = useCallback(() => {
    if (animRafRef.current !== null) {
      window.cancelAnimationFrame(animRafRef.current);
      animRafRef.current = null;
    }
    setAnimViewRect(null);
  }, []);

  useEffect(() => {
    return () => {
      if (animRafRef.current !== null) {
        window.cancelAnimationFrame(animRafRef.current);
      }
    };
  }, []);

  // 舞台尺寸变化（90° 旋转、镜像、水平校正等）时立即清除冻结与回中动画。
  useEffect(() => {
    if (!dragRef.current) {
      setFrozenViewRect(null);
      cancelViewAnim();
    }
  }, [cropInfo.stageCanvasWidth, cropInfo.stageCanvasHeight, cancelViewAnim]);

  // 与引擎 `WebEngine::render_crop_frame` 同一套取景窗公式，像素级精准对齐 WebGPU 底层旋转原片。
  const viewRect = frozenViewRect ?? animViewRect ?? cropInfo.cropRect;
  const [vu0, vv0, vu1, vv1] = viewRect;
  const availW = Math.max(1, stageCssW - fitPaddingCss * 2);
  const availH = Math.max(1, stageCssH - fitPaddingCss * 2);
  const swPx = Math.max(1, cropInfo.stageCanvasWidth);
  const shPx = Math.max(1, cropInfo.stageCanvasHeight);
  const rw = Math.max(1, (vu1 - vu0) * swPx);
  const rh = Math.max(1, (vv1 - vv0) * shPx);
  const scale = Math.min(availW / rw, availH / rh);
  const sw = Math.max(1, swPx * scale);
  const sh = Math.max(1, shPx * scale);
  const sl = stageCssW * 0.5 - (vu0 + vu1) * 0.5 * sw;
  const st = stageCssH * 0.5 - (vv0 + vv1) * 0.5 * sh;

  const [u0, v0, u1, v1] = cropInfo.cropRect;
  const cLeft = Math.max(0, Math.min(stageCssW, sl + u0 * sw));
  const cTop = Math.max(0, Math.min(stageCssH, st + v0 * sh));
  const cRight = Math.max(cLeft + 1, Math.min(stageCssW, sl + u1 * sw));
  const cBottom = Math.max(cTop + 1, Math.min(stageCssH, st + v1 * sh));
  const cW = Math.max(1, cRight - cLeft);
  const cH = Math.max(1, cBottom - cTop);

  const geomRef = useRef({ cLeft, cTop, cW, cH, sw, sh });
  geomRef.current = { cLeft, cTop, cW, cH, sw, sh };

  const localPoint = useCallback((clientX: number, clientY: number) => {
    const rect = overlayRef.current?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return { x: clientX - rect.left, y: clientY - rect.top };
  }, []);

  // 非被动滚轮 / 触控板捏合 / 触控板双指平移：取景窗模型下直接缩放或拖移框下底图。
  useEffect(() => {
    const el = overlayRef.current;
    if (!el) return;

    const zoomAtClient = (factor: number, clientX: number, clientY: number) => {
      if (!Number.isFinite(factor) || Math.abs(factor - 1) < 1e-5) return;
      const rect = el.getBoundingClientRect();
      const { cLeft: cl, cTop: ct, cW: cw, cH: ch } = geomRef.current;
      const fx = (clientX - rect.left - cl) / Math.max(1, cw);
      const fy = (clientY - rect.top - ct) / Math.max(1, ch);
      setFrozenViewRect(null);
      cancelViewAnim();
      onCropZoom(factor, fx, fy);
    };

    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const isDiscreteMouseWheel =
        !e.ctrlKey &&
        !e.metaKey &&
        (e.deltaMode === 1 ||
          (e.deltaX === 0 && Math.abs(e.deltaY) >= 50 && Number.isInteger(e.deltaY)));

      if (e.ctrlKey || e.metaKey || isDiscreteMouseWheel) {
        let factor: number;
        if (e.deltaMode === 1) {
          factor = Math.exp(-e.deltaY * 0.14);
        } else if (Math.abs(e.deltaY) >= 50 && Number.isInteger(e.deltaY)) {
          factor = Math.exp(-Math.sign(e.deltaY) * 0.14);
        } else {
          factor = Math.exp(-e.deltaY / 100);
        }
        factor = Math.min(2, Math.max(0.5, factor));
        zoomAtClient(factor, e.clientX, e.clientY);
        return;
      }

      // 触控板双指滑移：自然方向平移框下底图（与 StagePane 的 panX - deltaX 一致）。
      const { sw: curSw, sh: curSh } = geomRef.current;
      if (Math.abs(e.deltaX) > 1e-4 || Math.abs(e.deltaY) > 1e-4) {
        setFrozenViewRect(null);
        cancelViewAnim();
        onCropPan(e.deltaX / Math.max(1, curSw), e.deltaY / Math.max(1, curSh));
      }
    };

    // Safari 触控板双指捏合走非标准 gesture* 事件。
    let gestureLast = 1;
    const onGestureStart = (e: Event) => {
      e.preventDefault();
      e.stopPropagation();
      gestureLast = 1;
    };
    const onGestureChange = (e: Event) => {
      e.preventDefault();
      e.stopPropagation();
      const g = e as Event & { scale?: number; clientX?: number; clientY?: number };
      const gs = typeof g.scale === 'number' && g.scale > 0 ? g.scale : 1;
      const factor = gs / gestureLast;
      gestureLast = gs;
      const rect = el.getBoundingClientRect();
      zoomAtClient(
        factor,
        g.clientX ?? rect.left + rect.width * 0.5,
        g.clientY ?? rect.top + rect.height * 0.5,
      );
    };
    const onGestureEnd = (e: Event) => {
      e.preventDefault();
      e.stopPropagation();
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
  }, [cancelViewAnim, onCropZoom, onCropPan]);

  const handlePointerDown = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      const pt = localPoint(e.clientX, e.clientY);
      const hit = hitTestCropHandle(pt.x, pt.y, cLeft, cTop, cW, cH) ?? 'move';
      e.currentTarget.setPointerCapture(e.pointerId);
      cancelViewAnim();
      if (hit !== 'move') {
        const frozen: [number, number, number, number] = [vu0, vv0, vu1, vv1];
        setFrozenViewRect(frozen);
        onCropViewRectChange(frozen);
      } else {
        setFrozenViewRect(null);
      }
      dragRef.current = {
        handle: hit,
        startX: e.clientX,
        startY: e.clientY,
        stageW: sw,
        stageH: sh,
      };
      setDragHandle(hit);
      setHoverHandle(hit);
      onDragStart(hit);
    },
    [
      localPoint,
      cLeft,
      cTop,
      cW,
      cH,
      sw,
      sh,
      vu0,
      vv0,
      vu1,
      vv1,
      cancelViewAnim,
      onCropViewRectChange,
      onDragStart,
    ],
  );

  const handlePointerMove = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      const drag = dragRef.current;
      if (drag) {
        e.stopPropagation();
        const du = (e.clientX - drag.startX) / Math.max(1, drag.stageW);
        const dv = (e.clientY - drag.startY) / Math.max(1, drag.stageH);
        // 取景窗模型：Move 为拖动框下底图（相对位移取反）；角/边为直接调节裁剪框。
        if (drag.handle === 'move') {
          onDragDelta('move', -du, -dv);
        } else {
          onDragDelta(drag.handle, du, dv);
        }
        return;
      }
      const pt = localPoint(e.clientX, e.clientY);
      const hit = hitTestCropHandle(pt.x, pt.y, cLeft, cTop, cW, cH) ?? 'move';
      setHoverHandle((prev) => (prev === hit ? prev : hit));
    },
    [localPoint, cLeft, cTop, cW, cH, onDragDelta],
  );

  const finishDrag = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      const drag = dragRef.current;
      if (!drag) return;
      e.stopPropagation();
      dragRef.current = null;
      setDragHandle(null);
      if (e.currentTarget.hasPointerCapture(e.pointerId)) {
        e.currentTarget.releasePointerCapture(e.pointerId);
      }
      onDragEnd();

      // 角/边手柄松手后：200 ms 三次缓出平滑放大并居中回正新裁剪框。
      if (drag.handle !== 'move' && frozenViewRect) {
        const from: [number, number, number, number] = [...frozenViewRect];
        setFrozenViewRect(null);
        const startTs = performance.now();
        const step = (now: number) => {
          const target = cropRectRef.current;
          const t = Math.min(1, Math.max(0, (now - startTs) / CROP_VIEW_ANIM_MS));
          const ease = 1 - (1 - t) ** 3;
          const interp: [number, number, number, number] = [
            from[0] + (target[0] - from[0]) * ease,
            from[1] + (target[1] - from[1]) * ease,
            from[2] + (target[2] - from[2]) * ease,
            from[3] + (target[3] - from[3]) * ease,
          ];
          if (t < 1) {
            setAnimViewRect(interp);
            onCropViewRectChange(interp);
            animRafRef.current = window.requestAnimationFrame(step);
          } else {
            animRafRef.current = null;
            setAnimViewRect(null);
            onCropViewRectChange(target);
          }
        };
        animRafRef.current = window.requestAnimationFrame(step);
      } else {
        setFrozenViewRect(null);
      }
    },
    [onDragEnd, frozenViewRect, onCropViewRectChange],
  );

  const activeHandle = dragHandle ?? hoverHandle;
  const cursor = cursorForHandle(activeHandle, dragHandle !== null);
  const divisions = fineGrid ? 9 : 3;
  const arm = Math.max(6, Math.min(18, cW * 0.28, cH * 0.28));
  const thickness = 2.5;
  const midBar = 22;

  const handleFill = 'rgba(255,255,255,0.98)';
  // 指向或拖动中的手柄描一圈白边，看起来粗一档
  const handleStroke = (h: CropHandle) => (activeHandle === h ? handleFill : 'none');

  return (
    <div
      ref={overlayRef}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={finishDrag}
      onPointerCancel={finishDrag}
      onPointerLeave={() => {
        if (!dragRef.current) setHoverHandle(null);
      }}
      onDoubleClick={(e) => e.stopPropagation()}
      className="absolute inset-0 z-10 select-none touch-none"
      style={{ cursor }}
    >
      <svg
        width={stageCssW}
        height={stageCssH}
        viewBox={`0 0 ${stageCssW} ${stageCssH}`}
        className="block h-full w-full overflow-visible"
      >
        {/* 四片无重叠中性暗化遮罩 */}
        {cTop > 0 && <rect x={0} y={0} width={stageCssW} height={cTop} fill="rgba(0,0,0,0.58)" />}
        {stageCssH > cBottom && (
          <rect
            x={0}
            y={cBottom}
            width={stageCssW}
            height={stageCssH - cBottom}
            fill="rgba(0,0,0,0.58)"
          />
        )}
        {cLeft > 0 && <rect x={0} y={cTop} width={cLeft} height={cH} fill="rgba(0,0,0,0.58)" />}
        {stageCssW > cRight && (
          <rect
            x={cRight}
            y={cTop}
            width={stageCssW - cRight}
            height={cH}
            fill="rgba(0,0,0,0.58)"
          />
        )}

        {/* 辅助网格：水平校正拖动时 9×9 对齐细格，其余 3×3 九宫格 */}
        {Array.from({ length: divisions - 1 }, (_, idx) => {
          const i = idx + 1;
          const frac = i / divisions;
          const isCenter = fineGrid && (i === 4 || i === 5);
          const alpha = fineGrid ? (isCenter ? 0.44 : 0.26) : dragHandle ? 0.56 : 0.38;
          const gx = Math.round(cLeft + cW * frac);
          const gy = Math.round(cTop + cH * frac);
          return (
            <g key={i}>
              <rect x={gx + 1} y={cTop} width={1} height={cH} fill="rgba(0,0,0,0.22)" />
              <rect x={gx} y={cTop} width={1} height={cH} fill={`rgba(255,255,255,${alpha})`} />
              <rect x={cLeft} y={gy + 1} width={cW} height={1} fill="rgba(0,0,0,0.22)" />
              <rect x={cLeft} y={gy} width={cW} height={1} fill={`rgba(255,255,255,${alpha})`} />
            </g>
          );
        })}

        {/* 裁剪框双线锐利边框 */}
        <rect
          x={cLeft - 0.5}
          y={cTop - 0.5}
          width={cW + 1}
          height={cH + 1}
          fill="none"
          stroke="rgba(0,0,0,0.52)"
          strokeWidth={1}
        />
        <rect
          x={cLeft + 0.5}
          y={cTop + 0.5}
          width={Math.max(1, cW - 1)}
          height={Math.max(1, cH - 1)}
          fill="none"
          stroke="rgba(255,255,255,0.92)"
          strokeWidth={1}
        />

        {/* 四角 L 型控制柄 */}
        {[
          // TopLeft
          { h: 'top_left' as CropHandle, x: cLeft - 1, y: cTop - 1, w: arm, hh: thickness },
          { h: 'top_left' as CropHandle, x: cLeft - 1, y: cTop - 1, w: thickness, hh: arm },
          // TopRight
          { h: 'top_right' as CropHandle, x: cRight + 1 - arm, y: cTop - 1, w: arm, hh: thickness },
          {
            h: 'top_right' as CropHandle,
            x: cRight + 1 - thickness,
            y: cTop - 1,
            w: thickness,
            hh: arm,
          },
          // BottomLeft
          {
            h: 'bottom_left' as CropHandle,
            x: cLeft - 1,
            y: cBottom + 1 - thickness,
            w: arm,
            hh: thickness,
          },
          {
            h: 'bottom_left' as CropHandle,
            x: cLeft - 1,
            y: cBottom + 1 - arm,
            w: thickness,
            hh: arm,
          },
          // BottomRight
          {
            h: 'bottom_right' as CropHandle,
            x: cRight + 1 - arm,
            y: cBottom + 1 - thickness,
            w: arm,
            hh: thickness,
          },
          {
            h: 'bottom_right' as CropHandle,
            x: cRight + 1 - thickness,
            y: cBottom + 1 - arm,
            w: thickness,
            hh: arm,
          },
        ].map((bar, idx) => (
          <g key={idx}>
            <rect
              x={bar.x - 1}
              y={bar.y - 1}
              width={bar.w + 2}
              height={bar.hh + 2}
              fill="rgba(0,0,0,0.6)"
            />
            <rect x={bar.x} y={bar.y} width={bar.w} height={bar.hh} fill={handleFill} stroke={handleStroke(bar.h)} strokeWidth={1.5} />
          </g>
        ))}

        {/* 四边中段控制柄（框足够宽/高时显示） */}
        {cW >= 56 && (
          <>
            <g>
              <rect
                x={cLeft + (cW - midBar) * 0.5 - 1}
                y={cTop - 2}
                width={midBar + 2}
                height={thickness + 2}
                fill="rgba(0,0,0,0.6)"
              />
              <rect
                x={cLeft + (cW - midBar) * 0.5}
                y={cTop - 1}
                width={midBar}
                height={thickness}
                fill={handleFill} stroke={handleStroke('top')} strokeWidth={1.5}
              />
            </g>
            <g>
              <rect
                x={cLeft + (cW - midBar) * 0.5 - 1}
                y={cBottom - thickness}
                width={midBar + 2}
                height={thickness + 2}
                fill="rgba(0,0,0,0.6)"
              />
              <rect
                x={cLeft + (cW - midBar) * 0.5}
                y={cBottom + 1 - thickness}
                width={midBar}
                height={thickness}
                fill={handleFill} stroke={handleStroke('bottom')} strokeWidth={1.5}
              />
            </g>
          </>
        )}
        {cH >= 56 && (
          <>
            <g>
              <rect
                x={cLeft - 2}
                y={cTop + (cH - midBar) * 0.5 - 1}
                width={thickness + 2}
                height={midBar + 2}
                fill="rgba(0,0,0,0.6)"
              />
              <rect
                x={cLeft - 1}
                y={cTop + (cH - midBar) * 0.5}
                width={thickness}
                height={midBar}
                fill={handleFill} stroke={handleStroke('left')} strokeWidth={1.5}
              />
            </g>
            <g>
              <rect
                x={cRight - thickness}
                y={cTop + (cH - midBar) * 0.5 - 1}
                width={thickness + 2}
                height={midBar + 2}
                fill="rgba(0,0,0,0.6)"
              />
              <rect
                x={cRight + 1 - thickness}
                y={cTop + (cH - midBar) * 0.5}
                width={thickness}
                height={midBar}
                fill={handleFill} stroke={handleStroke('right')} strokeWidth={1.5}
              />
            </g>
          </>
        )}
      </svg>
    </div>
  );
}
