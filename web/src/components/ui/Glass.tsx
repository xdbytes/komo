import type { ButtonHTMLAttributes, HTMLAttributes, ReactNode } from 'react';
import { useCallback, useRef } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';

/**
 * 工业机械仪器基础 UI 原语（1:1 对齐 crates/komo-desktop/src/ui/）。
 * 严禁散落硬编码 hex / rgb / hsl 色值；全部材质、CNC 刻槽与颜色经由 tokens.css 解析。
 */

/** CNC 刻槽双线分隔（水平 2 px 暗缝 + 亮唇，或垂直 2 px 竖缝）。 */
export function InstrumentDivider({
  vertical = false,
  className = '',
}: {
  vertical?: boolean;
  className?: string;
}) {
  return <div aria-hidden="true" className={`${vertical ? 'cnc-divider-v' : 'cnc-divider'} ${className}`} />;
}

/** 左右两栏面板等高 36 px 页头（含底部 CNC 刻槽双线分隔）。 */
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
      <InstrumentDivider />
    </div>
  );
}

/** 面板内平铺分组（12 px 统一左脊线；divided 时在上方绘 CNC 刻槽双线分隔；支持可选折叠与摘要）。 */
export function PanelSection({
  title,
  divided = false,
  compact = false,
  modifiedDot = false,
  summary,
  collapsible = false,
  open = true,
  onToggle,
  trailing,
  children,
}: {
  title: string;
  divided?: boolean;
  compact?: boolean;
  modifiedDot?: boolean;
  summary?: string;
  collapsible?: boolean;
  open?: boolean;
  onToggle?: () => void;
  trailing?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className={`flex w-full shrink-0 flex-col ${compact ? 'gap-1.5' : 'gap-2'}`}>
      {divided && <InstrumentDivider className={compact ? 'mb-0.5' : 'mb-1'} />}
      <div className="flex min-h-[20px] shrink-0 items-center justify-between gap-1.5">
        {collapsible && onToggle ? (
          <button
            type="button"
            onClick={onToggle}
            aria-expanded={open}
            className="flex shrink-0 min-w-0 items-center gap-1 text-left text-xs font-semibold text-studio-muted transition-colors hover:text-studio-fg cursor-pointer"
          >
            {open ? (
              <ChevronDown className="h-[11px] w-[11px] shrink-0 text-studio-tertiary" strokeWidth={2} />
            ) : (
              <ChevronRight className="h-[11px] w-[11px] shrink-0 text-studio-tertiary" strokeWidth={2} />
            )}
            <span className="truncate">{title}</span>
            {modifiedDot && (
              <span className="h-1 w-1 shrink-0 rounded-full bg-studio-accent-red" />
            )}
          </button>
        ) : (
          <div className="flex shrink-0 min-w-0 items-center gap-1">
            <h3 className="min-w-0 truncate text-xs font-semibold text-studio-muted">{title}</h3>
            {modifiedDot && (
              <span className="h-1 w-1 shrink-0 rounded-full bg-studio-accent-red" />
            )}
          </div>
        )}
        <div className="flex min-w-0 flex-1 items-center justify-end gap-1">
          {summary && (
            <span
              title={summary}
              className="font-mono-nums min-w-0 truncate text-[10px] text-studio-tertiary"
            >
              {summary}
            </span>
          )}
          {trailing}
        </div>
      </div>
      {open && children}
    </section>
  );
}

/** 凹槽等宽微铭牌（C-41 / E-6 / B&W / SCAN / 尺寸 / 版本号）。 */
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
      className={`instrument-badge inline-flex shrink-0 items-center px-1.5 py-[1px] text-[10.5px] leading-tight text-studio-muted ${className}`}
    >
      {children}
    </span>
  );
}

/** 工业机械按钮（primary 为每屏唯一银机黑键/黑机银键，outline 为实体机械按键，ghost 为轻量图标/文字键）。 */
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
    'inline-flex shrink-0 items-center justify-center gap-1.5 rounded-control text-xs font-medium transition-colors duration-75 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring disabled:pointer-events-none disabled:opacity-40 cursor-pointer select-none';

  const variantClass =
    variant === 'primary'
      ? 'bg-studio-primary text-studio-primary-fg hover:bg-studio-primary-hover px-3 h-[26px] shadow-[0_1px_1.5px_var(--key-drop-shadow)]'
      : variant === 'outline'
        ? 'instrument-keycap text-studio-fg px-2.5 h-[26px]'
        : active
          ? 'instrument-keycap-active rounded-control text-studio-fg px-1.5 h-[26px]'
          : 'text-studio-muted hover:bg-studio-hover hover:text-studio-fg px-1.5 h-[26px]';

  return (
    <button type="button" className={`${base} ${variantClass} ${className}`} {...rest}>
      {children}
    </button>
  );
}

