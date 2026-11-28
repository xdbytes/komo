import { useEffect, useRef, useState } from 'react';
import type { HistogramData, RenderTransport } from '../../engine/types';
import { useI18n } from '../../i18n';

/**
 * 极简直方图（1:1 复刻 crates/spektrum-desktop/src/ui/histogram.rs）：
 * - 独立轻组件，直接订阅 `transport.onHistogram`，仅重绘自身 `<canvas>`；
 * - 严禁直方图推送触发参数面板或编辑器整树重渲染；
 * - 高度 64 px，附 3 条暗房分区参考线（25% / 50% / 75%）及左上/右上 5 px 暗部/高光溢出微指示点。
 */
export function HistogramPanel({
  transport,
  hasPhoto,
  themeKey,
}: {
  transport: RenderTransport | null;
  hasPhoto: boolean;
  themeKey: string;
}) {
  const { t } = useI18n();
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const lastDataRef = useRef<HistogramData | null>(null);
  const [clipState, setClipState] = useState<{
    hasData: boolean;
    shadowClip: boolean;
    highlightClip: boolean;
  }>({ hasData: false, shadowClip: false, highlightClip: false });

  const paint = (data: HistogramData | null) => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const dpr = window.devicePixelRatio || 1;
    const cssW = canvas.clientWidth || 272;
    const cssH = canvas.clientHeight || 64;
    const pxW = Math.max(1, Math.round(cssW * dpr));
    const pxH = Math.max(1, Math.round(cssH * dpr));
    if (canvas.width !== pxW || canvas.height !== pxH) {
      canvas.width = pxW;
      canvas.height = pxH;
    }

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, cssW, cssH);

    const styles = getComputedStyle(document.documentElement);
    const gridCol = styles.getPropertyValue('--hist-grid').trim();
    const redCol = styles.getPropertyValue('--hist-red').trim();
    const greenCol = styles.getPropertyValue('--hist-green').trim();
    const blueCol = styles.getPropertyValue('--hist-blue').trim();
    const lumaCol = styles.getPropertyValue('--hist-luma-stroke').trim();

    // 3 条暗房分区参考线（25% / 50% / 75%）
    ctx.fillStyle = gridCol;
    for (const frac of [0.25, 0.5, 0.75]) {
      ctx.fillRect(Math.round(cssW * frac), 0, 1, cssH);
    }

    if (data && data.luma.length > 1) {
      const padTop = 4;
      const usableH = Math.max(1, cssH - padTop);
      const n = data.luma.length;
      const step = cssW / (n - 1);

      const paintArea = (bins: number[], fill: string) => {
        ctx.beginPath();
        ctx.moveTo(0, cssH);
        for (let i = 0; i < n; i++) {
          const x = i * step;
          const v = Math.max(0, Math.min(1, bins[i] ?? 0));
          ctx.lineTo(x, cssH - v * usableH);
        }
        ctx.lineTo(cssW, cssH);
        ctx.closePath();
        ctx.fillStyle = fill;
        ctx.fill();
      };

      paintArea(data.r, redCol);
      paintArea(data.g, greenCol);
      paintArea(data.b, blueCol);

      ctx.beginPath();
      for (let i = 0; i < n; i++) {
        const x = i * step;
        const v = Math.max(0, Math.min(1, data.luma[i] ?? 0));
        const y = cssH - v * usableH;
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.strokeStyle = lumaCol;
      ctx.lineWidth = 1.15;
      ctx.stroke();
    }

    ctx.restore();
  };

  useEffect(() => {
    if (!hasPhoto) {
      lastDataRef.current = null;
      setClipState((prev) =>
        prev.hasData ? { hasData: false, shadowClip: false, highlightClip: false } : prev,
      );
      paint(null);
    }
  }, [hasPhoto]);

  useEffect(() => {
    paint(lastDataRef.current);
  }, [themeKey]);

  useEffect(() => {
    if (!transport) return;
    return transport.onHistogram((hist) => {
      lastDataRef.current = hist;
      paint(hist);
      setClipState((prev) => {
        if (
          prev.hasData &&
          prev.shadowClip === hist.shadowClip &&
          prev.highlightClip === hist.highlightClip
        ) {
          return prev;
        }
        return {
          hasData: true,
          shadowClip: hist.shadowClip,
          highlightClip: hist.highlightClip,
        };
      });
    });
  }, [transport]);

  return (
    <div className="relative h-16 w-full shrink-0 overflow-hidden rounded-control bg-studio-control">
      <canvas ref={canvasRef} className="block h-full w-full" />

      {clipState.hasData ? (
        <div className="pointer-events-none absolute inset-x-1.5 top-1 flex items-center justify-between">
          <div
            className="pointer-events-auto p-0.5"
            title={
              clipState.shadowClip
                ? t('histogram.shadow_clip_active')
                : t('histogram.shadow_clip_idle')
            }
          >
            <div
              className={`h-[5px] w-[5px] rounded-full ${
                clipState.shadowClip ? 'bg-studio-clip-shadow' : 'bg-studio-clip-idle'
              }`}
            />
          </div>
          <div
            className="pointer-events-auto p-0.5"
            title={
              clipState.highlightClip
                ? t('histogram.highlight_clip_active')
                : t('histogram.highlight_clip_idle')
            }
          >
            <div
              className={`h-[5px] w-[5px] rounded-full ${
                clipState.highlightClip ? 'bg-studio-clip-highlight' : 'bg-studio-clip-idle'
              }`}
            />
          </div>
        </div>
      ) : (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center text-[10px] text-studio-muted opacity-65">
          {t('histogram.empty')}
        </div>
      )}
    </div>
  );
}
