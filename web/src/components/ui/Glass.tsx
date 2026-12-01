import type { ButtonHTMLAttributes, HTMLAttributes, ReactNode } from 'react';
import { useCallback, useRef } from 'react';

/**
 * 悬浮磨砂暗房工作台的基础毛玻璃 UI 原语（1:1 对齐 crates/spektrum-desktop/src/ui/）。
 * 严禁散落硬编码 hex / rgb / hsl 色值；全部材质与颜色经由 tokens.css 与 Tailwind studio 令牌解析。
 */

/** 左右两栏浮卡等高 36 px 页头（无底色条和底线，标题直接写在卡面上）。 */
export function PaneHeader({
  title,
  trailing,
}: {
  title: string;
  trailing?: ReactNode;
}) {
  return (
    <div className="flex h-pane-header w-full shrink-0 items-center justify-between gap-2 px-3">
      <h2 className="min-w-0 truncate text-[13px] font-semibold tracking-[-0.01em] text-studio-fg">
        {title}
      </h2>
      {trailing && <div className="flex shrink-0 items-center gap-0.5">{trailing}</div>}
    </div>
  );
}

/** 浮卡内平铺分组（不套卡片，12 px 统一左脊线；divided 时在上方加一条 pane_divider 细线）。 */
export function PanelSection({
  title,
  divided = false,
  trailing,
  children,
}: {
  title: string;
  divided?: boolean;
  trailing?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section
      className={`flex w-full shrink-0 flex-col gap-2 ${
        divided ? 'border-t border-studio-divider pt-3' : ''
      }`}
    >
      <div className="flex min-h-[20px] shrink-0 items-center justify-between gap-2">
        <h3 className="min-w-0 truncate text-xs font-semibold text-studio-muted">{title}</h3>
        {trailing}
      </div>
      {children}
    </section>
  );
}

/** 微徽标（GlassTier::Badge）。 */
export function GlassBadge({
  children,
  className = '',
  title,
}: {
  children: ReactNode;
  className?: string;
  title?: string;
}) {
  return (
    <span
      title={title}
      className={`glass-badge inline-flex shrink-0 items-center px-1.5 py-0.5 text-[11px] leading-tight text-studio-muted ${className}`}
    >
      {children}
    </span>
  );
}

/** 轻量幽灵图标 / 文本按钮（顶栏、页头、面板操作）。 */
export function StudioButton({
  variant = 'ghost',
  active = false,
  className = '',
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: 'ghost' | 'outline' | 'primary';
  active?: boolean;
}) {
  const base =
    'inline-flex shrink-0 items-center justify-center gap-1.5 rounded-control text-xs font-medium transition-colors duration-100 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring disabled:pointer-events-none disabled:opacity-40 cursor-pointer select-none';

  const variantClass =
    variant === 'primary'
      ? 'bg-studio-primary text-studio-primary-fg hover:bg-studio-primary-hover px-3 py-1.5 shadow-sm'
      : variant === 'outline'
        ? 'border border-studio-input-border bg-studio-control text-studio-fg hover:bg-studio-hover px-2.5 h-[26px]'
        : active
          ? 'bg-studio-active text-studio-fg px-1.5 h-[26px]'
          : 'text-studio-muted hover:bg-studio-hover hover:text-studio-fg px-1.5 h-[26px]';

  return (
    <button type="button" className={`${base} ${variantClass} ${className}`} {...rest}>
      {children}
    </button>
  );
}

/** 分段胶囊切换器（对齐 ui::PillSwitch：GlassTier::PillTrack 凹槽 + GlassTier::PillActive 胶囊）。 */
export interface PillOption<T extends string> {
  value: T;
  label: string;
  description: string;
  dotClass?: string;
}

