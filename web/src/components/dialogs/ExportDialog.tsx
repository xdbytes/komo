import { useEffect } from 'react';
import { Download, X } from 'lucide-react';
import type { ExportFormat, ExportSpace } from '../../engine/types';
import { useI18n } from '../../i18n';
import {
  DEFAULT_EXPORT_QUALITY,
  MAX_EXPORT_QUALITY,
  MIN_EXPORT_QUALITY,
  clampExportQuality,
} from '../../state/settings';
import { supportsSaveFilePicker } from '../../storage/directory';
import { InstrumentDivider, StudioButton, StudioSlider } from '../ui/Glass';

function RadioRow({
  checked,
  disabled = false,
  label,
  onSelect,
}: {
  checked: boolean;
  disabled?: boolean;
  label: string;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={checked}
      disabled={disabled}
      onClick={onSelect}
      className={`flex w-full items-center gap-2.5 rounded-segment px-2 py-1.5 text-left text-xs transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring ${
        disabled
          ? 'cursor-not-allowed opacity-40'
          : checked
            ? 'instrument-keycap-active text-studio-fg font-medium cursor-pointer'
            : 'border border-transparent text-studio-fg/90 hover:bg-studio-hover cursor-pointer'
      }`}
    >
      <span
        className={`flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded-full border transition-colors ${
          checked ? 'border-studio-accent-red' : 'border-studio-input-border'
        }`}
      >
        {checked && <span className="h-1.5 w-1.5 rounded-full bg-studio-accent-red" />}
      </span>
      <span className="min-w-0 flex-1 truncate">{label}</span>
    </button>
  );
}

/**
 * 完整无限制成品导出模态框（OUT-01 / WEB-02，1:1 对齐 desktop-ui.md 与 export_dialog.rs）：
 * - 外层 `instrument-popover` + 一级 `instrument-section` 分组卡 + CNC 刻槽分隔线；
 * - JPEG 8 位（质量 50–100 可调、默认 95，sRGB / Display P3）与 TIFF 16 位无损（sRGB / Display P3 / Adobe RGB）；
 * - 切换至 JPEG 时若原为 Adobe RGB 自动回落 Display P3；
 * - 点击导出按钮在同步用户手势内触发回调，供 Chrome/Edge 立即弹出 `showSaveFilePicker()`。
 */
