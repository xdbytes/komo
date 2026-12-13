import { memo, useCallback, useEffect, useRef, useState } from 'react';
import type { ParamSpec } from '../../engine/types';
import { formatParam, parseParam, snapParam } from '../../utils/format';
import { StudioSlider } from '../ui/Glass';

/**
 * 精密机械参数控件（1:1 对齐 crates/komo-desktop/src/editor/param.rs）：
 * - 支持 `full`（全宽推子，用于曝光 / 印放曝光 / 水平校正）与 `inline`（单行标签 + 推子 + 数值框横向对齐）；
 * - 纯中性 CNC 深凹槽直轨 + 13 × 19 px 矩形机械推子帽（偏离基准时准星变正红）；
 * - 彻底移除彩色渐变轨道，CMY 仅保留标签前 5.5 px 低饱和光学滤片圆点；
 * - 等宽右对齐数值框嵌入浅凹槽，偏离基准时变为正红并伴随标题旁 4 px 红点；双击复位。
 */
export const ParamControl = memo(function ParamControl({
  spec,
  label,
  accessibilityLabel,
  tooltip,
  value,
  baseline,
  disabled,
  layout = 'full',
  dotClass,
  hints,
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
  layout?: 'full' | 'inline';
  dotClass?: string;
  hints?: readonly [string, string];
  onPreview: (v: number) => void;
  onCommit: (v: number) => void;
}) {
  const [localValue, setLocalValue] = useState<number>(value);
  const [inputText, setInputText] = useState<string>(() => formatParam(spec, value));
  const [isFocused, setIsFocused] = useState(false);
  const isDraggingRef = useRef(false);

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

  const renderNumberInput = (compactWidth: boolean) => (
    <input
      type="text"
      inputMode="decimal"
      aria-label={accessibilityLabel}
      disabled={disabled}
      value={inputText}
      onDoubleClick={(e) => {
        e.preventDefault();
        handleReset();
      }}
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
      className={`instrument-recessed font-mono-nums h-[22px] w-[56px] shrink-0 !rounded-badge px-1.5 text-right outline-none transition-colors focus:border-studio-border-active disabled:opacity-45 ${
        compactWidth ? 'text-[11px]' : 'text-[11.5px]'
      } ${
        disabled
          ? 'text-studio-tertiary'
          : modified
            ? 'font-medium text-studio-accent-red'
            : 'text-studio-fg'
      }`}
    />
  );

  const sliderEl = (
    <StudioSlider
      min={spec.min}
      max={spec.max}
      step={spec.step}
      value={localValue}
      bipolar={spec.signed}
      baseline={baseline}
      modified={modified}
      disabled={disabled}
      ariaLabel={accessibilityLabel}
      onPreview={handlePreview}
      onCommit={handleCommit}
      onReset={handleReset}
    />
  );

  if (layout === 'inline') {
    const inlineTitle = tooltip ? `${label} — ${tooltip}` : label;
    return (
      <div className="flex w-full flex-col">
        <div className="flex w-full items-center gap-[6px]">
          <div
            title={inlineTitle}
            onDoubleClick={(e) => {
              e.preventDefault();
              handleReset();
            }}
            className="flex w-[74px] min-w-0 shrink-0 items-center gap-1 cursor-default"
          >
            {dotClass && (
              <span
                className={`h-[5.5px] w-[5.5px] shrink-0 rounded-full ${dotClass} ${
                  disabled ? 'opacity-40' : ''
                }`}
              />
            )}
            <span
              className={`min-w-0 truncate text-[11.5px] font-medium ${
                disabled ? 'text-studio-tertiary' : 'text-studio-fg'
              }`}
            >
              {label}
            </span>
            {modified && (
              <span className="h-1 w-1 shrink-0 rounded-full bg-studio-accent-red" />
            )}
          </div>
          <div className="min-w-0 flex-1">{sliderEl}</div>
          {renderNumberInput(true)}
        </div>
        {hints && (
          <div
            className={`-mt-[2.5px] flex w-full justify-between pl-[80px] pr-[62px] text-[9px] leading-[1.15] text-studio-tertiary ${
              disabled ? 'opacity-45' : ''
            }`}
          >
            <span>{hints[0]}</span>
            <span>{hints[1]}</span>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-0.5">
      {/* 顶行：5.5 px 光学滤片点 + 参数标签 + 4 px 正红修改点 + 右对齐等宽凹槽数值框 */}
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
                className={`h-[5.5px] w-[5.5px] shrink-0 rounded-full ${dotClass} ${
                  disabled ? 'opacity-40' : ''
                }`}
              />
            )}
            <span
              className={`truncate text-xs font-medium ${
                disabled ? 'text-studio-tertiary' : 'text-studio-fg'
              }`}
            >
              {label}
            </span>
            {modified && (
              <span className="h-1 w-1 shrink-0 rounded-full bg-studio-accent-red" />
            )}
          </div>
        </div>

        {renderNumberInput(false)}
      </div>

      {/* 精密机械推子滑块 */}
      {sliderEl}

      {/* 可选暗房方向提示 */}
      {hints && (
        <div
          className={`-mt-0.5 flex w-full justify-between text-[9.5px] text-studio-tertiary ${
            disabled ? 'opacity-45' : ''
          }`}
        >
          <span>{hints[0]}</span>
          <span>{hints[1]}</span>
        </div>
      )}
    </div>
  );
});
