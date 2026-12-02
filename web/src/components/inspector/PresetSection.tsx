import { memo, useRef } from 'react';
import { BookmarkPlus, Download, Link2, Trash2, Upload } from 'lucide-react';
import { useI18n } from '../../i18n';
import type { PresetRecord } from '../../storage/presets';
import { PanelSection, StudioButton } from '../ui/Glass';

/**
 * 右侧参数工坊「预设」平铺分组（UX-04 / D-37 / WEB-03）：
 * - 位于直方图下方、胶片分组上方（`PanelSection` + `divided`，严格不套卡片）；
 * - 预设下拉选择 + 「保存…」「删除」按钮 + 持久化「包含负片曝光」勾选开关；
 * - 提供 `.spektrum` 导入 / 导出与纯本地 URL Hash 配方链接复制（零服务端，PRV-01）。
 */
export const PresetSection = memo(function PresetSection({
  presets,
  selectedPresetName,
  includeExposure,
  disabled,
  open,
  onToggleOpen,
  onSelectPreset,
  onOpenSaveDialog,
  onRequestDeletePreset,
  onToggleIncludeExposure,
  onImportPresetFile,
  onExportPresetFile,
  onCopyRecipeLink,
}: {
  presets: readonly PresetRecord[];
  selectedPresetName: string;
  includeExposure: boolean;
  disabled: boolean;
  open: boolean;
  onToggleOpen: () => void;
  onSelectPreset: (name: string) => void;
  onOpenSaveDialog: () => void;
  onRequestDeletePreset: (name: string) => void;
  onToggleIncludeExposure: (checked: boolean) => void;
  onImportPresetFile: (file: File) => void;
  onExportPresetFile: () => void;
  onCopyRecipeLink: () => void;
}) {
  const { t } = useI18n();
  const importInputRef = useRef<HTMLInputElement | null>(null);

  const canDelete = selectedPresetName.length > 0 && presets.some((p) => p.name === selectedPresetName);

  return (
    <PanelSection
      title={t('preset.section')}
      divided
      collapsible
      open={open}
      onToggle={onToggleOpen}
      trailing={
        <div className="flex items-center gap-0.5">
          <StudioButton
            onClick={() => importInputRef.current?.click()}
            title={t('web.preset_import_tooltip')}
            aria-label={t('web.preset_import')}
            className="h-[22px] px-1"
          >
            <Upload className="h-3 w-3" strokeWidth={1.75} />
          </StudioButton>
          <StudioButton
            disabled={disabled}
            onClick={onExportPresetFile}
            title={t('web.preset_export_tooltip')}
            aria-label={t('web.preset_export')}
            className="h-[22px] px-1"
          >
            <Download className="h-3 w-3" strokeWidth={1.75} />
          </StudioButton>
          <StudioButton
            disabled={disabled}
            onClick={onCopyRecipeLink}
            title={t('web.share_recipe_tooltip')}
            aria-label={t('web.share_recipe')}
            className="h-[22px] px-1"
          >
            <Link2 className="h-3 w-3" strokeWidth={1.75} />
          </StudioButton>
        </div>
      }
    >
      <input
        ref={importInputRef}
        type="file"
        accept=".spektrum,text/plain"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) onImportPresetFile(f);
          e.target.value = '';
        }}
      />

      {/* 第一行：预设选择框 + 保存 / 删除 */}
      <div className="flex items-center gap-1.5">
        <select
          aria-label={t('preset.section')}
          disabled={disabled || presets.length === 0}
          value={selectedPresetName}
          onChange={(e) => {
            const val = e.target.value;
            if (val) onSelectPreset(val);
          }}
          className="instrument-recessed h-[26px] min-w-0 flex-1 truncate px-2 text-xs text-studio-fg focus:border-studio-border-active focus:outline-none disabled:cursor-default disabled:opacity-45 cursor-pointer"
        >
          <option value="">
            {presets.length === 0 ? t('preset.empty_placeholder') : t('preset.placeholder')}
          </option>
          {presets.map((p) => (
            <option key={p.name} value={p.name}>
              {p.name}
            </option>
          ))}
        </select>

        <StudioButton
          variant="outline"
          disabled={disabled}
          onClick={onOpenSaveDialog}
          title={t('preset.save')}
          aria-label={t('preset.save')}
          className="h-[26px] px-2"
        >
          <BookmarkPlus className="h-3.5 w-3.5" strokeWidth={1.75} />
        </StudioButton>

        <StudioButton
          variant="outline"
          disabled={!canDelete}
          onClick={() => {
            if (canDelete) onRequestDeletePreset(selectedPresetName);
          }}
          title={t('preset.delete_tooltip')}
          aria-label={t('preset.delete_tooltip')}
          className="h-[26px] px-2"
        >
          <Trash2 className="h-3.5 w-3.5" strokeWidth={1.75} />
        </StudioButton>
      </div>

      {/* 第二行：持久化「包含负片曝光」勾选开关 */}
      <label
        title={t('preset.include_exposure_tooltip')}
        className="flex items-center gap-2 text-[11px] text-studio-muted hover:text-studio-fg cursor-pointer select-none"
      >
        <input
          type="checkbox"
          checked={includeExposure}
          onChange={(e) => onToggleIncludeExposure(e.target.checked)}
          className="h-3.5 w-3.5 rounded-[3px] border border-studio-input-border bg-studio-recessed accent-studio-accent-red cursor-pointer"
        />
        <span className="truncate">{t('preset.include_exposure')}</span>
      </label>
    </PanelSection>
  );
});
