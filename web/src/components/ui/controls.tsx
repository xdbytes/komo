import type { ButtonHTMLAttributes, HTMLAttributes, ReactNode } from 'react';
import { useCallback, useRef } from 'react';

/**
 * 细线风格的公用控件（与 crates/komo-desktop/src/ui/ 一一对应，规范见 docs/design/design-system.md）。
 * 颜色一律来自 tokens.css，不写死 hex / rgb / hsl。
 */

/** 1 px 细线分隔。 */
export function Divider({
  vertical = false,
  className = '',
}: {
  vertical?: boolean;
  className?: string;
}) {
  return (
    <div
      aria-hidden="true"
      className={`shrink-0 bg-studio-line ${vertical ? 'w-px' : 'h-px w-full'} ${className}`}
    />
  );
}

/** 左右两栏面板等高 36 px 页头（含底部细线分隔）。 */
export function PaneHeader({
  title,
  trailing,
}: {
  title: string;
  trailing?: ReactNode;
}) {
  return (
    <div className="flex w-full shrink-0 flex-col">
      <div className="flex h-pane-header w-full shrink-0 items-center justify-between gap-2 px-3">
        <h2 className="min-w-0 truncate text-xs font-semibold tracking-[-0.01em] text-studio-fg">
          {title}
        </h2>
        {trailing && <div className="flex shrink-0 items-center gap-0.5">{trailing}</div>}
      </div>
      <Divider />
    </div>
  );
}

/** 面板内平铺分组（12 px 统一左脊线；divided 时在上方绘 细线分隔）。 */
export function PanelSection({
  title,
  divided = false,
  compact = false,
  trailing,
  children,
}: {
  title: string;
  divided?: boolean;
  compact?: boolean;
  trailing?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className={`flex w-full shrink-0 flex-col ${compact ? 'gap-1.5' : 'gap-2'}`}>
      {divided && <Divider className={compact ? 'mb-0.5' : 'mb-1'} />}
      <div className="flex min-h-[20px] shrink-0 items-center justify-between gap-1.5">
        <h3 className="min-w-0 truncate text-xs font-semibold text-studio-muted">{title}</h3>
        <div className="flex min-w-0 flex-1 items-center justify-end gap-1">{trailing}</div>
      </div>
      {children}
    </section>
  );
}

/** 小标签（C-41 / E-6 / B&W / SCAN / 尺寸 / 版本号）。 */
export function Tag({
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
      className={`inline-flex shrink-0 items-center text-[10.5px] leading-tight text-studio-tertiary ${className}`}
    >
      {children}
    </span>
  );
}

/** 按钮（primary 每屏最多一个，outline 为细线外框，ghost 只有图标或文字）。 */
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
    'inline-flex shrink-0 items-center justify-center gap-1.5 rounded-control text-xs font-medium transition-colors duration-75 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-line-strong disabled:pointer-events-none disabled:opacity-40 cursor-pointer select-none';

  const variantClass =
    variant === 'primary'
      ? 'bg-studio-primary text-studio-primary-fg hover:bg-studio-primary-hover px-3 h-[26px]'
      : variant === 'outline'
        ? 'btn-outline text-studio-fg px-2.5 h-[26px]'
        : active
          ? 'bg-studio-fill text-studio-fg px-1.5 h-[26px]'
          : 'text-studio-muted hover:bg-studio-hover hover:text-studio-fg px-1.5 h-[26px]';

  return (
    <button type="button" className={`${base} ${variantClass} ${className}`} {...rest}>
      {children}
    </button>
  );
}

/** 分段选择器（浅灰底 + 选中块）。 */
export interface PillOption<T extends string> {
  value: T;
  /** 选项文字；可带图标（例如设置里的「浅色 / 深色」前的太阳、月亮，和桌面端一致）。 */
  label: ReactNode;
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
  const maxPerRow = options.length;

  const renderBtn = (opt: PillOption<T>) => {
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
        className={`tabular-nums inline-flex items-center justify-center gap-1 rounded-segment border py-[1.5px] leading-[15px] transition-colors duration-75 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-line-strong cursor-pointer ${
          stretch
            ? maxPerRow >= 6
              ? 'flex-1 min-w-0 px-0.5 text-[10px] tracking-[-0.02em]'
              : 'flex-1 min-w-0 px-1 text-[11px]'
            : 'px-2 text-[11px]'
        } ${
          active
            ? 'rounded-segment border-transparent bg-studio-fill-active text-studio-fg font-semibold'
            : 'border-transparent text-studio-muted hover:text-studio-fg'
        }`}
      >
        {opt.dotClass && (
          <span className={`h-[5.5px] w-[5.5px] shrink-0 rounded-full ${opt.dotClass}`} />
        )}
        <span className="inline-flex items-center gap-1 truncate">{opt.label}</span>
      </button>
    );
  };

  return (
    <div
      role="radiogroup"
      aria-label={ariaLabel}
      aria-disabled={disabled}
      className={`rounded-control bg-studio-fill inline-flex items-center gap-[2px] p-[2px] ${
        stretch ? 'w-full' : 'w-fit shrink-0'
      } ${disabled ? 'opacity-45 pointer-events-none' : ''}`}
    >
      {options.map(renderBtn)}
    </div>
  );
}

