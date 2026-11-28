import { useEffect, useRef, useState } from 'react';
import {
  FileImage,
  Globe,
  Loader2,
  Monitor,
  Moon,
  PanelBottomClose,
  PanelBottomOpen,
  PanelLeftClose,
  PanelLeftOpen,
  PanelRightClose,
  PanelRightOpen,
  Redo2,
  Share,
  SlidersHorizontal,
  Sun,
  Undo2,
} from 'lucide-react';
import type { ExportFormat } from '../../engine/types';
import { useI18n } from '../../i18n';
import type { AppearanceMode, StageMatTone, StudioSettings } from '../../state/settings';
import { MAX_GLASS_TRANSPARENCY } from '../../state/settings';
import { isMacPlatform } from '../../utils/format';
import { BrandIcon } from '../ui/BrandIcon';
import { PillSwitch, StudioButton, StudioSlider } from '../ui/Glass';

export function TitleBar({
  sidebarOpen,
  filmstripOpen,
  inspectorOpen,
  onToggleSidebar,
  onToggleFilmstrip,
  onToggleInspector,
  onOpenFileClick,
  isOpening,
  hasPhoto,
  canExport,
  canUndo,
  canRedo,
  onUndo,
  onRedo,
  isExporting,
  displaySpaceLabel,
  onQuickExport,
  settings,
  onUpdateSettings,
}: {
  sidebarOpen: boolean;
  filmstripOpen: boolean;
  inspectorOpen: boolean;
  onToggleSidebar: () => void;
  onToggleFilmstrip: () => void;
  onToggleInspector: () => void;
  onOpenFileClick: () => void;
  isOpening: boolean;
  hasPhoto: boolean;
  canExport: boolean;
  canUndo: boolean;
  canRedo: boolean;
  onUndo: () => void;
  onRedo: () => void;
  isExporting: boolean;
  displaySpaceLabel: string;
  onQuickExport: (format: ExportFormat) => void;
  settings: StudioSettings;
  onUpdateSettings: (patch: Partial<StudioSettings>) => void;
}) {
  const { locale, setLocale, t } = useI18n();
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [exportMenuOpen, setExportMenuOpen] = useState(false);
  const settingsRef = useRef<HTMLDivElement | null>(null);
  const exportRef = useRef<HTMLDivElement | null>(null);
  const isMac = isMacPlatform();

  useEffect(() => {
    if (!settingsOpen && !exportMenuOpen) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (settingsOpen && settingsRef.current && !settingsRef.current.contains(target)) {
        setSettingsOpen(false);
      }
      if (exportMenuOpen && exportRef.current && !exportRef.current.contains(target)) {
        setExportMenuOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setSettingsOpen(false);
        setExportMenuOpen(false);
      }
    };
    window.addEventListener('mousedown', onDown);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('mousedown', onDown);
      window.removeEventListener('keydown', onKey);
    };
  }, [settingsOpen, exportMenuOpen]);

  const kSidebar = isMac ? '⌘B' : 'Ctrl+B';
  const kFilmstrip = isMac ? '⌘⇧B' : 'Ctrl+Shift+B';
  const kInspector = isMac ? '⌥⌘B' : 'Ctrl+Alt+B';
  const kOpen = isMac ? '⌘O' : 'Ctrl+O';
  const kUndo = isMac ? '⌘Z' : 'Ctrl+Z';
  const kRedo = isMac ? '⇧⌘Z' : 'Ctrl+Y';

  const glassPct = Math.round(settings.glassTransparency * 100);

  return (
    <header className="relative z-20 flex h-titlebar w-full shrink-0 items-center justify-between gap-2.5 px-2.5">
      {/* 左区：三枚面板折叠按钮 + Spektrum 18 px 徽标与字标 */}
      <div className="flex shrink-0 items-center gap-1.5">
        <div className="flex items-center gap-0.5">
          <StudioButton
            onClick={onToggleSidebar}
            title={`${t('command.toggle_sidebar')} (${kSidebar})`}
            aria-label={t('command.toggle_sidebar')}
            aria-pressed={sidebarOpen}
          >
            {sidebarOpen ? (
              <PanelLeftClose className="h-[15px] w-[15px]" strokeWidth={1.75} />
            ) : (
              <PanelLeftOpen className="h-[15px] w-[15px]" strokeWidth={1.75} />
            )}
          </StudioButton>
          <StudioButton
            onClick={onToggleFilmstrip}
            title={`${t('command.toggle_filmstrip')} (${kFilmstrip})`}
            aria-label={t('command.toggle_filmstrip')}
            aria-pressed={filmstripOpen}
          >
            {filmstripOpen ? (
              <PanelBottomClose className="h-[15px] w-[15px]" strokeWidth={1.75} />
            ) : (
              <PanelBottomOpen className="h-[15px] w-[15px]" strokeWidth={1.75} />
            )}
          </StudioButton>
          <StudioButton
            onClick={onToggleInspector}
            title={`${t('command.toggle_inspector')} (${kInspector})`}
            aria-label={t('command.toggle_inspector')}
            aria-pressed={inspectorOpen}
          >
            {inspectorOpen ? (
              <PanelRightClose className="h-[15px] w-[15px]" strokeWidth={1.75} />
            ) : (
              <PanelRightOpen className="h-[15px] w-[15px]" strokeWidth={1.75} />
            )}
          </StudioButton>
        </div>

        <div className="ml-1 flex items-center gap-1.5">
          <BrandIcon size={18} className="rounded-[4.5px]" />
          <span className="text-xs font-semibold tracking-[-0.01em] text-studio-fg">Spektrum</span>
        </div>
      </div>

      {/* 右区：打开文件… · 撤销/重做 · 外观与语言 · 描边导出… */}
      <div className="flex shrink-0 items-center gap-1">
        <StudioButton
          onClick={onOpenFileClick}
          title={`${t('command.open_tooltip')} (${kOpen})`}
          className="px-2 text-studio-fg"
        >
          {isOpening ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" strokeWidth={1.75} />
          ) : (
            <FileImage className="h-3.5 w-3.5" strokeWidth={1.75} />
          )}
          <span>{t('command.open')}</span>
        </StudioButton>

        <div className="mx-0.5 h-3.5 w-px bg-studio-divider" />

        <StudioButton
          onClick={onUndo}
          disabled={!canUndo}
          title={`${t('command.undo')} (${kUndo})`}
          aria-label={t('command.undo')}
        >
          <Undo2 className="h-[14px] w-[14px]" strokeWidth={1.75} />
        </StudioButton>
        <StudioButton
          onClick={onRedo}
          disabled={!canRedo}
          title={`${t('command.redo')} (${kRedo})`}
          aria-label={t('command.redo')}
        >
          <Redo2 className="h-[14px] w-[14px]" strokeWidth={1.75} />
        </StudioButton>

        <div className="mx-0.5 h-3.5 w-px bg-studio-divider" />

        {/* 外观与语言轻量设置入口 */}
        <div ref={settingsRef} className="relative">
          <StudioButton
            active={settingsOpen}
            onClick={() => {
              setSettingsOpen((v) => !v);
              setExportMenuOpen(false);
            }}
            title={t('web.appearance_and_language_tooltip')}
            aria-label={t('web.appearance_and_language')}
            aria-expanded={settingsOpen}
          >
            <SlidersHorizontal className="h-[14px] w-[14px]" strokeWidth={1.75} />
          </StudioButton>

          {settingsOpen && (
            <div className="glass-popover absolute right-0 top-[calc(100%+6px)] z-50 w-[292px] p-3.5">
              <div className="mb-3 flex items-center justify-between">
                <span className="text-xs font-semibold text-studio-fg">
                  {t('web.appearance_and_language')}
                </span>
                <span className="glass-badge px-1.5 py-0.5 text-[10px] text-studio-muted">
                  {t('web.privacy_local_badge')}
                </span>
              </div>

              <div className="flex flex-col gap-3">
                {/* 外观模式 */}
                <div className="flex flex-col gap-1.5">
                  <div className="flex items-center justify-between text-[11px] text-studio-muted">
                    <span className="flex items-center gap-1 font-medium text-studio-fg">
                      {settings.appearance === 'light' ? (
                        <Sun className="h-3 w-3 text-studio-muted" />
                      ) : settings.appearance === 'dark' ? (
                        <Moon className="h-3 w-3 text-studio-muted" />
                      ) : (
                        <Monitor className="h-3 w-3 text-studio-muted" />
                      )}
                      {t('settings.theme_mode')}
                    </span>
                  </div>
                  <PillSwitch<AppearanceMode>
                    stretch
                    ariaLabel={t('settings.theme_mode')}
                    value={settings.appearance}
                    onChange={(appearance) => onUpdateSettings({ appearance })}
                    options={[
                      {
                        value: 'dark',
                        label: t('settings.theme_dark'),
                        description: t('settings.theme_dark'),
                      },
                      {
                        value: 'light',
                        label: t('settings.theme_light'),
                        description: t('settings.theme_light'),
                      },
                      {
                        value: 'system',
                        label: t('settings.theme_system'),
                        description: t('settings.theme_system'),
                      },
                    ]}
                  />
                </div>

                {/* 毛玻璃通透度 */}
                <div className="flex flex-col gap-1 border-t border-studio-divider pt-2.5">
                  <div className="flex items-center justify-between text-[11px]">
                    <span className="font-medium text-studio-fg">
                      {t('settings.glass_transparency')}
                    </span>
                    <span className="font-mono-nums text-studio-muted">{glassPct}%</span>
                  </div>
                  <StudioSlider
                    min={0}
                    max={MAX_GLASS_TRANSPARENCY}
                    step={0.01}
                    value={settings.glassTransparency}
                    ariaLabel={t('settings.glass_transparency')}
                    onPreview={(v) => onUpdateSettings({ glassTransparency: v })}
                    onCommit={(v) => onUpdateSettings({ glassTransparency: v })}
                    onReset={() => onUpdateSettings({ glassTransparency: 0.48 })}
                  />
                  <div className="flex items-center gap-1">
                    {[
                      { label: t('settings.glass_preset_solid'), v: 0 },
                      { label: t('settings.glass_preset_standard'), v: 0.48 },
                      { label: t('settings.glass_preset_airy'), v: 0.72 },
                    ].map((preset) => (
                      <button
                        key={preset.v}
                        type="button"
                        onClick={() => onUpdateSettings({ glassTransparency: preset.v })}
                        className="flex-1 rounded-badge bg-studio-control px-1.5 py-0.5 text-[10px] text-studio-muted transition-colors hover:bg-studio-hover hover:text-studio-fg cursor-pointer"
                      >
                        {preset.label}
                      </button>
                    ))}
                  </div>
                </div>

                {/* 照片衬底明暗 */}
                <div className="flex flex-col gap-1.5 border-t border-studio-divider pt-2.5">
                  <span className="text-[11px] font-medium text-studio-fg">
                    {t('settings.stage_mat')}
                  </span>
                  <div className="grid grid-cols-2 gap-1">
                    {(
                      [
                        ['neutral-gray', 'settings.stage_mat_gray'],
                        ['dark-charcoal', 'settings.stage_mat_charcoal'],
                        ['deep-black', 'settings.stage_mat_black'],
                        ['follow-theme', 'settings.stage_mat_follow'],
                      ] as const
                    ).map(([tone, key]) => {
                      const active = settings.stageMat === tone;
                      return (
                        <button
                          key={tone}
                          type="button"
                          onClick={() => onUpdateSettings({ stageMat: tone as StageMatTone })}
                          className={`rounded-control border px-2 py-1 text-left text-[11px] transition-colors cursor-pointer ${
                            active
                              ? 'glass-pill-active rounded-control text-studio-fg font-medium'
                              : 'border-studio-divider bg-studio-control text-studio-muted hover:bg-studio-hover hover:text-studio-fg'
                          }`}
                        >
                          {t(key)}
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* 界面语言 */}
                <div className="flex flex-col gap-1.5 border-t border-studio-divider pt-2.5">
                  <span className="flex items-center gap-1 text-[11px] font-medium text-studio-fg">
                    <Globe className="h-3 w-3 text-studio-muted" />
                    {t('web.locale_label')}
                  </span>
                  <PillSwitch<'zh-CN' | 'en'>
                    stretch
                    ariaLabel={t('web.locale_label')}
                    value={locale}
                    onChange={setLocale}
                    options={[
                      {
                        value: 'zh-CN',
                        label: t('web.locale_zh'),
                        description: t('web.locale_zh'),
                      },
                      {
                        value: 'en',
                        label: t('web.locale_en'),
                        description: t('web.locale_en'),
                      },
                    ]}
                  />
                </div>
              </div>
            </div>
          )}
        </div>

        {/* 克制的描边导出入口（W2 轻量快速导出；W3 升级为完整流式落盘导出弹窗） */}
        <div ref={exportRef} className="relative">
          <StudioButton
            variant={hasPhoto ? 'outline' : 'ghost'}
            disabled={!canExport || isExporting}
            onClick={() => {
              setExportMenuOpen((v) => !v);
              setSettingsOpen(false);
            }}
            title={t('command.export_tooltip')}
            aria-expanded={exportMenuOpen}
          >
            {isExporting ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" strokeWidth={1.75} />
            ) : (
              <Share className="h-3.5 w-3.5" strokeWidth={1.75} />
            )}
            <span>{t('command.export')}</span>
          </StudioButton>

          {exportMenuOpen && canExport && (
            <div className="glass-popover absolute right-0 top-[calc(100%+6px)] z-50 w-[240px] p-1.5">
              <button
                type="button"
                onClick={() => {
                  setExportMenuOpen(false);
                  onQuickExport('jpeg8');
                }}
                className="flex w-full items-center justify-between rounded-control px-2.5 py-1.5 text-left text-xs text-studio-fg transition-colors hover:bg-studio-hover cursor-pointer"
              >
                <span>{t('web.export_quick_jpeg')}</span>
              </button>
              <button
                type="button"
                onClick={() => {
                  setExportMenuOpen(false);
                  onQuickExport('tiff16');
                }}
                className="flex w-full items-center justify-between rounded-control px-2.5 py-1.5 text-left text-xs text-studio-fg transition-colors hover:bg-studio-hover cursor-pointer"
              >
                <span>{t('web.export_quick_tiff')}</span>
              </button>
              <div className="mt-1 border-t border-studio-divider px-2.5 pb-1 pt-1.5 text-[10px] leading-snug text-studio-muted">
                {t('web.export_space_hint', { space: displaySpaceLabel })}
              </div>
            </div>
          )}
        </div>
      </div>
    </header>
  );
}
