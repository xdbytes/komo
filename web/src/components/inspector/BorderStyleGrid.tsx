import { memo } from 'react';
import type { BorderStyle } from '../../engine/types';
import { useI18n } from '../../i18n';
import { BORDER_STYLE_OPTIONS } from '../../utils/format';

/**
 * 单款边框样式的精密矢量示意图（1:1 对齐 crates/komo-desktop/src/ui/border_preview.rs）：
 * - 全部颜色取自 CSS 令牌变量，严禁散落硬编码色值，Titanium 暗钛与 Silver 银白双主题均保持高辨识度；
 * - 缩略图仅承担清晰样式辨识，实际成片由共享引擎绘制。
 */
function BorderThumbnailSvg({ style, isDark }: { style: BorderStyle; isDark: boolean }) {
  // 恒定物理材质中性色（取自设计令牌，双主题一致且清晰区隔黑片边与白相纸）
  const photoBg = 'var(--hud-overlay-text-muted)';
  const hillFar = 'var(--stage-mat-neutral-gray)';
  const hillNear = 'var(--bezel-bg)';
  const filmDark = 'var(--bezel-bg)';
  const filmStroke = isDark ? 'var(--hairline-border-active)' : 'none';
  const holeCol = 'var(--hud-overlay-text-muted)';
  const paperLight = 'var(--hud-overlay-text)';
  const paperStroke = 'var(--hairline-border-active)';
  const slideCard = isDark ? 'var(--hud-overlay-text-muted)' : 'var(--surface-active)';
  const bevelLine = 'var(--bezel-bg)';

  const renderPhotoWindow = (x: number, y: number, w: number, h: number, rx = 0.6) => {
    const clipId = `bw-clip-${style}`;
    return (
      <g>
        <defs>
          <clipPath id={clipId}>
            <rect x={x} y={y} width={w} height={h} rx={rx} />
          </clipPath>
        </defs>
        <g clipPath={`url(#${clipId})`}>
          <rect x={x} y={y} width={w} height={h} fill={photoBg} opacity="0.88" />
          <path
            d={`M ${x} ${y + h} L ${x} ${y + h * 0.68} L ${x + w * 0.34} ${y + h * 0.42} L ${x + w * 0.62} ${y + h * 0.58} L ${x + w * 0.84} ${y + h * 0.36} L ${x + w} ${y + h * 0.50} L ${x + w} ${y + h} Z`}
            fill={hillFar}
            opacity="0.82"
          />
          <path
            d={`M ${x} ${y + h} L ${x} ${y + h * 0.78} L ${x + w * 0.46} ${y + h * 0.64} L ${x + w} ${y + h * 0.72} L ${x + w} ${y + h} Z`}
            fill={hillNear}
            opacity="0.52"
          />
        </g>
      </g>
    );
  };

  // 居中 54×34 卡片位于 84×40 viewBox 内
  const cx = 15;
  const cy = 3;
  const cw = 54;
  const ch = 34;

  return (
    <svg
      viewBox="0 0 84 40"
      aria-hidden="true"
      className="block h-full w-full select-none"
      preserveAspectRatio="xMidYMid meet"
    >
      {style === 'none' && (
        <g>
          {renderPhotoWindow(cx + 2, cy + 1, cw - 4, ch - 2, 1.5)}
          <g stroke="var(--fg)" strokeOpacity="0.6" strokeWidth="1" fill="none">
            <path d={`M ${cx + 2} ${cy + 5.5} L ${cx + 2} ${cy + 1} L ${cx + 6.5} ${cy + 1}`} />
            <path
              d={`M ${cx + cw - 6.5} ${cy + 1} L ${cx + cw - 2} ${cy + 1} L ${cx + cw - 2} ${cy + 5.5}`}
            />
            <path
              d={`M ${cx + 2} ${cy + ch - 5.5} L ${cx + 2} ${cy + ch - 1} L ${cx + 6.5} ${cy + ch - 1}`}
            />
            <path
              d={`M ${cx + cw - 6.5} ${cy + ch - 1} L ${cx + cw - 2} ${cy + ch - 1} L ${cx + cw - 2} ${cy + ch - 5.5}`}
            />
          </g>
        </g>
      )}

      {style === 'strip_135' && (
        <g>
          <rect
            x={cx}
            y={cy}
            width={cw}
            height={ch}
            rx={1.5}
            fill={filmDark}
            stroke={filmStroke}
            strokeWidth="0.75"
          />
          {[0, 1, 2, 3, 4, 5].map((i) => {
            const hx = cx + 3.5 + i * ((cw - 7 - 3.8) / 5);
            return (
              <g key={i} fill={holeCol} opacity="0.86">
                <rect x={hx} y={cy + 2} width={3.8} height={3} rx={0.8} />
                <rect x={hx} y={cy + ch - 5} width={3.8} height={3} rx={0.8} />
              </g>
            );
          })}
          {renderPhotoWindow(cx + 5.5, cy + 6.8, cw - 11, ch - 13.6, 0.5)}
        </g>
      )}

      {style === 'strip_120' && (
        <g>
          <rect
            x={cx}
            y={cy}
            width={cw}
            height={ch}
            rx={1.5}
            fill={filmDark}
            stroke={filmStroke}
            strokeWidth="0.75"
          />
          {renderPhotoWindow(cx + 6, cy + 4, cw - 12, ch - 8, 0.5)}
          {[0.33, 0.67].map((frac) => {
            const ny = cy + 4 + (ch - 8) * frac;
            return (
              <polygon
                key={frac}
                points={`${cx + 5.5},${ny - 2.2} ${cx + 8.6},${ny} ${cx + 5.5},${ny + 2.2}`}
                fill={filmDark}
              />
            );
          })}
          <circle cx={cx + cw * 0.5} cy={cy + 2} r={1} fill={holeCol} opacity="0.85" />
        </g>
      )}

      {style === 'strip_super16' && (
        <g>
          <rect
            x={cx}
            y={cy}
            width={cw}
            height={ch}
            rx={1.5}
            fill={filmDark}
            stroke={filmStroke}
            strokeWidth="0.75"
          />
          {[0.22, 0.5, 0.78].map((frac) => (
            <rect
              key={frac}
              x={cx + 2.4}
              y={cy + ch * frac - 1.8}
              width={4.6}
              height={3.6}
              rx={1}
              fill={holeCol}
              opacity="0.86"
            />
          ))}
          {renderPhotoWindow(cx + 10, cy + 3.2, cw - 13, ch - 6.4, 2.2)}
        </g>
      )}

      {style === 'carrier' && (
        <g>
          <rect
            x={cx}
            y={cy}
            width={cw}
            height={ch}
            rx={1.5}
            fill={filmDark}
            stroke={filmStroke}
            strokeWidth="0.75"
          />
          {renderPhotoWindow(cx + 4.5, cy + 4, cw - 9, ch - 8, 0.5)}
          <g fill={filmDark}>
            <rect x={cx + 4.5 + (cw - 9) * 0.24} y={cy + 3.5} width={3} height={1.4} rx={0.4} />
            <rect
              x={cx + 4.5 + (cw - 9) * 0.72}
              y={cy + ch - 4.9}
              width={3.6}
              height={1.4}
              rx={0.4}
            />
            <rect x={cx + 4} y={cy + 4 + (ch - 8) * 0.58} width={1.5} height={2.8} rx={0.4} />
            <rect
              x={cx + cw - 5.5}
              y={cy + 4 + (ch - 8) * 0.3}
              width={1.5}
              height={2.6}
              rx={0.4}
            />
          </g>
        </g>
      )}

      {style === 'paper' && (
        <g>
          <rect
            x={cx}
            y={cy}
            width={cw}
            height={ch}
            rx={1.5}
            fill={paperLight}
            stroke={paperStroke}
            strokeWidth="0.75"
          />
          <rect
            x={cx + 6}
            y={cy + 4.2}
            width={cw - 12}
            height={ch - 10.4}
            rx={0.5}
            fill={filmDark}
          />
          {renderPhotoWindow(cx + 7.2, cy + 5.4, cw - 14.4, ch - 12.8, 0.3)}
        </g>
      )}

      {style === 'slide' && (
        <g>
          <rect
            x={cx}
            y={cy}
            width={cw}
            height={ch}
            rx={2.5}
            fill={slideCard}
            stroke={paperStroke}
            strokeWidth="0.8"
          />
          <rect
            x={cx + 6.3}
            y={cy + 4}
            width={cw - 12.6}
            height={ch - 8}
            rx={1.5}
            fill={filmDark}
            opacity="0.72"
          />
          {renderPhotoWindow(cx + 7.5, cy + 5.2, cw - 15, ch - 10.4, 1)}
          <g stroke={bevelLine} strokeOpacity="0.45" strokeWidth="0.9">
            <line x1={cx + 4.2} y1={cy + 2.0} x2={cx + 6.5} y2={cy + 4.2} />
            <line x1={cx + cw - 4.2} y1={cy + 2.0} x2={cx + cw - 6.5} y2={cy + 4.2} />
            <line x1={cx + 4.2} y1={cy + ch - 2.0} x2={cx + 6.5} y2={cy + ch - 4.2} />
            <line x1={cx + cw - 4.2} y1={cy + ch - 2.0} x2={cx + cw - 6.5} y2={cy + ch - 4.2} />
          </g>
          <rect
            x={cx + cw - 11.5}
            y={cy + 1.6}
            width={7}
            height={1.6}
            rx={0.5}
            fill={bevelLine}
            opacity="0.42"
          />
        </g>
      )}
    </svg>
  );
}