/** 滑块（对应 crates/komo-desktop/src/ui/slider.rs）：3 px 细轨 + 14 px 圆钮，没有渐变和刻线。 */
export function StudioSlider({
  min,
  max,
  step,
  value,
  bipolar = false,
  baseline,
  modified = false,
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
  baseline?: number;
  modified?: boolean;
  disabled?: boolean;
  ariaLabel: string;
  onPreview: (v: number) => void;
  onCommit: (v: number) => void;
  onReset?: () => void;
}) {
  const trackRef = useRef<HTMLDivElement | null>(null);
  const draggingRef = useRef(false);
  const dragSessionRef = useRef<{ lastX: number; rawValue: number } | null>(null);
  const lastValueRef = useRef(value);
  lastValueRef.current = value;

  const FINE_DRAG_SCALE = 0.2;
  const THUMB_GRAB_RADIUS_PX = 12;

  const snap = useCallback(
    (raw: number) => {
      const clamped = Math.max(min, Math.min(max, raw));
      const snapped = Math.round(clamped / step) * step;
      const fixed = Number(snapped.toFixed(6));
      return Object.is(fixed, -0) ? 0 : Math.max(min, Math.min(max, fixed));
    },
    [min, max, step],
  );

  const rawValueFromClientX = useCallback(
    (clientX: number) => {
      const el = trackRef.current;
      if (!el) return value;
      const rect = el.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / Math.max(1, rect.width)));
      return min + ratio * (max - min);
    },
    [min, max, value],
  );

  const span = Math.max(1e-9, max - min);
  const pos = Math.max(0, Math.min(1, (value - min) / span));

  const anchor =
    baseline !== undefined
      ? Math.max(0, Math.min(1, (baseline - min) / span))
      : bipolar && min < 0 && max > 0
        ? Math.max(0, Math.min(1, -min / span))
        : 0;

  const fillLeftPct = Math.min(pos, anchor) * 100;
  const fillWidthPct = Math.abs(pos - anchor) * 100;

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
        draggingRef.current = false;
        dragSessionRef.current = null;
        if (!disabled && onReset) onReset();
      }}
      onPointerDown={(e) => {
        if (disabled || e.button !== 0) return;
        if (e.detail >= 2) return;
        const el = trackRef.current;
        if (!el) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        draggingRef.current = true;
        const rect = el.getBoundingClientRect();
        const thumbClientX = rect.left + pos * rect.width;
        const nearThumb = Math.abs(e.clientX - thumbClientX) <= THUMB_GRAB_RADIUS_PX;
        if (nearThumb || e.altKey) {
          // 抓在圆钮附近或按住 Alt 起拖：原地无跳变，同时彻底消除双击复位闪跳。
          dragSessionRef.current = { lastX: e.clientX, rawValue: lastValueRef.current };
        } else {
          const raw = rawValueFromClientX(e.clientX);
          dragSessionRef.current = { lastX: e.clientX, rawValue: raw };
          const next = snap(raw);
          if (next !== lastValueRef.current) {
            lastValueRef.current = next;
            onPreview(next);
          }
        }
      }}
      onPointerMove={(e) => {
        if (!draggingRef.current || disabled) return;
        const el = trackRef.current;
        const session = dragSessionRef.current;
        if (!el || !session) return;
        const dx = e.clientX - session.lastX;
        if (Math.abs(dx) < 1e-6) return;
        const width = Math.max(1, el.getBoundingClientRect().width);
        const speed = e.altKey ? FINE_DRAG_SCALE : 1;
        session.lastX = e.clientX;
        session.rawValue = Math.max(min, Math.min(max, session.rawValue + (dx / width) * span * speed));
        const next = snap(session.rawValue);
        if (next !== lastValueRef.current) {
          lastValueRef.current = next;
          onPreview(next);
        }
      }}
      onPointerUp={(e) => {
        if (!draggingRef.current) return;
        draggingRef.current = false;
        dragSessionRef.current = null;
        if (e.currentTarget.hasPointerCapture(e.pointerId)) {
          e.currentTarget.releasePointerCapture(e.pointerId);
        }
        onCommit(lastValueRef.current);
      }}
      onPointerCancel={() => {
        if (!draggingRef.current) return;
        draggingRef.current = false;
        dragSessionRef.current = null;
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
          // 阻止事件冒泡至全局 window 快捷键，杜绝滑块聚焦时按 ←/→ 误切照片。
          e.stopPropagation();
          onCommit(next);
        }
      }}
      className={`relative flex h-[22px] w-full touch-none items-center focus-visible:outline-none ${
        disabled ? 'opacity-45 cursor-default' : 'cursor-pointer'
      }`}
    >
      {/* 3 px 细轨 */}
      <div className="relative h-[3px] w-full rounded-full bg-studio-slider-track">
        {/* 基准到当前值的一段：改过为红色，回到基准即消失 */}
        <div
          className={`pointer-events-none absolute inset-y-0 rounded-full ${
            modified && !disabled ? 'bg-studio-accent-red' : 'bg-studio-slider-fill'
          }`}
          style={{ left: `${fillLeftPct}%`, width: `${fillWidthPct}%` }}
        />
        {/* 14 px 圆钮 */}
        <div
          className="pointer-events-none absolute top-1/2 h-[14px] w-[14px] -translate-x-1/2 -translate-y-1/2 rounded-full border border-studio-slider-knob-border bg-studio-slider-knob"
          style={{ left: `${pos * 100}%` }}
        />
      </div>
    </div>
  );
}

/** 快捷键标记（空状态卡片与提示使用）。 */
export function KbdCap({
  children,
  className = '',
  ...rest
}: HTMLAttributes<HTMLElement>) {
  return (
    <kbd
      className={`btn-outline font-sans tabular-nums inline-flex items-center rounded-segment px-1.5 py-[1px] text-[10.5px] leading-tight text-studio-fg ${className}`}
      {...rest}
    >
      {children}
    </kbd>
  );
}