export function PillSwitch<T extends string>({
  options,
  value,
  onChange,
  disabled = false,
  stretch = false,
  ariaLabel,
}: {
  options: readonly PillOption<T>[];
  value: T;
  onChange: (value: T) => void;
  disabled?: boolean;
  stretch?: boolean;
  ariaLabel: string;
}) {
  return (
    <div
      role="radiogroup"
      aria-label={ariaLabel}
      aria-disabled={disabled}
      className={`glass-pill-track inline-flex items-center gap-0.5 p-[2px] ${
        stretch ? 'w-full' : 'shrink-0'
      } ${disabled ? 'opacity-45 pointer-events-none' : ''}`}
    >
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <button
            key={opt.value}
            type="button"
            role="radio"
            aria-checked={active}
            aria-label={opt.description}
            title={opt.description}
            disabled={disabled}
            onClick={() => {
              if (!disabled && opt.value !== value) onChange(opt.value);
            }}
            className={`font-mono-nums inline-flex items-center justify-center gap-1 rounded-full border py-[1.5px] leading-[15px] transition-colors duration-100 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring cursor-pointer ${
              stretch
                ? options.length >= 6
                  ? 'flex-1 min-w-0 px-0.5 text-[10px] tracking-[-0.02em]'
                  : 'flex-1 min-w-0 px-1 text-[11px]'
                : 'px-2 text-[11px]'
            } ${
              active
                ? 'glass-pill-active text-studio-fg font-medium'
                : 'border-transparent text-studio-muted hover:text-studio-fg'
            }`}
          >
            {opt.dotClass && (
              <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${opt.dotClass}`} />
            )}
            <span className="truncate">{opt.label}</span>
          </button>
        );
      })}
    </div>
  );
}

/** 精密暗房水平滑块（1:1 对齐 StudioSlider：3.5 px 纤细轨道 + 12 px 精密手柄 + 双向零位刻度 + 方向淡渐变）。 */
export type SliderGradientKind =
  | 'temperature'
  | 'tint'
  | 'print-exposure'
  | 'cyan'
  | 'magenta'
  | 'yellow';

function gradientStyle(kind?: SliderGradientKind): string | undefined {
  switch (kind) {
    case 'temperature':
      return 'linear-gradient(90deg, var(--slider-temp-cool), var(--slider-temp-warm))';
    case 'tint':
      return 'linear-gradient(90deg, var(--slider-tint-green), var(--slider-tint-magenta))';
    case 'print-exposure':
      return 'linear-gradient(90deg, var(--slider-print-light), var(--slider-print-dark))';
    case 'cyan':
      return 'linear-gradient(90deg, var(--slider-cyan-left), var(--slider-cyan-right))';
    case 'magenta':
      return 'linear-gradient(90deg, var(--slider-magenta-left), var(--slider-magenta-right))';
    case 'yellow':
      return 'linear-gradient(90deg, var(--slider-yellow-left), var(--slider-yellow-right))';
    default:
      return undefined;
  }
}

export function StudioSlider({
  min,
  max,
  step,
  value,
  bipolar = false,
  gradient,
  disabled = false,
  ariaLabel,
  onPreview,
  onCommit,
  onReset,
}: {
  min: number;
  max: number;
  step: number;
  value: number;
  bipolar?: boolean;
  gradient?: SliderGradientKind;
  disabled?: boolean;
  ariaLabel: string;
  onPreview: (v: number) => void;
  onCommit: (v: number) => void;
  onReset?: () => void;
}) {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const draggingRef = useRef(false);
  const lastValueRef = useRef(value);
  lastValueRef.current = value;

  const snap = useCallback(
    (raw: number) => {
      const clamped = Math.max(min, Math.min(max, raw));
      const snapped = Math.round(clamped / step) * step;
      // 消除浮点尾噪（如 -0.0000000001）
      const fixed = Number(snapped.toFixed(6));
      return Object.is(fixed, -0) ? 0 : Math.max(min, Math.min(max, fixed));
    },
    [min, max, step],
  );

  const valueFromClientX = useCallback(
    (clientX: number) => {
      const el = trackRef.current;
      if (!el) return value;
      const rect = el.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
      return snap(min + ratio * (max - min));
    },
    [min, max, snap, value],
  );

  const span = Math.max(1e-9, max - min);
  const pos = Math.max(0, Math.min(1, (value - min) / span));
  const zeroPos = bipolar && min < 0 && max > 0 ? Math.max(0, Math.min(1, -min / span)) : null;

  const fillLeftPct = zeroPos !== null ? Math.min(pos, zeroPos) * 100 : 0;
  const fillWidthPct = zeroPos !== null ? Math.abs(pos - zeroPos) * 100 : pos * 100;
  const bgGradient = gradientStyle(gradient);

  return (
    <div
      ref={trackRef}
      role="slider"
      tabIndex={disabled ? -1 : 0}
      aria-label={ariaLabel}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      aria-disabled={disabled}
      onDoubleClick={(e) => {
        e.preventDefault();
        if (!disabled && onReset) onReset();
      }}
      onPointerDown={(e) => {
        if (disabled || e.button !== 0) return;
        // 双击不启动拖拽覆盖复位
        if (e.detail >= 2) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        draggingRef.current = true;
        const next = valueFromClientX(e.clientX);
        if (next !== lastValueRef.current) {
          lastValueRef.current = next;
          onPreview(next);
        }
      }}
      onPointerMove={(e) => {
        if (!draggingRef.current || disabled) return;
        const next = valueFromClientX(e.clientX);
        if (next !== lastValueRef.current) {
          lastValueRef.current = next;
          onPreview(next);
        }
      }}
      onPointerUp={(e) => {
        if (!draggingRef.current) return;
        draggingRef.current = false;
        if (e.currentTarget.hasPointerCapture(e.pointerId)) {
          e.currentTarget.releasePointerCapture(e.pointerId);
        }
        onCommit(lastValueRef.current);
      }}
      onPointerCancel={() => {
        if (!draggingRef.current) return;
        draggingRef.current = false;
        onCommit(lastValueRef.current);
      }}
      onKeyDown={(e) => {
        if (disabled) return;
        let next: number | null = null;
        if (e.key === 'ArrowRight' || e.key === 'ArrowUp') {
          next = snap(value + (e.shiftKey ? step * 10 : step));
        } else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') {
          next = snap(value - (e.shiftKey ? step * 10 : step));
        } else if (e.key === 'Home') {
          next = min;
        } else if (e.key === 'End') {
          next = max;
        }
        if (next !== null) {
          e.preventDefault();
          onCommit(next);
        }
      }}
      className={`relative flex h-5 w-full touch-none items-center focus-visible:outline-none ${
        disabled ? 'opacity-45 cursor-default' : 'cursor-pointer'
      }`}
    >
      {/* 3.5 px 轨道 */}
      <div
        className="relative h-[3.5px] w-full rounded-full bg-studio-slider-track"
        style={bgGradient ? { background: bgGradient } : undefined}
      >
        {/* 双向零位刻度 */}
        {zeroPos !== null && (
          <div
            className="pointer-events-none absolute top-[-2px] h-[7.5px] w-px -translate-x-1/2 rounded-full bg-studio-slider-track"
            style={{ left: `${zeroPos * 100}%` }}
          />
        )}
        {/* 激活填充段 */}
        <div
          className="pointer-events-none absolute top-0 h-full rounded-full bg-studio-slider-fill"
          style={{ left: `${fillLeftPct}%`, width: `${fillWidthPct}%` }}
        />
        {/* 12 px 精密圆形手柄 */}
        <div
          className="pointer-events-none absolute top-1/2 h-3 w-3 -translate-x-1/2 -translate-y-1/2 rounded-full border border-studio-slider-thumb-border bg-studio-slider-thumb"
          style={{
            left: `${pos * 100}%`,
            boxShadow: 'var(--slider-thumb-shadow)',
          }}
        />
      </div>
    </div>
  );
}

/** 快捷键键帽（空状态卡片与提示使用）。 */
export function KbdCap({
  children,
  className = '',
  ...rest
}: HTMLAttributes<HTMLElement>) {
  return (
    <kbd
      className={`font-mono-nums inline-flex items-center rounded-badge border border-studio-kbd-border bg-studio-kbd-bg px-1.5 py-0.5 text-[11px] leading-tight text-studio-fg ${className}`}
      {...rest}
    >
      {children}
    </kbd>
  );
}