/** 工业机械分段选择器（CNC 浅凹槽底座 + 内部凸起实体选中块）。 */
export interface PillOption<T extends string> {
  value: T;
  /** 选项文字；可带图标（例如设置里的「银白 / 暗钛」前的太阳、月亮，和桌面端一致）。 */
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
  rowSplit,
  ariaLabel,
}: {
  options: readonly PillOption<T>[];
  value: T;
  onChange: (value: T) => void;
  disabled?: boolean;
  stretch?: boolean;
  /** 可选分两行显示：首行包含前 `rowSplit` 项，其余项排在第二行（同一 CNC 凹槽内）。 */
  rowSplit?: number;
  ariaLabel: string;
}) {
  const split =
    rowSplit !== undefined && rowSplit > 0 && rowSplit < options.length ? rowSplit : null;
  const maxPerRow = split !== null ? Math.max(split, options.length - split) : options.length;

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
        className={`font-mono-nums inline-flex items-center justify-center gap-1 rounded-segment border py-[1.5px] leading-[15px] transition-colors duration-75 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring cursor-pointer ${
          stretch
            ? maxPerRow >= 6
              ? 'flex-1 min-w-0 px-0.5 text-[10px] tracking-[-0.02em]'
              : 'flex-1 min-w-0 px-1 text-[11px]'
            : 'px-2 text-[11px]'
        } ${
          active
            ? 'instrument-keycap-active text-studio-fg font-semibold'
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

  if (split !== null) {
    return (
      <div
        role="radiogroup"
        aria-label={ariaLabel}
        aria-disabled={disabled}
        className={`instrument-recessed flex flex-col gap-[2px] p-[2px] ${
          stretch ? 'w-full' : 'shrink-0'
        } ${disabled ? 'opacity-45 pointer-events-none' : ''}`}
      >
        <div className="flex w-full items-center gap-[2px]">
          {options.slice(0, split).map(renderBtn)}
        </div>
        <div className="flex w-full items-center gap-[2px]">
          {options.slice(split).map(renderBtn)}
        </div>
      </div>
    );
  }

  return (
    <div
      role="radiogroup"
      aria-label={ariaLabel}
      aria-disabled={disabled}
      className={`instrument-recessed inline-flex items-center gap-[2px] p-[2px] ${
        stretch ? 'w-full' : 'shrink-0'
      } ${disabled ? 'opacity-45 pointer-events-none' : ''}`}
    >
      {options.map(renderBtn)}
    </div>
  );
}

/**
 * 精密机械推子滑块（1:1 对齐 crates/komo-desktop/src/ui/slider.rs）：
 * - 纯中性 4.5 px CNC 深凹槽直轨（2 px 圆角 + 上暗下亮内倒角），无彩色渐变；
 * - 垂直基准刻线 + 基准到当前值的单色中性偏移段（银白 #3D3D3D / 暗钛 #A3A3A3）；
 * - 13 × 19 px 立式小圆角矩形机械推子帽（3 px 圆角 + 顶高光 + 细框 + 1 px 短影），
 *   正中垂直精密准星刻线（基准位中性灰，偏离基准变正红 #C83322 / #D83A28）。
 */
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

  const tickPos = anchor > 0.01 && anchor < 0.99 ? anchor : null;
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
          // 抓在推子帽附近或按住 Alt 起拖：原地无跳变，同时彻底消除双击复位闪跳。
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
      {/* 5 px CNC 深凹槽轨道 */}
      <div className="instrument-recessed-deep relative h-[5px] w-full !rounded-[2.5px]">
        {/* 垂直基准刻线 */}
        {tickPos !== null && (
          <div
            className="pointer-events-none absolute top-[-3px] h-[9.5px] w-px -translate-x-1/2 bg-studio-slider-tick"
            style={{ left: `${tickPos * 100}%` }}
          />
        )}
        {/* 基准到当前值的偏移段（偏离基准呈正红信号条，归零不冗余染红） */}
        <div
          className={`pointer-events-none absolute inset-y-0 rounded-[2px] ${
            modified && !disabled ? 'bg-studio-accent-red' : 'bg-studio-slider-fill'
          }`}
          style={{ left: `${fillLeftPct}%`, width: `${fillWidthPct}%` }}
        />
        {/* 13 × 19 px 立式小圆角矩形机械推子帽 + 居中垂直精密准星刻线 */}
        <div
          className="pointer-events-none absolute top-1/2 flex h-[19px] w-[13px] -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-[3px] border border-studio-slider-thumb-border bg-studio-slider-thumb"
          style={{
            left: `${pos * 100}%`,
            boxShadow: 'inset 0 1px 0 var(--top-highlight), 0 1.5px 2.5px var(--key-drop-shadow)',
          }}
        >
          <span
            className={`h-[9px] w-[1.5px] rounded-full ${
              modified && !disabled ? 'bg-studio-accent-red' : 'bg-studio-tertiary'
            }`}
          />
        </div>
      </div>
    </div>
  );
}

/** 实体机械快捷键键帽（空状态卡片与提示使用）。 */
export function KbdCap({
  children,
  className = '',
  ...rest
}: HTMLAttributes<HTMLElement>) {
  return (
    <kbd
      className={`instrument-keycap font-mono-nums inline-flex items-center !rounded-badge px-1.5 py-[1px] text-[10.5px] leading-tight text-studio-fg ${className}`}
      {...rest}
    >
      {children}
    </kbd>
  );
}
