import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { MutableRefObject } from 'react';
import {
  Check,
  ClipboardPaste,
  Copy,
  FlipHorizontal2,
  Lock,
  RectangleHorizontal,
  RectangleVertical,
  RotateCcw,
  RotateCw,
  X,
} from 'lucide-react';
import type {
  AspectPresetId,
  Composition,
  CropInfo,
  EditState,
  ParamSpecs,
  RenderTransport,
  StockGallery,
  ToneCurve,
} from '../../engine/types';
import { useI18n } from '../../i18n';
import {
  BORDER_STYLE_OPTIONS,
  borderSupportsWidth,
  BW_FILTER_OPTIONS,
  DATE_STAMP_MODE_OPTIONS,
  findStockTile,
  getActiveFilmKind,
  isMacPlatform,
  PAPER_BORDER_TONE_OPTIONS,
  PRINT_SURFACE_OPTIONS,
  supportsPrintSurface,
} from '../../utils/format';
import { createDefaultToneCurve, isCurveActiveFor } from '../../utils/toneCurve';
import {
  InstrumentDivider,
  PaneHeader,
  PanelSection,
  PillSwitch,
  StudioButton,
} from '../ui/Glass';
import { BorderStyleGrid } from './BorderStyleGrid';
import { HistogramPanel } from './HistogramPanel';
import { ParamControl } from './ParamControl';
import { ToneCurvePanel } from './ToneCurvePanel';

function SwitchRow<T extends string>({
  label,
  tooltip,
  valueText,
  modified,
  disabled,
  options,
  value,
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
        ariaLabel={label}
        disabled={disabled}
        value={value}
        onChange={onChange}
        options={options}
      />
    </div>
  );
}

export type InspectorTab = 'adjust' | 'curve' | 'print' | 'border';

