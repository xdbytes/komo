import { useEffect, useRef, useState } from 'react';
import { Trash2, X } from 'lucide-react';
import { useI18n } from '../../i18n';
import { MAX_PRESET_NAME_LEN, validatePresetName } from '../../storage/presets';
import { InstrumentDivider, StudioButton } from '../ui/Glass';

/**
 * 保存预设弹窗（工业机械 instrument-popover + 一级 instrument-section，支持同名覆盖提示与名称校验）。
 */
export function SavePresetDialog({
  open,
  existingNames,
  initialName = '',
  onClose,
  onSave,
}: {
  open: boolean;
  existingNames: readonly string[];
  initialName?: string;
  onClose: () => void;
  onSave: (name: string) => void;
}) {
  const { t } = useI18n();
  const [name, setName] = useState(initialName);
  const [errorText, setErrorText] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) return;
    setName(initialName);
    setErrorText(null);
    const id = window.setTimeout(() => {
      inputRef.current?.focus();
      inputRef.current?.select();
    }, 20);
    return () => window.clearTimeout(id);
  }, [open, initialName]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  if (!open) return null;

  const trimmed = name.trim();
  const willOverwrite = trimmed.length > 0 && existingNames.includes(trimmed);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const check = validatePresetName(name);
    if (!check.ok) {
      if (check.error === 'empty_name') setErrorText(t('preset_error.empty_name'));
      else if (check.error === 'too_long') {
        setErrorText(t('preset_error.too_long', { max: MAX_PRESET_NAME_LEN }));
      } else {
        setErrorText(t('preset_error.invalid_name', { name: name.trim() }));
      }
      return;
    }
    onSave(check.name);
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="save-preset-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <form
        onSubmit={handleSubmit}
        className="instrument-popover flex w-full max-w-[400px] flex-col overflow-hidden"
      >
        <div className="instrument-header flex items-center justify-between px-4 py-3">
          <h2 id="save-preset-title" className="text-sm font-semibold text-studio-fg">
            {t('preset.save_dialog_title')}
          </h2>
          <StudioButton onClick={onClose} aria-label={t('command.close')}>
            <X className="h-4 w-4" strokeWidth={1.75} />
          </StudioButton>
        </div>
        <InstrumentDivider />

        <div className="flex flex-col gap-3 p-4">
          <div className="instrument-section flex flex-col gap-2 p-3">
            <label htmlFor="preset-name-input" className="text-xs font-medium text-studio-muted">
              {t('preset.save_name_label')}
            </label>
            <input
              id="preset-name-input"
              ref={inputRef}
              type="text"
              value={name}
              maxLength={MAX_PRESET_NAME_LEN + 4}
              onChange={(e) => {
                setName(e.target.value);
                setErrorText(null);
              }}
              placeholder={t('preset.save_name_placeholder')}
              className="instrument-recessed h-8 w-full px-2.5 text-xs text-studio-fg placeholder:text-studio-tertiary focus:border-studio-border-active focus:outline-none"
            />

            {errorText && <p className="text-[11px] font-medium text-studio-accent-red">{errorText}</p>}

            {!errorText && willOverwrite && (
              <p className="rounded-badge border border-studio-notice-border bg-studio-notice-bg px-2 py-1 text-[11px] text-studio-notice-fg">
                {t('preset.save_overwrite_hint', { name: trimmed })}
              </p>
            )}
          </div>
        </div>

        <InstrumentDivider />
        <div className="flex items-center justify-end gap-2 px-4 py-3">
          <StudioButton variant="outline" onClick={onClose}>
            {t('command.cancel')}
          </StudioButton>
          <StudioButton type="submit" variant="primary">
            {willOverwrite ? t('preset.save_overwrite_button') : t('preset.save_confirm_button')}
          </StudioButton>
        </div>
      </form>
    </div>
  );
}

/** 删除预设二次确认弹窗（明确命名待删除对象）。 */
export function DeletePresetDialog({
  presetName,
  onClose,
  onConfirm,
}: {
  presetName: string | null;
  onClose: () => void;
  onConfirm: (name: string) => void;
}) {
  const { t } = useI18n();

  useEffect(() => {
    if (!presetName) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [presetName, onClose]);

  if (!presetName) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="delete-preset-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="instrument-popover flex w-full max-w-[388px] flex-col overflow-hidden">
        <div className="instrument-header flex items-center justify-between px-4 py-3">
          <h2 id="delete-preset-title" className="truncate text-sm font-semibold text-studio-fg">
            {t('preset.delete_confirm_title', { name: presetName })}
          </h2>
          <StudioButton onClick={onClose} aria-label={t('command.close')}>
            <X className="h-4 w-4" strokeWidth={1.75} />
          </StudioButton>
        </div>
        <InstrumentDivider />

        <div className="p-4">
          <div className="instrument-section p-3 text-xs leading-relaxed text-studio-muted">
            {t('web.preset_delete_confirm_body')}
          </div>
        </div>

        <InstrumentDivider />
        <div className="flex items-center justify-end gap-2 px-4 py-3">
          <StudioButton variant="outline" onClick={onClose}>
            {t('command.cancel')}
          </StudioButton>
          <button
            type="button"
            onClick={() => onConfirm(presetName)}
            className="inline-flex h-[28px] items-center gap-1.5 rounded-control border border-studio-danger-border bg-studio-danger-bg px-3 text-xs font-medium text-studio-danger-fg transition-opacity hover:opacity-90 cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring"
          >
            <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} />
            <span>{t('command.delete')}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