/** 七种边框样式可视化缩略图网格（2 列等宽机械卡片，带选中左侧正红细竖标与右上微点）。 */
export const BorderStyleGrid = memo(function BorderStyleGrid({
  value,
  isDark = true,
  disabled,
  onChange,
}: {
  value: BorderStyle;
  isDark?: boolean;
  disabled: boolean;
  onChange: (style: BorderStyle) => void;
}) {
  const { t } = useI18n();

  return (
    <div
      role="radiogroup"
      aria-label={t('inspector.border_style')}
      className="grid w-full grid-cols-2 gap-1.5"
    >
      {BORDER_STYLE_OPTIONS.map((opt) => {
        const selected = opt.id === value;
        return (
          <button
            key={opt.id}
            type="button"
            role="radio"
            aria-checked={selected}
            disabled={disabled}
            title={opt.description(t)}
            onClick={() => {
              if (!disabled && opt.id !== value) onChange(opt.id);
            }}
            className={`relative flex min-w-0 flex-col items-center gap-1 overflow-hidden p-1.5 text-center transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring ${
              selected
                ? 'instrument-keycap-active !rounded-control'
                : 'instrument-keycap !rounded-control'
            } ${disabled ? 'cursor-default opacity-50' : 'cursor-pointer'}`}
          >
            {selected && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute bottom-[3px] left-0 top-[3px] z-10 w-[2.5px] rounded-r-[1.5px] bg-studio-accent-red"
              />
            )}
            {selected && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute right-[4.5px] top-[4.5px] z-10 h-[4px] w-[4px] rounded-full bg-studio-accent-red"
              />
            )}
            <div
              className={`h-[40px] w-full overflow-hidden rounded-segment border ${
                isDark ? 'bg-studio-panel' : 'bg-studio-recessed'
              } ${selected ? 'border-studio-border-active' : 'border-studio-border'}`}
            >
              <BorderThumbnailSvg style={opt.id} isDark={isDark} />
            </div>
            <span
              className={`w-full truncate text-[10.5px] leading-tight ${
                selected ? 'font-semibold text-studio-fg' : 'font-medium text-studio-muted'
              }`}
            >
              {opt.shortLabel(t)}
            </span>
          </button>
        );
      })}
    </div>
  );
});