export type NumericParamPath =
  | 'film.exposure'
  | 'film.temperature'
  | 'film.tint'
  | 'film.halation'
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
  paperLocked = false,
  onUnlockPaper,
  tab: controlledTab,
  onTabChange,
  tabScrollTopsRef: externalScrollTopsRef,
  onPreviewParam,
  onCommitParam,
  onPreviewCurve,
  onCommitCurve,
  onGrainRoughnessChange,
  onGrainSizeChange,
  onBwFilterChange,
  onSurfaceChange,
  onBorderStyleChange,
  onBorderPaperToneChange,
  onBorderInnerBlackChange,
  onVignetteChange,
  onDateStampModeChange,
  dateStampDatePreview,
  dateStampDateTimePreview,
  onCopySettings,
  onPasteSettings,
  onResetAll,
  onResetExposureWbSection,
  onResetToneSection,
  onResetTextureSection,
  onResetCurveSection,
  onResetPrintSection,
  onResetBorderSection,
  onResetDateStampSection,
  cropMode = false,
  photoSize,
  cropDraft,
  cropInfo,
  onCropAspect,
  onCropOrientation,
  onCropRotate,
  onCropToggleMirror,
  onCropStraightenPreview,
  onCropStraightenCommit,
  onCropReset,
  onCropCancel,
  onCropConfirm,
}: {
  transport: RenderTransport | null;
  themeKey: string;
  gallery: StockGallery | null;
  specs: ParamSpecs | null;
  state: EditState | null;
  hasPhoto: boolean;
  paperLocked?: boolean;
  onUnlockPaper?: () => void;
  tab?: InspectorTab;
  onTabChange?: (next: InspectorTab) => void;
  tabScrollTopsRef?: MutableRefObject<Record<InspectorTab, number>>;
  onPreviewParam: (path: NumericParamPath, value: number) => void;
  onCommitParam: (path: NumericParamPath, value: number) => void;
  onPreviewCurve: (curve: ToneCurve) => void;
  onCommitCurve: (curve: ToneCurve) => void;
  onGrainRoughnessChange: (roughness: EditState['grain']['roughness']) => void;
  onGrainSizeChange: (size: EditState['grain']['size']) => void;
  onBwFilterChange: (filter: EditState['film']['bw_filter']) => void;
  onSurfaceChange: (surface: EditState['print']['surface']) => void;
  onBorderStyleChange: (style: EditState['border']['style']) => void;
  onBorderPaperToneChange: (tone: EditState['border']['paper_tone']) => void;
  onBorderInnerBlackChange: (enabled: boolean) => void;
  onVignetteChange: (vignette: EditState['vignette']) => void;
  onDateStampModeChange: (mode: EditState['date_stamp']['mode']) => void;
  dateStampDatePreview?: string | null;
  dateStampDateTimePreview?: string | null;
  onCopySettings: () => void;
  onPasteSettings: () => void;
  onResetAll: () => void;
  onResetExposureWbSection: () => void;
  onResetToneSection: () => void;
  onResetTextureSection: () => void;
  onResetCurveSection: () => void;
  onResetPrintSection: () => void;
  onResetBorderSection: () => void;
  onResetDateStampSection: () => void;
  cropMode?: boolean;
  photoSize?: { width: number; height: number } | null;
  cropDraft?: Composition | null;
  cropInfo?: CropInfo | null;
  onCropAspect?: (preset: AspectPresetId) => void;
  onCropOrientation?: (wantLandscape: boolean) => void;
  onCropRotate?: (clockwise: boolean) => void;
  onCropToggleMirror?: () => void;
  onCropStraightenPreview?: (deg: number) => void;
  onCropStraightenCommit?: (deg: number) => void;
  onCropReset?: () => void;
  onCropCancel?: () => void;
  onCropConfirm?: () => void;
}) {
  const { t } = useI18n();
  const isMac = isMacPlatform();
  const disabled = !hasPhoto || !state || !specs;

  const [internalTab, setInternalTab] = useState<InspectorTab>('adjust');
  const tab = controlledTab ?? internalTab;
  const setTab = useCallback(
    (next: InspectorTab) => {
      if (onTabChange) onTabChange(next);
      else setInternalTab(next);
    },
    [onTabChange],
  );

  const scrollBodyRef = useRef<HTMLDivElement | null>(null);
  const internalScrollTopRef = useRef<Record<InspectorTab, number>>({
    adjust: 0,
    curve: 0,
    print: 0,
    border: 0,
  });
  const tabScrollTopRef = externalScrollTopsRef ?? internalScrollTopRef;

  const filmKind = state ? getActiveFilmKind(gallery, state.film.stock) : 'negative';
  const isReversal = filmKind === 'reversal';
  const isBw = filmKind === 'bw_negative';
  const showSurface = Boolean(state && supportsPrintSurface(gallery, state));

  // 彩色正片不支持印放：若此前在印放页，自动回到调整页（保留原印放值，UX-09）。
  useEffect(() => {
    if (isReversal && tab === 'print') {
      setTab('adjust');
    }
  }, [isReversal, tab, setTab]);

  const activeTab: InspectorTab = isReversal && tab === 'print' ? 'adjust' : tab;

  // 切页或退出裁剪模式后恢复该工作页的滚动位置（内容缩短时浏览器自动夹回有效范围）。
  useLayoutEffect(() => {
    if (cropMode) return;
    const el = scrollBodyRef.current;
    if (el) {
      el.scrollTop = tabScrollTopRef.current[activeTab] ?? 0;
    }
  }, [activeTab, cropMode]);

  const exposureWbModified = Boolean(
    !disabled &&
      state &&
      specs &&
      (Math.abs(state.film.exposure - specs.negativeExposure.default) > 1e-6 ||
        (isBw
          ? state.film.bw_filter !== 'none'
          : Math.abs(state.film.temperature - specs.wb.default) > 1e-6 ||
            Math.abs(state.film.tint - specs.wb.default) > 1e-6)),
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
  const textureModified = Boolean(
    !disabled &&
      state &&
      specs &&
      ((state.vignette ?? 'off') !== 'off' ||
        Math.abs(state.film.halation - specs.halation.default) > 1e-6 ||
        (state.grain?.roughness ?? 'weak') !== 'weak' ||
        (state.grain?.size ?? 'small') !== 'small'),
  );
  const adjustTabModified = exposureWbModified || toneModified || textureModified;
  const curveModified = Boolean(!disabled && state && isCurveActiveFor(state.curve, isBw));
  const defaultCurve = useMemo(() => createDefaultToneCurve(), []);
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
  const borderModified = Boolean(!disabled && state && state.border.style !== 'none');
  const dateStampModified = Boolean(!disabled && state && state.date_stamp?.mode !== 'off');
  const borderTabModified = borderModified || dateStampModified;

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

  const grainRoughnessPills = useMemo(
    () =>
      (['off', 'weak', 'medium', 'strong'] as const).map((value) => {
        const label = t(`inspector.grain_${value}` as const);
        return { value, label, description: label };
      }),
    [t],
  );
  const grainSizePills = useMemo(
    () =>
      (['small', 'medium', 'large'] as const).map((value, i) => {
        const label = t(`inspector.grain_size_${value}` as const);
        return { value, label, description: `${label} · ${['1.0×', '1.4×', '1.9×'][i]}` };
      }),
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

  const grainRoughness: EditState['grain']['roughness'] = state?.grain?.roughness ?? 'weak';
  const grainSize: EditState['grain']['size'] = state?.grain?.size ?? 'small';
  const grainEnabled = grainRoughness !== 'off';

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
  const vignette = state?.vignette ?? 'off';
  const vignettePills = useMemo(
    () => (['off', 'weak', 'medium', 'strong'] as const).map((value, i) => {
      const label = t(`inspector.vignette_${value}` as const);
      return { value, label, description: `${label} · −${['0.00', '0.45', '1.25', '2.20'][i]} EV` };
    }),
    [t],
  );
  const activeDateStampMode: EditState['date_stamp']['mode'] = state?.date_stamp?.mode ?? 'off';
  const activeDateStampModeMeta =
    DATE_STAMP_MODE_OPTIONS.find((m) => m.id === activeDateStampMode) ?? DATE_STAMP_MODE_OPTIONS[0];
  const dateStampModePills = useMemo(
    () =>
      DATE_STAMP_MODE_OPTIONS.map((m) => ({
        value: m.id,
        label: m.shortLabel(t),
        description: m.description(t),
      })),
    [t],
  );
  const hasCaptureTime = Boolean(dateStampDatePreview && dateStampDateTimePreview);
  const dateStampPreviewText = hasCaptureTime
    ? activeDateStampMode === 'date_time'
      ? dateStampDateTimePreview!
      : dateStampDatePreview!
    : activeDateStampMode === 'date_time'
      ? '12 13 16:28'
      : "'26 12 13";
  const dateStampActive = !disabled && activeDateStampMode !== 'off' && hasCaptureTime;

  const exposureSectionTitle = isBw
    ? t('inspector.exposure_section')
    : t('inspector.exposure_wb_section');
  const toneSectionTitle = isBw ? t('inspector.bw_tone_section') : t('inspector.tone_section');

  const tabItems = useMemo(
    () =>
      [
        { id: 'adjust' as const, label: t('inspector.page_adjust'), modified: adjustTabModified },
        { id: 'curve' as const, label: t('inspector.page_curve'), modified: curveModified },
        { id: 'print' as const, label: t('inspector.page_print'), modified: printModified },
        { id: 'border' as const, label: t('inspector.page_border'), modified: borderTabModified },
      ] as const,
    [t, adjustTabModified, curveModified, printModified, borderTabModified],
  );

  const reversalPrintTip = `${t('inspector.direct_scan_badge')} — ${t('inspector.reversal_print_notice')}`;
  const showFixedHistogram = activeTab === 'adjust' || activeTab === 'print';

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

  const straightenHints = useMemo(
    () => [t('crop.straighten_left'), t('crop.straighten_right')] as const,
    [t],
  );

  const previewStraighten = useCallback(
    (v: number) => onCropStraightenPreview?.(v),
    [onCropStraightenPreview],
  );
  const commitStraighten = useCallback(
    (v: number) => onCropStraightenCommit?.(v),
    [onCropStraightenCommit],
  );

  // 裁剪模式下右侧面板切为精密「裁剪与构图」仪器面板（1:1 对齐桌面端 Editor::render_crop_inspector_pane）
  if (cropMode && cropDraft && cropInfo && specs && photoSize) {
    const canReset = !cropInfo.isDefault;
    const presetItems: { id: AspectPresetId; label: string; mono: boolean }[] = [
      { id: 'free', label: t('crop.aspect_free'), mono: false },
      { id: 'original', label: t('crop.aspect_original'), mono: false },
      { id: '1:1', label: '1:1', mono: true },
      { id: '3:2', label: '3:2', mono: true },
      { id: '4:3', label: '4:3', mono: true },
      { id: '4:5', label: '4:5', mono: true },
      { id: '16:9', label: '16:9', mono: true },
      { id: '65:24', label: '65:24', mono: true },
    ];

    return (
      <aside className="instrument-panel relative z-0 flex w-inspector shrink-0 flex-col overflow-hidden">
        <PaneHeader
          title={t('crop.panel_title')}
          trailing={
            <StudioButton
              onClick={onCropCancel}
              title={t('crop.cancel_tooltip')}
              aria-label={t('crop.cancel')}
            >
              <X className="h-[13.5px] w-[13.5px]" strokeWidth={1.75} />
            </StudioButton>
          }
        />

        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-3 pt-2 pb-3">
          {/* 有效像素尺寸仪器铭牌 */}
          <div className="instrument-recessed flex items-center justify-between px-2.5 py-1.5">
            <span className="text-xs text-studio-muted">{t('crop.output_size')}</span>
            <div className="font-mono-nums flex items-center gap-1 text-[11px]">
              <span className="text-studio-muted">
                {photoSize.width}×{photoSize.height}
              </span>
              <span className="text-studio-tertiary">→</span>
              <span
                className={`font-semibold ${
                  canReset ? 'text-studio-accent-red' : 'text-studio-fg'
                }`}
              >
                {cropInfo.effectiveWidth}×{cropInfo.effectiveHeight}
              </span>
            </div>
          </div>

          {/* 比例选择：2×4 机械键帽 + 横竖方向切换分段槽 */}
          <PanelSection title={t('crop.aspect_section')}>
            <div className="grid grid-cols-2 gap-1.5">
              {presetItems.map((item) => {
                const selected = cropInfo.activePreset === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => onCropAspect?.(item.id)}
                    className={`inline-flex h-[26px] items-center justify-center gap-1.5 px-2 text-xs transition-colors cursor-pointer ${
                      item.mono ? 'font-mono-nums' : ''
                    } ${
                      selected
                        ? 'instrument-keycap-active !rounded-control font-semibold text-studio-fg'
                        : 'instrument-keycap text-studio-muted hover:text-studio-fg'
                    }`}
                  >
                    {selected && (
                      <span className="h-1 w-1 shrink-0 rounded-full bg-studio-accent-red" />
                    )}
                    <span>{item.label}</span>
                  </button>
                );
              })}
            </div>

            <div
              className={`instrument-recessed flex w-full gap-[2px] p-[2px] ${
                cropInfo.canFlipOrientation ? '' : 'opacity-45'
              }`}
            >
              <button
                type="button"
                disabled={!cropInfo.canFlipOrientation}
                onClick={() => onCropOrientation?.(true)}
                title={t('crop.orientation_tooltip')}
                className={`inline-flex h-[24px] flex-1 items-center justify-center gap-1 rounded-segment border text-xs transition-colors ${
                  cropInfo.canFlipOrientation ? 'cursor-pointer' : 'cursor-default'
                } ${
                  cropInfo.isLandscape
                    ? 'instrument-keycap-active font-semibold text-studio-fg'
                    : 'border-transparent text-studio-muted hover:text-studio-fg'
                }`}
              >
                <RectangleHorizontal className="h-3.5 w-3.5" strokeWidth={1.75} />
                <span>{t('crop.orientation_landscape')}</span>
              </button>
              <button
                type="button"
                disabled={!cropInfo.canFlipOrientation}
                onClick={() => onCropOrientation?.(false)}
                title={t('crop.orientation_tooltip')}
                className={`inline-flex h-[24px] flex-1 items-center justify-center gap-1 rounded-segment border text-xs transition-colors ${
                  cropInfo.canFlipOrientation ? 'cursor-pointer' : 'cursor-default'
                } ${
                  cropInfo.isPortrait
                    ? 'instrument-keycap-active font-semibold text-studio-fg'
                    : 'border-transparent text-studio-muted hover:text-studio-fg'
                }`}
              >
                <RectangleVertical className="h-3.5 w-3.5" strokeWidth={1.75} />
                <span>{t('crop.orientation_portrait')}</span>
              </button>
            </div>
          </PanelSection>

          {/* 旋转与水平镜像 */}
          <PanelSection title={t('crop.transform_section')} divided>
            <div className="flex gap-1.5">
              <button
                type="button"
                onClick={() => onCropRotate?.(false)}
                title={t('crop.rotate_ccw')}
                aria-label={t('crop.rotate_ccw')}
                className="instrument-keycap inline-flex h-[28px] flex-1 items-center justify-center text-studio-fg cursor-pointer"
              >
                <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.75} />
              </button>
              <button
                type="button"
                onClick={() => onCropRotate?.(true)}
                title={t('crop.rotate_cw')}
                aria-label={t('crop.rotate_cw')}
                className="instrument-keycap inline-flex h-[28px] flex-1 items-center justify-center text-studio-fg cursor-pointer"
              >
                <RotateCw className="h-3.5 w-3.5" strokeWidth={1.75} />
              </button>
              <button
                type="button"
                onClick={() => onCropToggleMirror?.()}
                title={t('crop.mirror_x')}
                aria-label={t('crop.mirror_x')}
                aria-pressed={cropDraft.mirror_x}
                className={`inline-flex h-[28px] flex-1 items-center justify-center gap-1 text-studio-fg cursor-pointer ${
                  cropDraft.mirror_x
                    ? 'instrument-keycap-active !rounded-control'
                    : 'instrument-keycap'
                }`}
              >
                <FlipHorizontal2 className="h-3.5 w-3.5" strokeWidth={1.75} />
                {cropDraft.mirror_x && (
                  <span className="h-1 w-1 rounded-full bg-studio-accent-red" />
                )}
              </button>
            </div>
          </PanelSection>

          {/* 水平校正（±45°，复用精密机械推子滑块） */}
          <PanelSection title={t('crop.straighten_section')} divided>
            <ParamControl
              spec={specs.straighten}
              label={t('crop.straighten_label')}
              accessibilityLabel={t('crop.straighten_section')}
              tooltip={t('crop.straighten_tooltip')}
              value={cropDraft.straighten_degrees}
              baseline={specs.straighten.default}
              disabled={false}
              hints={straightenHints}
              onPreview={previewStraighten}
              onCommit={commitStraighten}
            />
          </PanelSection>
        </div>

        {/* 底部固定操作栏：复位构图 + 取消 + 全屏唯一高对比实心确认键 */}
        <div className="shrink-0">
          <InstrumentDivider />
          <div className="flex flex-col gap-2 px-3 py-2.5">
            <StudioButton
              variant="outline"
              disabled={!canReset}
              onClick={onCropReset}
              title={t('crop.reset_tooltip')}
              className="h-[28px] w-full justify-center text-xs"
            >
              <RotateCcw className="h-3.5 w-3.5" strokeWidth={1.75} />
              <span>{t('crop.reset')}</span>
            </StudioButton>
            <div className="flex gap-2">
              <StudioButton
                variant="outline"
                onClick={onCropCancel}
                title={t('crop.cancel_tooltip')}
                className="h-[28px] flex-1 justify-center text-xs"
              >
                <span>{t('crop.cancel')}</span>
              </StudioButton>
              <StudioButton
                variant="primary"
                onClick={onCropConfirm}
                title={t('crop.confirm_tooltip')}
                className="h-[28px] flex-1 justify-center text-xs"
              >
                <Check className="h-3.5 w-3.5" strokeWidth={2} />
                <span>{t('crop.confirm')}</span>
              </StudioButton>
            </div>
          </div>
        </div>
      </aside>
    );
  }

  return (
    <aside className="instrument-panel relative z-0 flex w-inspector shrink-0 flex-col overflow-hidden">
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

      {/* 固定四工作页标尺栏（调整 / 曲线 / 印放 / 边框）：非当前页存在修改时点亮 4 px 正红微点 */}
      <div className="flex w-full shrink-0 flex-col">
        <div role="tablist" aria-label={t('inspector.tab_adjust')} className="flex h-[28px] w-full items-stretch px-1.5">
          {tabItems.map((item) => {
            const selected = activeTab === item.id;
            const tabDisabled = isReversal && item.id === 'print';
            const showModDot = !selected && !tabDisabled && item.modified;
            const title = tabDisabled
              ? reversalPrintTip
              : showModDot
                ? t('inspector.tab_modified_tooltip')
                : undefined;
            return (
              <button
                key={item.id}
                type="button"
                role="tab"
                aria-selected={selected}
                aria-disabled={tabDisabled}
                disabled={tabDisabled}
                title={title}
                onClick={() => {
                  if (!tabDisabled && tab !== item.id) {
                    setTab(item.id);
                  }
                }}
                className={`relative flex min-w-0 flex-1 items-center justify-center px-0.5 text-[11px] transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring ${
                  tabDisabled
                    ? 'cursor-default text-studio-tertiary opacity-42'
                    : selected
                      ? 'cursor-pointer font-semibold text-studio-fg'
                      : showModDot
                        ? 'cursor-pointer font-medium text-studio-fg'
                        : 'cursor-pointer font-medium text-studio-muted hover:text-studio-fg'
                }`}
              >
                <span className="inline-flex max-w-full min-w-0 items-center justify-center gap-1">
                  <span className="truncate">{item.label}</span>
                  {showModDot && (
                    <span className="h-1 w-1 shrink-0 rounded-full bg-studio-accent-red" />
                  )}
                </span>
                {selected && (
                  <span
                    aria-hidden="true"
                    className="pointer-events-none absolute bottom-0 left-1.5 right-1.5 h-[2px] rounded-t-[1px] bg-studio-accent-red"
                  />
                )}
              </button>
            );
          })}
        </div>
        <InstrumentDivider />
      </div>

      {/* 调整与印放页顶部固定 66 px 实时直方图（滚动下方参数时常驻可见） */}
      {showFixedHistogram && (
        <div className="flex w-full shrink-0 flex-col">
          <div className="px-3 py-1.5">
            <HistogramPanel transport={transport} hasPhoto={hasPhoto} themeKey={themeKey} />
          </div>
          <InstrumentDivider />
        </div>
      )}

      {/* 当前工作页独立滚动区 */}
      <div
        ref={scrollBodyRef}
        onScroll={(e) => {
          tabScrollTopRef.current[activeTab] = e.currentTarget.scrollTop;
        }}
        className={`studio-scroll flex min-h-0 flex-1 flex-col overflow-y-auto px-3 pb-2.5 pt-2 ${
          activeTab === 'adjust' ? 'gap-2' : 'gap-3'
        }`}
      >
        {activeTab === 'adjust' && (
          <>
            {/* 1. 曝光与白平衡（黑白负片为曝光与滤镜） */}
            <PanelSection
              title={exposureSectionTitle}
              compact
              trailing={
                exposureWbModified ? renderSectionResetBtn(onResetExposureWbSection) : undefined
              }
            >
              {specs && state && (
                <ParamControl
                  spec={specs.negativeExposure}
                  layout="full"
                  label={
                    isReversal ? t('inspector.reversal_exposure') : t('inspector.negative_exposure')
                  }
                  accessibilityLabel={
                    isReversal ? t('inspector.reversal_exposure') : t('inspector.negative_exposure')
                  }
                  tooltip={t('inspector.reset_hint')}
                  value={state.film.exposure}
                  baseline={specs.negativeExposure.default}
                  disabled={disabled}
                  onPreview={previewNegExp}
                  onCommit={commitNegExp}
                />
              )}

              {isBw ? (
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
              ) : (
                specs &&
                state && (
                  <>
                    <ParamControl
                      spec={specs.wb}
                      layout="inline"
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
                      layout="inline"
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
                )
              )}
            </PanelSection>

            {/* 2. 影调与色彩（黑白负片仅保留高光与阴影，反差由印放页号数承担） */}
            <PanelSection
              title={toneSectionTitle}
              divided
              compact
              trailing={toneModified ? renderSectionResetBtn(onResetToneSection) : undefined}
            >
              {specs && state && (
                <>
                  {!isBw && (
                    <ParamControl
                      spec={specs.tone}
                      layout="inline"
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
                    layout="inline"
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
                    layout="inline"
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
                        layout="inline"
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
                        layout="inline"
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

            {/* 3. 胶片质感（光晕、双尺度颗粒、暗角，直接常驻展开） */}
            <PanelSection
              title={t('inspector.film_texture_section')}
              divided
              compact
              trailing={textureModified ? renderSectionResetBtn(onResetTextureSection) : undefined}
            >
              {specs && state && (
                <>
                  <ParamControl
                    spec={specs.halation}
                    layout="inline"
                    label={t('inspector.halation')}
                    accessibilityLabel={t('inspector.halation_strength')}
                    tooltip={t('inspector.halation_tooltip')}
                    value={state.film.halation}
                    baseline={specs.halation.default}
                    disabled={disabled}
                    onPreview={previewHalation}
                    onCommit={commitHalation}
                  />
                  <SwitchRow<EditState['grain']['roughness']>
                    label={t('inspector.grain')}
                    tooltip={t('inspector.grain_tooltip')}
                    valueText={t(`inspector.grain_${grainRoughness}` as const)}
                    modified={grainRoughness !== 'weak'}
                    disabled={disabled}
                    options={grainRoughnessPills}
                    value={grainRoughness}
                    onChange={onGrainRoughnessChange}
                    onReset={() => onGrainRoughnessChange('weak')}
                  />
                  {grainEnabled && (
                    <SwitchRow<EditState['grain']['size']>
                      label={t('inspector.grain_size')}
                      tooltip={t('inspector.grain_size_tooltip')}
                      valueText={t(`inspector.grain_size_${grainSize}` as const)}
                      modified={grainSize !== 'small'}
                      disabled={disabled}
                      options={grainSizePills}
                      value={grainSize}
                      onChange={onGrainSizeChange}
                      onReset={() => onGrainSizeChange('small')}
                    />
                  )}
                  <SwitchRow<EditState['vignette']>
                    label={t('inspector.vignette')}
                    tooltip={t('inspector.vignette_hint')}
                    valueText={t(`inspector.vignette_${vignette}` as const)}
                    modified={vignette !== 'off'}
                    disabled={disabled}
                    options={vignettePills}
                    value={vignette}
                    onChange={onVignetteChange}
                    onReset={() => onVignetteChange('off')}
                  />
                </>
              )}
            </PanelSection>
          </>
        )}

        {activeTab === 'curve' && (
          <PanelSection
            title={t('inspector.curve_section')}
            trailing={
              curveModified ? (
                <StudioButton
                  onClick={onResetCurveSection}
                  title={t('curve.reset_all_tooltip')}
                  aria-label={t('curve.reset_all_tooltip')}
                  className="h-[20px] px-1"
                >
                  <RotateCcw className="h-[11px] w-[11px]" strokeWidth={1.75} />
                </StudioButton>
              ) : undefined
            }
          >
            <ToneCurvePanel
              transport={transport}
              themeKey={themeKey}
              curve={state?.curve ?? defaultCurve}
              isBw={isBw}
              disabled={disabled}
              onPreviewCurve={onPreviewCurve}
              onCommitCurve={onCommitCurve}
            />
          </PanelSection>
        )}

        {activeTab === 'print' && !isReversal && (() => {
          const activeMediumInfo = (() => {
            if (!state) return { name: '—', badge: 'RA-4' };
            if (isBw) {
              const tile = findStockTile(gallery, state.print.bw_paper);
              return { name: tile?.name ?? state.print.bw_paper, badge: 'B&W' };
            }
            if (state.print.paper === 'direct-scan-standard') {
              return { name: t('inspector.direct_neg_scan_standard_full'), badge: 'SCAN' };
            }
            if (state.print.paper === 'direct-scan-soft') {
              return { name: t('inspector.direct_neg_scan_soft_full'), badge: 'SCAN' };
            }
            const tile = findStockTile(gallery, state.print.paper);
            const name = tile?.name ?? state.print.paper;
            const badge = showSurface ? 'RA-4' : 'CINE';
            return { name, badge };
          })();

          const mediumPlate = (
            <div
              className={`instrument-recessed flex w-full flex-col gap-1 px-2.5 py-1.5 ${
                disabled ? 'opacity-50' : ''
              }`}
            >
              <div className="flex w-full items-center justify-between gap-1.5">
                <span className="text-[10px] font-medium text-studio-tertiary">
                  {t('inspector.active_medium_label')}
                </span>
                <div className="flex items-center gap-1">
                  {!isBw && !disabled && (
                    paperLocked && onUnlockPaper ? (
                      <button
                        type="button"
                        onClick={onUnlockPaper}
                        title={t('inspector.paper_locked_tooltip')}
                        aria-label={t('inspector.paper_locked_tooltip')}
                        className="instrument-keycap inline-flex items-center gap-1 rounded-segment px-1.5 py-[1px] text-[9.5px] font-medium text-studio-fg transition-colors cursor-pointer hover:border-studio-border-active"
                      >
                        <Lock className="h-[9.5px] w-[9.5px] text-studio-accent-red" strokeWidth={2} />
                        <span>{t('inspector.paper_locked_tag')}</span>
                      </button>
                    ) : (
                      <span className="text-[9.5px] text-studio-tertiary">
                        {t('inspector.paper_auto_tag')}
                      </span>
                    )
                  )}
                  <span className="instrument-badge font-mono-nums px-1.5 py-[0.5px] text-[9px] font-medium text-studio-muted">
                    {activeMediumInfo.badge}
                  </span>
                </div>
              </div>
              <span className="w-full truncate text-xs font-semibold text-studio-fg">
                {activeMediumInfo.name}
              </span>
            </div>
          );

          return isBw ? (
            <PanelSection
              title={t('inspector.print')}
              trailing={printModified ? renderSectionResetBtn(onResetPrintSection) : undefined}
            >
              {mediumPlate}
              {renderSurfaceRow()}
              {specs && state && (
                <>
                  <ParamControl
                    spec={specs.printExposure}
                    layout="full"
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
                  <InstrumentDivider />
                  <ParamControl
                    spec={specs.grade}
                    layout="inline"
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
              trailing={printModified ? renderSectionResetBtn(onResetPrintSection) : undefined}
            >
              {mediumPlate}
              {showSurface && renderSurfaceRow()}
              {specs && state && (
                <>
                  <ParamControl
                    spec={specs.printExposure}
                    layout="full"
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
                  <InstrumentDivider />
                  <div className="flex flex-col gap-1.5">
                    <span className="text-xs font-medium text-studio-muted">
                      {t('inspector.filtration')}
                    </span>
                    <ParamControl
                      spec={specs.filter}
                      layout="inline"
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
                      layout="inline"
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
                      layout="inline"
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
          );
        })()}

        {activeTab === 'border' && (
          <PanelSection
            title={t('inspector.border')}
            trailing={borderModified ? renderSectionResetBtn(onResetBorderSection) : undefined}
          >
            <div className="flex flex-col gap-1.5">
              <div className="flex items-center justify-between gap-2">
                <div
                  title={t('inspector.border_style_tooltip')}
                  onDoubleClick={(e) => {
                    e.preventDefault();
                    if (!disabled && activeBorderStyle !== 'none') onBorderStyleChange('none');
                  }}
                  className="flex min-w-0 items-center gap-1.5"
                >
                  <span
                    className={`truncate text-xs font-medium ${
                      disabled ? 'text-studio-tertiary' : 'text-studio-fg'
                    }`}
                  >
                    {t('inspector.border_style')}
                  </span>
                  {activeBorderStyle !== 'none' && !disabled && (
                    <span className="h-1 w-1 shrink-0 rounded-full bg-studio-accent-red" />
                  )}
                </div>
                <span
                  className={`shrink-0 text-[11px] ${
                    activeBorderStyle !== 'none' && !disabled
                      ? 'font-medium text-studio-accent-red'
                      : 'text-studio-muted'
                  }`}
                >
                  {activeBorderStyleMeta.shortLabel(t)}
                </span>
              </div>
              <BorderStyleGrid
                value={activeBorderStyle}
                isDark={themeKey === 'dark'}
                disabled={disabled}
                onChange={onBorderStyleChange}
              />
            </div>

            {(borderSupportsWidth(activeBorderStyle) || activeBorderStyle === 'paper') && (
              <InstrumentDivider />
            )}

            {specs && state && borderSupportsWidth(activeBorderStyle) && (
              <ParamControl
                spec={specs.borderWidth}
                layout="inline"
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
        )}

        {activeTab === 'border' && (
          <PanelSection
            title={t('inspector.date_stamp')}
            trailing={
              dateStampModified ? renderSectionResetBtn(onResetDateStampSection) : undefined
            }
          >
            <SwitchRow<EditState['date_stamp']['mode']>
              label={t('inspector.date_stamp_mode')}
              tooltip={t('inspector.date_stamp_mode_tooltip')}
              valueText={activeDateStampModeMeta.shortLabel(t)}
              modified={activeDateStampMode !== 'off'}
              disabled={disabled}
              options={dateStampModePills}
              value={activeDateStampMode}
              onChange={onDateStampModeChange}
              onReset={() => onDateStampModeChange('off')}
            />
            <div
              className={`flex h-[34px] w-full items-center justify-between gap-2 rounded-control border bg-studio-bezel px-2.5 ${
                dateStampActive ? 'border-studio-border-active' : 'border-studio-border'
              } ${disabled ? 'opacity-50' : ''}`}
            >
              <span className="text-[10.5px] text-studio-hud-fg/60">
                {t('inspector.date_stamp_preview')}
              </span>
              <span
                className={`font-mono-nums text-[13px] font-semibold tracking-[0.04em] ${
                  dateStampActive ? 'text-studio-lens-orange' : 'text-studio-hud-fg/40'
                }`}
              >
                {dateStampPreviewText}
              </span>
            </div>
            {!disabled && !hasCaptureTime && (
              <div className="rounded-control border border-studio-notice-border bg-studio-notice-bg px-2 py-1.5 text-[11px] leading-[1.35] text-studio-notice-fg">
                {t('inspector.date_stamp_missing_time')}
              </div>
            )}
          </PanelSection>
        )}
      </div>
    </aside>
  );
});
