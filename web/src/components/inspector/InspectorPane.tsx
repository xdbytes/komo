import { memo, useCallback, useMemo, useState } from 'react';
import { ClipboardPaste, Copy, RotateCcw } from 'lucide-react';
import type { EditState, ParamSpecs, RenderTransport, StockGallery } from '../../engine/types';
import { useI18n } from '../../i18n';
import {
  BORDER_STYLE_OPTIONS,
  borderSupportsWidth,
  BW_FILTER_OPTIONS,
  FRAME_OPTIONS,
  getActiveFilmKind,
  isDirectScanId,
  isMacPlatform,
  PAPER_BORDER_TONE_OPTIONS,
  PRINT_SURFACE_OPTIONS,
  supportsPrintSurface,
} from '../../utils/format';
import { GlassBadge, PaneHeader, PanelSection, PillSwitch, StudioButton } from '../ui/Glass';
import type { PresetRecord } from '../../storage/presets';
import { HistogramPanel } from './HistogramPanel';
import { ParamControl } from './ParamControl';
import { PresetSection } from './PresetSection';

function SwitchRow<T extends string>({
  label,
  tooltip,
  valueText,
  modified,
  disabled,
  options,
  value,
  rowSplit,
  onChange,
  onReset,
}: {
  label: string;
  tooltip: string;
  valueText: string;
  modified: boolean;
  disabled: boolean;
  options: { value: T; label: string; description: string; dotClass?: string }[];
  value: T;
  rowSplit?: number;
  onChange: (next: T) => void;
  onReset: () => void;
}) {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center justify-between gap-2">
        <div
          title={tooltip}
          onDoubleClick={(e) => {
            e.preventDefault();
            if (!disabled && modified) onReset();
          }}
          className="flex min-w-0 items-center gap-1.5"
        >
            <span
              className={`truncate text-xs font-medium ${
                disabled ? 'text-studio-tertiary' : 'text-studio-fg'
              }`}
            >
              {label}
            </span>
            {modified && !disabled && (
              <span className="h-1 w-1 shrink-0 rounded-full bg-studio-accent-red" />
            )}
          </div>
          <span
            className={`font-mono-nums shrink-0 text-[11px] ${
              modified && !disabled ? 'font-medium text-studio-accent-red' : 'text-studio-muted'
            }`}
          >
            {valueText}
          </span>
      </div>
      <PillSwitch<T>
        stretch
        rowSplit={rowSplit}
        ariaLabel={label}
        disabled={disabled}
        value={value}
        onChange={onChange}
        options={options}
      />
    </div>
  );
}

export type NumericParamPath =
  | 'film.exposure'
  | 'film.temperature'
  | 'film.tint'
  | 'film.halation'
  | 'film.grain'
  | 'tone.contrast'
  | 'tone.highlights'
  | 'tone.shadows'
  | 'tone.saturation'
  | 'tone.color_depth'
  | 'print.exposure'
  | 'print.cyan'
  | 'print.magenta'
  | 'print.yellow'
  | 'print.bw_grade'
  | 'border.width';