export function ExportDialog({
  open,
  format,
  space,
  quality,
  photoWidth,
  photoHeight,
  filmDisplayName,
  paperDisplayName,
  onChangeFormat,
  onChangeSpace,
  onChangeQuality,
  onClose,
  onConfirm,
}: {
  open: boolean;
  format: ExportFormat;
  space: ExportSpace;
  quality: number;
  photoWidth: number;
  photoHeight: number;
  filmDisplayName: string;
  paperDisplayName: string | null;
  onChangeFormat: (format: ExportFormat) => void;
  onChangeSpace: (space: ExportSpace) => void;
  onChangeQuality: (quality: number) => void;
  onClose: () => void;
  onConfirm: (format: ExportFormat, space: ExportSpace, quality: number) => void;
}) {
  const { t } = useI18n();
  const safeQuality = clampExportQuality(quality);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      } else if (e.key === 'Enter' && !e.metaKey && !e.ctrlKey && !e.altKey) {
        const tag = (e.target as HTMLElement | null)?.tagName;
        if (tag !== 'BUTTON' && tag !== 'A') {
          e.preventDefault();
          onConfirm(format, space, safeQuality);
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose, onConfirm, format, space, safeQuality]);

  if (!open) return null;

  const allowAdobe = format === 'tiff16';
  const hasNativePicker = supportsSaveFilePicker();
  const isReversal = paperDisplayName === null;
  const qualityModified = safeQuality !== DEFAULT_EXPORT_QUALITY;

  const handleFormatSelect = (next: ExportFormat) => {
    onChangeFormat(next);
    if (next === 'jpeg8' && space === 'adobe_rgb') {
      onChangeSpace('display_p3');
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="export-dialog-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="instrument-popover flex w-full max-w-[468px] flex-col overflow-hidden">
        {/* 页头 */}
        <div className="instrument-header flex items-center justify-between px-4 py-3">
          <h2 id="export-dialog-title" className="text-sm font-semibold text-studio-fg">
            {t('export.dialog_title')}
          </h2>
          <StudioButton onClick={onClose} aria-label={t('command.close')}>
            <X className="h-4 w-4" strokeWidth={1.75} />
          </StudioButton>
        </div>
        <InstrumentDivider />

        {/* 内容区：严格一级 instrument-section 分组卡 */}
        <div className="flex flex-col gap-3.5 p-4">
          {/* 文件格式 */}
          <div className="instrument-section flex flex-col gap-2 p-3">
            <span className="text-[11px] font-semibold tracking-[0.02em] text-studio-muted">
              {t('export.format')}
            </span>
            <div role="radiogroup" aria-label={t('export.format')} className="flex flex-col gap-1">
              <RadioRow
                checked={format === 'jpeg8'}
                label={t('export.format_jpeg')}
                onSelect={() => handleFormatSelect('jpeg8')}
              />
              <RadioRow
                checked={format === 'tiff16'}
                label={t('export.format_tiff')}
                onSelect={() => handleFormatSelect('tiff16')}
              />
            </div>

            {format === 'jpeg8' && (
              <>
                <InstrumentDivider className="my-0.5" />
                <div className="flex flex-col gap-1.5">
                  <div className="flex items-center justify-between gap-2 text-xs">
                    <span
                      className="select-none font-medium text-studio-muted"
                      onDoubleClick={() => onChangeQuality(DEFAULT_EXPORT_QUALITY)}
                    >
                      {t('export.jpeg_quality')}
                    </span>
                    <span
                      className={`select-none font-mono-nums font-medium ${
                        qualityModified ? 'text-studio-accent-red' : 'text-studio-fg'
                      }`}
                      onDoubleClick={() => onChangeQuality(DEFAULT_EXPORT_QUALITY)}
                    >
                      {safeQuality}
                    </span>
                  </div>
                  <StudioSlider
                    min={MIN_EXPORT_QUALITY}
                    max={MAX_EXPORT_QUALITY}
                    step={1}
                    value={safeQuality}
                    baseline={DEFAULT_EXPORT_QUALITY}
                    modified={qualityModified}
                    ariaLabel={t('export.jpeg_quality')}
                    onPreview={(v) => onChangeQuality(clampExportQuality(v))}
                    onCommit={(v) => onChangeQuality(clampExportQuality(v))}
                    onReset={() => onChangeQuality(DEFAULT_EXPORT_QUALITY)}
                  />
                </div>
              </>
            )}
          </div>

          {/* 色彩空间 */}
          <div className="instrument-section flex flex-col gap-2 p-3">
            <span className="text-[11px] font-semibold tracking-[0.02em] text-studio-muted">
              {t('export.color_space')}
            </span>
            <div
              role="radiogroup"
              aria-label={t('export.color_space')}
              className="flex flex-col gap-1"
            >
              <RadioRow
                checked={space === 'srgb'}
                label={t('export.space_srgb')}
                onSelect={() => onChangeSpace('srgb')}
              />
              <RadioRow
                checked={space === 'display_p3'}
                label={t('export.space_p3')}
                onSelect={() => onChangeSpace('display_p3')}
              />
              <RadioRow
                checked={space === 'adobe_rgb'}
                disabled={!allowAdobe}
                label={t('export.space_adobe')}
                onSelect={() => {
                  if (allowAdobe) onChangeSpace('adobe_rgb');
                }}
              />
            </div>
          </div>

          {/* 导出摘要（像素尺寸 / 当前配方 / ICC 与 EXIF 说明） */}
          <div className="instrument-section flex flex-col gap-2 p-3 text-xs text-studio-muted">
            <div className="flex items-center justify-between gap-3">
              <span className="shrink-0">{t('export.summary_size')}</span>
              <span className="font-mono-nums font-medium text-studio-fg">
                {photoWidth} × {photoHeight}
              </span>
            </div>

            <div className="flex items-center justify-between gap-3">
              <span className="shrink-0">
                {isReversal ? t('export.summary_reversal_stock') : t('export.summary_stock')}
              </span>
              <span className="min-w-0 truncate text-right font-medium text-studio-fg">
                {isReversal ? filmDisplayName : `${filmDisplayName} → ${paperDisplayName}`}
              </span>
            </div>

            <InstrumentDivider className="my-0.5" />
            <div className="leading-relaxed">
              {isReversal ? t('export.summary_metadata_reversal') : t('export.summary_metadata')}
            </div>
          </div>
        </div>

        {/* 底栏动作 */}
        <InstrumentDivider />
        <div className="flex items-center justify-end gap-2 px-4 py-3">
          <StudioButton variant="outline" onClick={onClose}>
            {t('command.cancel')}
          </StudioButton>
          <StudioButton
            variant="primary"
            onClick={() => {
              // 注意：同步用户手势内直接触发，保证 Chrome/Edge showSaveFilePicker 不报 SecurityError
              onConfirm(format, space, safeQuality);
            }}
          >
            <Download className="h-3.5 w-3.5" strokeWidth={1.75} />
            <span>
              {hasNativePicker ? t('export.confirm_button') : t('web.export_download_button')}
            </span>
          </StudioButton>
        </div>
      </div>
    </div>
  );
}
