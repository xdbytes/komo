import { useCallback, useRef, useState } from 'react';
import type { CropHandle, CropInfo } from '../../engine/types';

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
}: {
  stageCssW: number;
  stageCssH: number;
  fitPaddingCss: number;
  cropInfo: CropInfo;
  fineGrid: boolean;
  onDragStart: () => void;
  onDragDelta: (handle: CropHandle, du: number, dv: number) => void;
  onDragEnd: () => void;
}) {
  const overlayRef = useRef<HTMLDivElement | null>(null);
  const [hoverHandle, setHoverHandle] = useState<CropHandle | null>(null);
  const [dragHandle, setDragHandle] = useState<CropHandle | null>(null);
  const dragRef = useRef<{
    handle: CropHandle;
    startX: number;
    startY: number;
    stageW: number;
    stageH: number;
  } | null>(null);

  // 与引擎 `WebEngine::render_crop_frame` 同一套 fit_scale 落位公式，像素级精准对齐 WebGPU 底层旋转原片。
  const availW = Math.max(1, stageCssW - fitPaddingCss * 2);
  const availH = Math.max(1, stageCssH - fitPaddingCss * 2);
  const scale = Math.min(
    availW / Math.max(1, cropInfo.stageCanvasWidth),
    availH / Math.max(1, cropInfo.stageCanvasHeight),
  );
  const sw = Math.max(1, cropInfo.stageCanvasWidth * scale);
  const sh = Math.max(1, cropInfo.stageCanvasHeight * scale);
  const sl = (stageCssW - sw) * 0.5;
  const st = (stageCssH - sh) * 0.5;

  const [u0, v0, u1, v1] = cropInfo.cropRect;
  const cLeft = Math.max(0, Math.min(stageCssW, sl + u0 * sw));
  const cTop = Math.max(0, Math.min(stageCssH, st + v0 * sh));
  const cRight = Math.max(cLeft + 1, Math.min(stageCssW, sl + u1 * sw));
  const cBottom = Math.max(cTop + 1, Math.min(stageCssH, st + v1 * sh));
  const cW = Math.max(1, cRight - cLeft);
  const cH = Math.max(1, cBottom - cTop);

  const localPoint = useCallback((clientX: number, clientY: number) => {
    const rect = overlayRef.current?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return { x: clientX - rect.left, y: clientY - rect.top };
  }, []);

  const handlePointerDown = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      if (e.button !== 0) return;
      e.stopPropagation();
      const pt = localPoint(e.clientX, e.clientY);
      const hit = hitTestCropHandle(pt.x, pt.y, cLeft, cTop, cW, cH);
      if (!hit) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      dragRef.current = {
        handle: hit,
        startX: e.clientX,
        startY: e.clientY,
        stageW: sw,
        stageH: sh,
      };
      setDragHandle(hit);
      setHoverHandle(hit);
      onDragStart();
    },
    [localPoint, cLeft, cTop, cW, cH, sw, sh, onDragStart],
  );

  const handlePointerMove = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      const drag = dragRef.current;
      if (drag) {
        e.stopPropagation();
        const du = (e.clientX - drag.startX) / Math.max(1, drag.stageW);
        const dv = (e.clientY - drag.startY) / Math.max(1, drag.stageH);
        onDragDelta(drag.handle, du, dv);
        return;
      }
      const pt = localPoint(e.clientX, e.clientY);
      const hit = hitTestCropHandle(pt.x, pt.y, cLeft, cTop, cW, cH);
      setHoverHandle((prev) => (prev === hit ? prev : hit));
    },
    [localPoint, cLeft, cTop, cW, cH, onDragDelta],
  );

  const finishDrag = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      if (!dragRef.current) return;
      e.stopPropagation();
      dragRef.current = null;
      setDragHandle(null);
      if (e.currentTarget.hasPointerCapture(e.pointerId)) {
        e.currentTarget.releasePointerCapture(e.pointerId);
      }
      onDragEnd();
    },
    [onDragEnd],
  );

  const activeHandle = dragHandle ?? hoverHandle;
  const cursor = cursorForHandle(activeHandle, dragHandle !== null);
  const divisions = fineGrid ? 9 : 3;
  const arm = Math.max(6, Math.min(18, cW * 0.28, cH * 0.28));
  const thickness = 2.5;
  const midBar = 22;

  const handleFill = (h: CropHandle) =>
    activeHandle === h ? 'var(--accent-red)' : 'rgba(255,255,255,0.98)';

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

        {/* 四角 L 型精加工控制柄 */}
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
            <rect x={bar.x} y={bar.y} width={bar.w} height={bar.hh} fill={handleFill(bar.h)} />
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
                fill={handleFill('top')}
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
                fill={handleFill('bottom')}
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
                fill={handleFill('left')}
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
                fill={handleFill('right')}
              />
            </g>
          </>
        )}
      </svg>
    </div>
  );
}