export const InspectorPane = memo(function InspectorPane({
  transport,
  themeKey,
  gallery,
  specs,
  state,
  hasPhoto,
  exposureBaseline,
  autoExposureLoading,
  onPreviewParam,
  onCommitParam,
  onAutoExposure,
  onFrameChange,
  onBwFilterChange,
  onSurfaceChange,
  onBorderStyleChange,
  onBorderPaperToneChange,
  onBorderInnerBlackChange,
  onCopySettings,
  onPasteSettings,
  onResetAll,
  onResetFilmSection,
  onResetToneSection,
  onResetPrintSection,
  onResetBorderSection,
  presets,
  selectedPresetName,
  includeExposureInPreset,
  onSelectPreset,
  onOpenSavePresetDialog,
  onRequestDeletePreset,
  onToggleIncludeExposure,
  onImportPresetFile,
  onExportPresetFile,
  onCopyRecipeLink,
}: {
  transport: RenderTransport | null;
  themeKey: string;
  gallery: StockGallery | null;
  specs: ParamSpecs | null;
  state: EditState | null;
  hasPhoto: boolean;
  exposureBaseline: number;
  autoExposureLoading: boolean;
  onPreviewParam: (path: NumericParamPath, value: number) => void;
  onCommitParam: (path: NumericParamPath, value: number) => void;
  onAutoExposure: () => void;
  onFrameChange: (frame: EditState['film']['frame']) => void;
  onBwFilterChange: (filter: EditState['film']['bw_filter']) => void;
  onSurfaceChange: (surface: EditState['print']['surface']) => void;
  onBorderStyleChange: (style: EditState['border']['style']) => void;
  onBorderPaperToneChange: (tone: EditState['border']['paper_tone']) => void;
  onBorderInnerBlackChange: (enabled: boolean) => void;
  onCopySettings: () => void;
  onPasteSettings: () => void;
  onResetAll: () => void;
  onResetFilmSection: () => void;
  onResetToneSection: () => void;
  onResetPrintSection: () => void;
  onResetBorderSection: () => void;
  presets: readonly PresetRecord[];
  selectedPresetName: string;
  includeExposureInPreset: boolean;
  onSelectPreset: (name: string) => void;
  onOpenSavePresetDialog: () => void;
  onRequestDeletePreset: (name: string) => void;
  onToggleIncludeExposure: (checked: boolean) => void;
  onImportPresetFile: (file: File) => void;
  onExportPresetFile: () => void;
  onCopyRecipeLink: () => void;
}) {
  const { t } = useI18n();
  const isMac = isMacPlatform();
  const disabled = !hasPhoto || !state || !specs;

  const [presetsOpen, setPresetsOpen] = useState(true);
  const [filmOpen, setFilmOpen] = useState(true);
  const [toneOpen, setToneOpen] = useState(true);
  const [printOpen, setPrintOpen] = useState(true);
  const [borderOpen, setBorderOpen] = useState(true);

  const filmKind = state ? getActiveFilmKind(gallery, state.film.stock) : 'negative';
  const isReversal = filmKind === 'reversal';
  const isBw = filmKind === 'bw_negative';
  const isDirectNeg = Boolean(state && isDirectScanId(state.print.paper));
  const showSurface = Boolean(state && supportsPrintSurface(gallery, state));

  const filmModified = Boolean(
    !disabled &&
      state &&
      specs &&
      (state.film.frame !== '135' ||
        Math.abs(state.film.exposure - exposureBaseline) > 1e-6 ||
        Math.abs(state.film.halation - specs.halation.default) > 1e-6 ||
        Math.abs(state.film.grain - specs.grain.default) > 1e-6 ||
        (isBw && state.film.bw_filter !== 'none') ||
        (!isBw &&
          (Math.abs(state.film.temperature - specs.wb.default) > 1e-6 ||
            Math.abs(state.film.tint - specs.wb.default) > 1e-6))),
  );
  const toneModified = Boolean(
    !disabled &&
      state &&
      (Math.abs(state.tone.highlights) > 1e-6 ||
        Math.abs(state.tone.shadows) > 1e-6 ||
        (!isBw &&
          (Math.abs(state.tone.contrast) > 1e-6 ||
            Math.abs(state.tone.saturation) > 1e-6 ||
            Math.abs(state.tone.color_depth) > 1e-6))),
  );
  const printModified = Boolean(
    !disabled &&
      state &&
      specs &&
      !isReversal &&
      ((showSurface && state.print.surface !== 'clean') ||
        Math.abs(state.print.exposure) > 1e-6 ||
        (isBw
          ? Math.abs(state.print.bw_grade - specs.grade.default) > 1e-6
          : Math.abs(state.print.cyan) > 1e-6 ||
            Math.abs(state.print.magenta) > 1e-6 ||
            Math.abs(state.print.yellow) > 1e-6)),
  );
  const borderModified = Boolean(
    !disabled &&
      state &&
      specs &&
      (state.border.style !== 'none' ||
        Math.abs(state.border.width - specs.borderWidth.default) > 1e-6 ||
        state.border.paper_tone !== 'warm_white' ||
        !state.border.inner_black),
  );

  const renderSectionResetBtn = (onClick: () => void) => (
    <StudioButton
      onClick={onClick}
      title={t('command.reset_section')}
      aria-label={t('command.reset_section')}
      className="h-[20px] px-1"
    >
      <RotateCcw className="h-[11px] w-[11px]" strokeWidth={1.75} />
    </StudioButton>
  );

  const kCopy = isMac ? '⌘⇧C' : 'Ctrl+Shift+C';
  const kPaste = isMac ? '⌘⇧V' : 'Ctrl+Shift+V';
  const kReset = isMac ? '⌘⇧R' : 'Ctrl+Shift+R';

  // 稳定回调避免打断 ParamControl 的 memo
  const previewNegExp = useCallback((v: number) => onPreviewParam('film.exposure', v), [onPreviewParam]);
  const commitNegExp = useCallback((v: number) => onCommitParam('film.exposure', v), [onCommitParam]);
  const previewHalation = useCallback((v: number) => onPreviewParam('film.halation', v), [onPreviewParam]);
  const commitHalation = useCallback((v: number) => onCommitParam('film.halation', v), [onCommitParam]);
  const previewTemp = useCallback((v: number) => onPreviewParam('film.temperature', v), [onPreviewParam]);
  const commitTemp = useCallback((v: number) => onCommitParam('film.temperature', v), [onCommitParam]);
  const previewTint = useCallback((v: number) => onPreviewParam('film.tint', v), [onPreviewParam]);
  const commitTint = useCallback((v: number) => onCommitParam('film.tint', v), [onCommitParam]);
  const previewContrast = useCallback((v: number) => onPreviewParam('tone.contrast', v), [onPreviewParam]);
  const commitContrast = useCallback((v: number) => onCommitParam('tone.contrast', v), [onCommitParam]);
  const previewHighlights = useCallback((v: number) => onPreviewParam('tone.highlights', v), [onPreviewParam]);
  const commitHighlights = useCallback((v: number) => onCommitParam('tone.highlights', v), [onCommitParam]);
  const previewShadows = useCallback((v: number) => onPreviewParam('tone.shadows', v), [onPreviewParam]);
  const commitShadows = useCallback((v: number) => onCommitParam('tone.shadows', v), [onCommitParam]);
  const previewSaturation = useCallback((v: number) => onPreviewParam('tone.saturation', v), [onPreviewParam]);
  const commitSaturation = useCallback((v: number) => onCommitParam('tone.saturation', v), [onCommitParam]);
  const previewColorDepth = useCallback((v: number) => onPreviewParam('tone.color_depth', v), [onPreviewParam]);
  const commitColorDepth = useCallback((v: number) => onCommitParam('tone.color_depth', v), [onCommitParam]);
  const previewGrain = useCallback((v: number) => onPreviewParam('film.grain', v), [onPreviewParam]);
  const commitGrain = useCallback((v: number) => onCommitParam('film.grain', v), [onCommitParam]);
  const previewPrintExp = useCallback((v: number) => onPreviewParam('print.exposure', v), [onPreviewParam]);
  const commitPrintExp = useCallback((v: number) => onCommitParam('print.exposure', v), [onCommitParam]);
  const previewCyan = useCallback((v: number) => onPreviewParam('print.cyan', v), [onPreviewParam]);
  const commitCyan = useCallback((v: number) => onCommitParam('print.cyan', v), [onCommitParam]);
  const previewMagenta = useCallback((v: number) => onPreviewParam('print.magenta', v), [onPreviewParam]);
  const commitMagenta = useCallback((v: number) => onCommitParam('print.magenta', v), [onCommitParam]);
  const previewYellow = useCallback((v: number) => onPreviewParam('print.yellow', v), [onPreviewParam]);
  const commitYellow = useCallback((v: number) => onCommitParam('print.yellow', v), [onCommitParam]);
  const previewGrade = useCallback((v: number) => onPreviewParam('print.bw_grade', v), [onPreviewParam]);
  const commitGrade = useCallback((v: number) => onCommitParam('print.bw_grade', v), [onCommitParam]);
  const previewBorderWidth = useCallback(
    (v: number) => onPreviewParam('border.width', v),
    [onPreviewParam],
  );
  const commitBorderWidth = useCallback(
    (v: number) => onCommitParam('border.width', v),
    [onCommitParam],
  );

  const framePills = useMemo(
    () =>
      FRAME_OPTIONS.map((f) => ({
        value: f.id,
        label: f.shortLabel(t),
        description: f.description(t),
      })),
    [t],
  );
  const bwFilterPills = useMemo(
    () =>
      BW_FILTER_OPTIONS.map((f) => ({
        value: f.id,
        label: f.shortLabel(t),
        description: f.description(t),
        dotClass: f.dotClass,
      })),
    [t],
  );
  const surfacePills = useMemo(
    () =>
      PRINT_SURFACE_OPTIONS.map((s) => ({
        value: s.id,
        label: s.shortLabel(t),
        description: s.description(t),
      })),
    [t],
  );
  const borderStylePills = useMemo(
    () =>
      BORDER_STYLE_OPTIONS.map((b) => ({
        value: b.id,
        label: b.shortLabel(t),
        description: b.description(t),
      })),
    [t],
  );
  const paperBorderTonePills = useMemo(
    () =>
      PAPER_BORDER_TONE_OPTIONS.map((tone) => ({
        value: tone.id,
        label: tone.shortLabel(t),
        description: tone.description(t),
      })),
    [t],
  );
  const innerBlackPills = useMemo(
    () => [
      {
        value: 'off' as const,
        label: t('inspector.border_off'),
        description: t('inspector.border_inner_black_tooltip'),
      },
      {
        value: 'on' as const,
        label: t('inspector.border_on'),
        description: t('inspector.border_inner_black_tooltip'),
      },
    ],
    [t],
  );

  const activeFrame = state?.film.frame ?? '135';
  const activeFrameMeta = FRAME_OPTIONS.find((f) => f.id === activeFrame) ?? FRAME_OPTIONS[2];

  const activeBwFilter = state?.film.bw_filter ?? 'none';
  const activeBwFilterMeta =
    BW_FILTER_OPTIONS.find((f) => f.id === activeBwFilter) ?? BW_FILTER_OPTIONS[0];

  const activeSurface = state?.print.surface ?? 'clean';
  const activeSurfaceMeta =
    PRINT_SURFACE_OPTIONS.find((s) => s.id === activeSurface) ?? PRINT_SURFACE_OPTIONS[0];

  const activeBorderStyle = state?.border.style ?? 'none';
  const activeBorderStyleMeta =
    BORDER_STYLE_OPTIONS.find((b) => b.id === activeBorderStyle) ?? BORDER_STYLE_OPTIONS[0];
  const activePaperTone = state?.border.paper_tone ?? 'warm_white';
  const activePaperToneMeta =
    PAPER_BORDER_TONE_OPTIONS.find((tone) => tone.id === activePaperTone) ??
    PAPER_BORDER_TONE_OPTIONS[0];
  const activeInnerBlack = state?.border.inner_black ?? true;

  const filmSectionTitle = isReversal
    ? t('inspector.reversal')
    : isBw
      ? t('inspector.bw_negative_section')
      : t('inspector.negative');

  const autoAction = useMemo(
    () => ({
      label: t('inspector.auto_exposure'),
      tooltip: t('inspector.auto_exposure_tooltip'),
      loading: autoExposureLoading,
      onClick: onAutoExposure,
    }),
    [t, autoExposureLoading, onAutoExposure],
  );

  const printExpHints = useMemo(
    () => [t('inspector.print_lighter'), t('inspector.print_darker')] as const,
    [t],
  );
  const cyanHints = useMemo(
    () => [t('inspector.filter_more_cyan'), t('inspector.filter_more_red')] as const,
    [t],
  );
  const magentaHints = useMemo(
    () => [t('inspector.filter_more_magenta'), t('inspector.filter_more_green')] as const,
    [t],
  );
  const yellowHints = useMemo(
    () => [t('inspector.filter_more_yellow'), t('inspector.filter_more_blue')] as const,
    [t],
  );
  const tempHints = useMemo(
    () => [t('inspector.temp_cool'), t('inspector.temp_warm')] as const,
    [t],
  );
  const tintHints = useMemo(
    () => [t('inspector.tint_green'), t('inspector.tint_magenta')] as const,
    [t],
  );
  const contrastHints = useMemo(
    () => [t('inspector.contrast_soft'), t('inspector.contrast_hard')] as const,
    [t],
  );
  const highlightsHints = useMemo(
    () => [t('inspector.highlights_lower'), t('inspector.highlights_raise')] as const,
    [t],
  );
  const shadowsHints = useMemo(
    () => [t('inspector.shadows_deepen'), t('inspector.shadows_lift')] as const,
    [t],
  );
  const saturationHints = useMemo(
    () => [t('inspector.saturation_less'), t('inspector.saturation_more')] as const,
    [t],
  );
  const gradeHints = useMemo(
    () => [t('inspector.grade_soft'), t('inspector.grade_hard')] as const,
    [t],
  );
  const borderWidthHints = useMemo(
    () => [t('inspector.border_narrow'), t('inspector.border_wide')] as const,
    [t],
  );

  const renderSurfaceRow = () => (
    <SwitchRow<EditState['print']['surface']>
      label={t('inspector.print_surface')}
      tooltip={t('inspector.print_surface_tooltip')}
      valueText={activeSurfaceMeta.flareLabel}
      modified={activeSurface !== 'clean'}
      disabled={disabled}
      options={surfacePills}
      value={activeSurface}
      onChange={onSurfaceChange}
      onReset={() => onSurfaceChange('clean')}
    />
  );

  return (
    <aside className="glass-pane relative z-0 flex w-inspector shrink-0 flex-col overflow-hidden">
      <PaneHeader
        title={t('inspector.tab_adjust')}
        trailing={
          <>
            <StudioButton
              disabled={disabled}
              onClick={onCopySettings}
              title={`${t('command.copy_settings_tooltip')} (${kCopy})`}
              aria-label={t('command.copy_settings')}
            >
              <Copy className="h-[13.5px] w-[13.5px]" strokeWidth={1.75} />
            </StudioButton>
            <StudioButton
              disabled={disabled}
              onClick={onPasteSettings}
              title={`${t('command.paste_settings_tooltip')} (${kPaste})`}
              aria-label={t('command.paste_settings')}
            >
              <ClipboardPaste className="h-[13.5px] w-[13.5px]" strokeWidth={1.75} />
            </StudioButton>
            <StudioButton
              disabled={disabled}
              onClick={onResetAll}
              title={`${t('command.reset_all_tooltip')} (${kReset})`}
              aria-label={t('command.reset_all')}
            >
              <RotateCcw className="h-[13.5px] w-[13.5px]" strokeWidth={1.75} />
            </StudioButton>
          </>
        }
      />

      <div className="studio-scroll flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-3 pb-3 pt-1">
        {/* 66 px 极简直方图（完全局部订阅，零父树重渲染） */}
        <HistogramPanel transport={transport} hasPhoto={hasPhoto} themeKey={themeKey} />

        {/* 预设平铺分组（直方图下方、胶片分组上方，可折叠） */}
        <PresetSection
          presets={presets}
          selectedPresetName={selectedPresetName}
          includeExposure={includeExposureInPreset}
          disabled={disabled}
          open={presetsOpen}
          onToggleOpen={() => setPresetsOpen((v) => !v)}
          onSelectPreset={onSelectPreset}
          onOpenSaveDialog={onOpenSavePresetDialog}
          onRequestDeletePreset={onRequestDeletePreset}
          onToggleIncludeExposure={onToggleIncludeExposure}
          onImportPresetFile={onImportPresetFile}
          onExportPresetFile={onExportPresetFile}
          onCopyRecipeLink={onCopyRecipeLink}
        />

        {/* 胶片分组（负片 / 正片 / 黑白负片，可折叠 + 单组复位） */}
        <PanelSection
          title={filmSectionTitle}
          divided
          collapsible
          open={filmOpen}
          onToggle={() => setFilmOpen((v) => !v)}
          trailing={filmModified ? renderSectionResetBtn(onResetFilmSection) : undefined}
        >
          {/* 画幅 6 档两行等宽分段胶囊 */}
          <SwitchRow<EditState['film']['frame']>
            label={t('inspector.frame')}
            tooltip={t('inspector.frame_tooltip')}
            valueText={activeFrameMeta.longEdgeMm}
            modified={activeFrame !== '135'}
            disabled={disabled}
            options={framePills}
            value={activeFrame}
            onChange={onFrameChange}
            onReset={() => onFrameChange('135')}
          />

          {/* 黑白镜头色滤镜 5 档（带 6 px 光学镜片色点 + WRATTEN 编号） */}
          {isBw && (
            <SwitchRow<EditState['film']['bw_filter']>
              label={t('inspector.lens_filter')}
              tooltip={t('inspector.lens_filter_tooltip')}
              valueText={activeBwFilterMeta.wratten ?? t('inspector.lens_none')}
              modified={activeBwFilter !== 'none'}
              disabled={disabled}
              options={bwFilterPills}
              value={activeBwFilter}
              onChange={onBwFilterChange}
              onReset={() => onBwFilterChange('none')}
            />
          )}

          {specs && state && (
            <>
              <ParamControl
                spec={specs.negativeExposure}
                label={isReversal ? t('inspector.reversal_exposure') : t('inspector.negative_exposure')}
                accessibilityLabel={
                  isReversal ? t('inspector.reversal_exposure') : t('inspector.negative_exposure')
                }
                tooltip={t('inspector.reset_hint')}
                value={state.film.exposure}
                baseline={exposureBaseline}
                disabled={disabled}
                action={autoAction}
                onPreview={previewNegExp}
                onCommit={commitNegExp}
              />

              {/* 入片前色温、色调：黑白负片隐藏，原值保留（D-43 第 7 条） */}
              {!isBw && (
                <>
                  <ParamControl
                    spec={specs.wb}
                    label={t('inspector.temperature')}
                    accessibilityLabel={t('inspector.temperature_full')}
                    tooltip={t('inspector.temperature_tooltip')}
                    value={state.film.temperature}
                    baseline={specs.wb.default}
                    disabled={disabled}
                    hints={tempHints}
                    onPreview={previewTemp}
                    onCommit={commitTemp}
                  />
                  <ParamControl
                    spec={specs.wb}
                    label={t('inspector.tint')}
                    accessibilityLabel={t('inspector.tint_full')}
                    tooltip={t('inspector.tint_tooltip')}
                    value={state.film.tint}
                    baseline={specs.wb.default}
                    disabled={disabled}
                    hints={tintHints}
                    onPreview={previewTint}
                    onCommit={commitTint}
                  />
                </>
              )}
              <ParamControl
                spec={specs.halation}
                label={t('inspector.halation')}
                accessibilityLabel={t('inspector.halation_strength')}
                tooltip={t('inspector.halation_tooltip')}
                value={state.film.halation}
                baseline={specs.halation.default}
                disabled={disabled}
                onPreview={previewHalation}
                onCommit={commitHalation}
              />
              <ParamControl
                spec={specs.grain}
                label={t('inspector.grain')}
                accessibilityLabel={t('inspector.grain_strength')}
                tooltip={t('inspector.reset_hint')}
                value={state.film.grain}
                baseline={specs.grain.default}
                disabled={disabled}
                onPreview={previewGrain}
                onCommit={commitGrain}
              />
            </>
          )}
        </PanelSection>

        {/* 影调与色彩（D-43）：黑白负片只留高光、阴影（反差由反差号数承担），其余原值保留 */}
        <PanelSection
          title={t('inspector.tone_section')}
          divided
          collapsible
          open={toneOpen}
          onToggle={() => setToneOpen((v) => !v)}
          trailing={toneModified ? renderSectionResetBtn(onResetToneSection) : undefined}
        >
          {specs && state && (
            <>
              {!isBw && (
                <ParamControl
                  spec={specs.tone}
                  label={t('inspector.contrast')}
                  accessibilityLabel={t('inspector.contrast_full')}
                  tooltip={t('inspector.contrast_tooltip')}
                  value={state.tone.contrast}
                  baseline={specs.tone.default}
                  disabled={disabled}
                  hints={contrastHints}
                  onPreview={previewContrast}
                  onCommit={commitContrast}
                />
              )}
              <ParamControl
                spec={specs.tone}
                label={t('inspector.highlights')}
                accessibilityLabel={t('inspector.highlights_full')}
                tooltip={t('inspector.highlights_tooltip')}
                value={state.tone.highlights}
                baseline={specs.tone.default}
                disabled={disabled}
                hints={highlightsHints}
                onPreview={previewHighlights}
                onCommit={commitHighlights}
              />
              <ParamControl
                spec={specs.tone}
                label={t('inspector.shadows')}
                accessibilityLabel={t('inspector.shadows_full')}
                tooltip={t('inspector.shadows_tooltip')}
                value={state.tone.shadows}
                baseline={specs.tone.default}
                disabled={disabled}
                hints={shadowsHints}
                onPreview={previewShadows}
                onCommit={commitShadows}
              />
              {!isBw && (
                <>
                  <ParamControl
                    spec={specs.tone}
                    label={t('inspector.saturation')}
                    accessibilityLabel={t('inspector.saturation_full')}
                    tooltip={t('inspector.saturation_tooltip')}
                    value={state.tone.saturation}
                    baseline={specs.tone.default}
                    disabled={disabled}
                    hints={saturationHints}
                    onPreview={previewSaturation}
                    onCommit={commitSaturation}
                  />
                  <ParamControl
                    spec={specs.colorDepth}
                    label={t('inspector.color_depth')}
                    accessibilityLabel={t('inspector.color_depth_full')}
                    tooltip={t('inspector.color_depth_tooltip')}
                    value={state.tone.color_depth}
                    baseline={specs.colorDepth.default}
                    disabled={disabled}
                    onPreview={previewColorDepth}
                    onCommit={commitColorDepth}
                  />
                </>
              )}
            </>
          )}
        </PanelSection>

        {/* 相纸 / 印放分组 */}
        {isReversal ? (
          <PanelSection
            title={t('inspector.print')}
            divided
            collapsible
            open={printOpen}
            onToggle={() => setPrintOpen((v) => !v)}
            trailing={
              <GlassBadge className="text-[9.5px]">{t('inspector.direct_scan_badge')}</GlassBadge>
            }
          >
            <div className="instrument-recessed px-2.5 py-2 text-xs leading-[1.45] text-studio-muted">
              {t('inspector.reversal_print_notice')}
            </div>
          </PanelSection>
        ) : isBw ? (
          <PanelSection
            title={t('inspector.print')}
            divided
            collapsible
            open={printOpen}
            onToggle={() => setPrintOpen((v) => !v)}
            trailing={printModified ? renderSectionResetBtn(onResetPrintSection) : undefined}
          >
            {renderSurfaceRow()}
            {specs && state && (
              <>
                <ParamControl
                  spec={specs.printExposure}
                  label={t('inspector.print_exposure')}
                  accessibilityLabel={t('inspector.print_exposure')}
                  tooltip={t('inspector.print_exposure_tooltip')}
                  value={state.print.exposure}
                  baseline={specs.printExposure.default}
                  disabled={disabled}
                  hints={printExpHints}
                  onPreview={previewPrintExp}
                  onCommit={commitPrintExp}
                />
                <ParamControl
                  spec={specs.grade}
                  label={t('inspector.bw_grade')}
                  accessibilityLabel={t('inspector.bw_grade_full')}
                  tooltip={t('inspector.bw_grade_tooltip')}
                  value={state.print.bw_grade}
                  baseline={specs.grade.default}
                  disabled={disabled}
                  hints={gradeHints}
                  onPreview={previewGrade}
                  onCommit={commitGrade}
                />
              </>
            )}
          </PanelSection>
        ) : (
          <PanelSection
            title={t('inspector.print')}
            divided
            collapsible
            open={printOpen}
            onToggle={() => setPrintOpen((v) => !v)}
            trailing={
              isDirectNeg || printModified ? (
                <div className="flex items-center gap-1">
                  {printModified && renderSectionResetBtn(onResetPrintSection)}
                  {isDirectNeg && (
                    <GlassBadge className="text-[9.5px]">{t('inspector.direct_neg_scan')}</GlassBadge>
                  )}
                </div>
              ) : undefined
            }
          >
            {showSurface && renderSurfaceRow()}
            {specs && state && (
              <>
                <ParamControl
                  spec={specs.printExposure}
                  label={t('inspector.print_exposure')}
                  accessibilityLabel={t('inspector.print_exposure')}
                  tooltip={t('inspector.print_exposure_tooltip')}
                  value={state.print.exposure}
                  baseline={specs.printExposure.default}
                  disabled={disabled}
                  hints={printExpHints}
                  onPreview={previewPrintExp}
                  onCommit={commitPrintExp}
                />
                <div className="mt-0.5 flex flex-col gap-2">
                  <span className="text-xs font-medium text-studio-muted">
                    {t('inspector.filtration')}
                  </span>
                  <ParamControl
                    spec={specs.filter}
                    label={t('inspector.cyan')}
                    accessibilityLabel={t('inspector.cyan_filter')}
                    tooltip={t('inspector.reset_hint')}
                    value={state.print.cyan}
                    baseline={specs.filter.default}
                    disabled={disabled}
                    dotClass="bg-studio-filter-cyan"
                    hints={cyanHints}
                    onPreview={previewCyan}
                    onCommit={commitCyan}
                  />
                  <ParamControl
                    spec={specs.filter}
                    label={t('inspector.magenta')}
                    accessibilityLabel={t('inspector.magenta_filter')}
                    tooltip={t('inspector.reset_hint')}
                    value={state.print.magenta}
                    baseline={specs.filter.default}
                    disabled={disabled}
                    dotClass="bg-studio-filter-magenta"
                    hints={magentaHints}
                    onPreview={previewMagenta}
                    onCommit={commitMagenta}
                  />
                  <ParamControl
                    spec={specs.filter}
                    label={t('inspector.yellow')}
                    accessibilityLabel={t('inspector.yellow_filter')}
                    tooltip={t('inspector.reset_hint')}
                    value={state.print.yellow}
                    baseline={specs.filter.default}
                    disabled={disabled}
                    dotClass="bg-studio-filter-yellow"
                    hints={yellowHints}
                    onPreview={previewYellow}
                    onCommit={commitYellow}
                  />
                </div>
              </>
            )}
          </PanelSection>
        )}

        {/* 胶片边框（外扩画布、不裁切原图构图，全介质自由搭配） */}
        <PanelSection
          title={t('inspector.border')}
          collapsible
          open={borderOpen}
          onToggle={() => setBorderOpen((v) => !v)}
          trailing={borderModified ? renderSectionResetBtn(onResetBorderSection) : undefined}
        >
          <SwitchRow<EditState['border']['style']>
            label={t('inspector.border_style')}
            tooltip={t('inspector.border_style_tooltip')}
            valueText={activeBorderStyleMeta.shortLabel(t)}
            modified={activeBorderStyle !== 'none'}
            disabled={disabled}
            options={borderStylePills}
            value={activeBorderStyle}
            rowSplit={4}
            onChange={onBorderStyleChange}
            onReset={() => onBorderStyleChange('none')}
          />

          {specs && state && borderSupportsWidth(activeBorderStyle) && (
            <ParamControl
              spec={specs.borderWidth}
              label={t('inspector.border_width')}
              accessibilityLabel={t('inspector.border_width_full')}
              tooltip={t('inspector.border_width_tooltip')}
              value={state.border.width}
              baseline={specs.borderWidth.default}
              disabled={disabled}
              hints={borderWidthHints}
              onPreview={previewBorderWidth}
              onCommit={commitBorderWidth}
            />
          )}

          {activeBorderStyle === 'paper' && (
            <>
              <SwitchRow<EditState['border']['paper_tone']>
                label={t('inspector.border_paper_tone')}
                tooltip={t('inspector.border_paper_tone_tooltip')}
                valueText={activePaperToneMeta.shortLabel(t)}
                modified={activePaperTone !== 'warm_white'}
                disabled={disabled}
                options={paperBorderTonePills}
                value={activePaperTone}
                onChange={onBorderPaperToneChange}
                onReset={() => onBorderPaperToneChange('warm_white')}
              />
              <SwitchRow<'off' | 'on'>
                label={t('inspector.border_inner_black')}
                tooltip={t('inspector.border_inner_black_tooltip')}
                valueText={
                  activeInnerBlack ? t('inspector.border_on') : t('inspector.border_off')
                }
                modified={!activeInnerBlack}
                disabled={disabled}
                options={innerBlackPills}
                value={activeInnerBlack ? 'on' : 'off'}
                onChange={(v) => onBorderInnerBlackChange(v === 'on')}
                onReset={() => onBorderInnerBlackChange(true)}
              />
            </>
          )}
        </PanelSection>
      </div>
    </aside>
  );
});
