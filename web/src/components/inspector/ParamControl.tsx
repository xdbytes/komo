import { memo, useCallback, useEffect, useRef, useState } from 'react';
import { Loader2, Sparkles } from 'lucide-react';
import type { ParamSpec } from '../../engine/types';
import { formatParam, parseParam, snapParam } from '../../utils/format';
import { StudioSlider } from '../ui/Glass';
import type { SliderGradientKind } from '../ui/Glass';

/**
 * 精密暗房数值参数控件（1:1 复刻 crates/spektrum-desktop/src/editor/param.rs）：
 * - 全部范围/步长/小数位/符号规则直接读取引擎 `ParamSpec`；
 * - 拖动时仅更新组件自身局部 `dragValue`，经 `onPreview` 走 rAF 推送渲染线程，**不触发整棵参数栏重渲染**；
 * - 等宽右对齐数值框聚焦时 `⌘Z` 优先撤销输入文字，回车/失焦/上下键步进提交一步撤销历史；
 * - 偏离基准值时标签旁浮现 4 px 微圆点，双击标签或滑块复位至当前基准值。
 */
export const ParamControl = memo(function ParamControl({
  spec,
  label,
  accessibilityLabel,
  tooltip,
  value,
  baseline,
  disabled,
  dotClass,
  gradient,
  hints,
  action,
  onPreview,
  onCommit,
}: {
  spec: ParamSpec;
  label: string;
  accessibilityLabel: string;
  tooltip?: string;
  value: number;
  baseline: number;
  disabled: boolean;
  dotClass?: string;
  gradient?: SliderGradientKind;
  hints?: readonly [string, string];
  action?: {
    label: string;
    tooltip: string;
    loading: boolean;
    onClick: () => void;
  };
  onPreview: (v: number) => void;
  onCommit: (v: number) => void;
}) {
  const [localValue, setLocalValue] = useState<number>(value);
  const [inputText, setInputText] = useState<string>(() => formatParam(spec, value));
  const [isFocused, setIsFocused] = useState(false);
  const isDraggingRef = useRef(false);

  // 外部提交（撤销/重做/复位/自动测光）同步到局部显示
  useEffect(() => {
    if (!isDraggingRef.current) {
      setLocalValue(value);
      if (!isFocused) {
        setInputText(formatParam(spec, value));
      }
    }
  }, [value, spec, isFocused]);

  const modified = !disabled && Math.abs(localValue - baseline) > 1e-6;

  const handlePreview = useCallback(
    (next: number) => {
      isDraggingRef.current = true;
      setLocalValue(next);
      setInputText(formatParam(spec, next));
      onPreview(next);
    },
    [spec, onPreview],
  );

  const handleCommit = useCallback(
    (next: number) => {
      isDraggingRef.current = false;
      const snapped = snapParam(spec, next);
      setLocalValue(snapped);
      setInputText(formatParam(spec, snapped));
      onCommit(snapped);
    },
    [spec, onCommit],
  );

  const handleReset = useCallback(() => {
    if (disabled) return;
    if (Math.abs(localValue - baseline) <= 1e-6) return;
    handleCommit(baseline);
  }, [disabled, localValue, baseline, handleCommit]);

  const commitInputText = () => {
    const parsed = parseParam(spec, inputText);
    if (parsed !== null && Math.abs(parsed - value) > 1e-9) {
      handleCommit(parsed);
    } else {
      setInputText(formatParam(spec, localValue));
    }
  };

  return (
    <div className="flex flex-col gap-0.5">
      {/* 顶行：滤片色点 + 参数标签 + 已修改 4px 微圆点 + 可选动作按钮 + 右对齐等宽数值框 */}
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <div
            title={tooltip}
            onDoubleClick={(e) => {
              e.preventDefault();
              handleReset();
            }}
            className={`flex min-w-0 items-center gap-1.5 ${disabled ? '' : 'cursor-default'}`}
          >
            {dotClass && (
              <span
                className={`h-1.5 w-1.5 shrink-0 rounded-full ${dotClass} ${
                  disabled ? 'opacity-40' : ''
                }`}
              />
            )}
            <span
              className={`truncate text-xs font-medium ${
                disabled ? 'text-studio-muted' : 'text-studio-fg'
              }`}
            >
              {label}
            </span>
            {modified && (
              <span className="h-1 w-1 shrink-0 rounded-full bg-studio-modified-dot" />
            )}
          </div>

          {action && (
            <button
              type="button"
              disabled={disabled || action.loading}
              title={action.tooltip}
              onClick={action.onClick}
              className="inline-flex shrink-0 items-center gap-1 rounded-badge px-1.5 py-0.5 text-[10.5px] font-medium text-studio-muted transition-colors hover:bg-studio-hover hover:text-studio-fg disabled:pointer-events-none disabled:opacity-40 cursor-pointer"
            >
              {action.loading ? (
                <Loader2 className="h-2.5 w-2.5 animate-spin" />
              ) : (
                <Sparkles className="h-2.5 w-2.5" strokeWidth={1.8} />
              )}
              <span>{action.label}</span>
            </button>
          )}
        </div>

        <input
          type="text"
          inputMode="decimal"
          aria-label={accessibilityLabel}
          disabled={disabled}
          value={inputText}
          onFocus={(e) => {
            setIsFocused(true);
            e.currentTarget.select();
          }}
          onChange={(e) => {
            const raw = e.target.value;
            if (/^[0-9+\-.−½]*$/.test(raw)) {
              setInputText(raw);
            }
          }}
          onBlur={() => {
            setIsFocused(false);
            commitInputText();
          }}
          onKeyDown={(e) => {
            // 聚焦输入时让 ⌘Z / Ctrl+Z 留在输入框内，不冒泡触发全局撤销
            if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z') {
              e.stopPropagation();
              return;
            }
            if (e.key === 'Enter') {
              e.preventDefault();
              commitInputText();
              e.currentTarget.blur();
            } else if (e.key === 'Escape') {
              e.preventDefault();
              setInputText(formatParam(spec, value));
              e.currentTarget.blur();
            } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
              e.preventDefault();
              const dir = e.key === 'ArrowUp' ? 1 : -1;
              const step = e.shiftKey ? spec.input_step * 5 : spec.input_step;
              const next = snapParam(spec, localValue + dir * step);
              if (next !== localValue) handleCommit(next);
            }
          }}
          className="font-mono-nums h-[22px] w-[62px] shrink-0 rounded-control border border-studio-input-border bg-studio-control px-1.5 text-right text-[11.5px] text-studio-fg outline-none transition-colors focus:border-studio-ring disabled:opacity-45"
        />
      </div>

      {/* 精密滑块 */}
      <StudioSlider
        min={spec.min}
        max={spec.max}
        step={spec.step}
        value={localValue}
        bipolar={spec.signed}
        gradient={gradient}
        disabled={disabled}
        ariaLabel={accessibilityLabel}
        onPreview={handlePreview}
        onCommit={handleCommit}
        onReset={handleReset}
      />

      {/* 可选暗房方向提示（亮—暗、偏青—偏红、软—硬） */}
      {hints && (
        <div
          className={`-mt-0.5 flex w-full justify-between text-[9.5px] text-studio-muted ${
            disabled ? 'opacity-45' : 'opacity-78'
          }`}
        >
          <span>{hints[0]}</span>
          <span>{hints[1]}</span>
        </div>
      )}
    </div>
  );
});
