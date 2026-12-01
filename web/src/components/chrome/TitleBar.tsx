import { useEffect, useRef, useState } from 'react';
import {
  BookOpen,
  Download,
  FileImage,
  Globe,
  Info,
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
import { useI18n } from '../../i18n';
import { downloadPath, filmsPath } from '../../routing/routes';
import type { AppearanceMode, StageMatTone, StudioSettings } from '../../state/settings';
import { isMacPlatform } from '../../utils/format';
import { BrandIcon } from '../ui/BrandIcon';
import { InstrumentDivider, PillSwitch, StudioButton } from '../ui/Glass';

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
  onOpenExportDialog,
  onOpenAboutDialog,
  resolvedTheme,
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
  onOpenExportDialog: () => void;
  onOpenAboutDialog: () => void;
  resolvedTheme: 'dark' | 'light';
  settings: StudioSettings;
  onUpdateSettings: (patch: Partial<StudioSettings>) => void;
}) {
  const { locale, setLocale, t } = useI18n();
  const [settingsOpen, setSettingsOpen] = useState(false);
  const settingsRef = useRef<HTMLDivElement | null>(null);
  const isMac = isMacPlatform();

  useEffect(() => {
    if (!settingsOpen) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (settingsRef.current && !settingsRef.current.contains(target)) {
        setSettingsOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setSettingsOpen(false);
      }
    };
    window.addEventListener('mousedown', onDown);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('mousedown', onDown);
      window.removeEventListener('keydown', onKey);
    };
  }, [settingsOpen]);

  const kSidebar = isMac ? '⌘B' : 'Ctrl+B';
  const kFilmstrip = isMac ? '⌘⇧B' : 'Ctrl+Shift+B';
  const kInspector = isMac ? '⌥⌘B' : 'Ctrl+Alt+B';
  const kOpen = isMac ? '⌘O' : 'Ctrl+O';
  const kUndo = isMac ? '⌘Z' : 'Ctrl+Z';
  const kRedo = isMac ? '⇧⌘Z' : 'Ctrl+Y';
  const kExport = isMac ? '⌘E' : 'Ctrl+E';

  const handleQuickToggleTheme = () => {
    onUpdateSettings({ appearance: resolvedTheme === 'dark' ? 'light' : 'dark' });
  };

  return (
    <header className="relative z-20 flex w-full shrink-0 flex-col bg-studio-chassis">
      <div className="flex h-titlebar w-full shrink-0 items-center justify-between gap-2.5 px-2.5">
        {/* 左区：三枚面板折叠按钮 + Spektrum 18 px 徽标与字标 + 克制静态站导航 */}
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
            <BrandIcon size={18} className="rounded-[4px]" />
            <span className="text-xs font-semibold tracking-[-0.01em] text-studio-fg">Spektrum</span>
          </div>

          <InstrumentDivider vertical className="ml-1.5 hidden h-3.5 md:block" />

          <nav
            aria-label="Site"
            className="hidden items-center gap-0.5 pl-1 md:flex"
          >
            <a
              href={filmsPath(locale)}
              className="inline-flex h-[24px] items-center gap-1 rounded-control px-2 text-[11.5px] font-medium text-studio-muted no-underline transition-colors hover:bg-studio-hover hover:text-studio-fg"
            >
              <BookOpen className="h-3 w-3 opacity-80" strokeWidth={1.75} />
              <span>{t('web.nav_films')}</span>
            </a>
            <a
              href={downloadPath(locale)}
              className="inline-flex h-[24px] items-center gap-1 rounded-control px-2 text-[11.5px] font-medium text-studio-muted no-underline transition-colors hover:bg-studio-hover hover:text-studio-fg"
            >
              <Download className="h-3 w-3 opacity-80" strokeWidth={1.75} />
              <span>{t('web.nav_download_native')}</span>
            </a>
            <button
              type="button"
              onClick={onOpenAboutDialog}
              className="inline-flex h-[24px] items-center gap-1 rounded-control px-2 text-[11.5px] font-medium text-studio-muted transition-colors hover:bg-studio-hover hover:text-studio-fg cursor-pointer"
            >
              <Info className="h-3 w-3 opacity-80" strokeWidth={1.75} />
              <span>{t('web.nav_about')}</span>
            </button>
          </nav>
        </div>

        {/* 右区：打开文件… · 撤销/重做 · 银白/暗钛快切 · 设置 · 实心主导出键 */}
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

          <InstrumentDivider vertical className="mx-0.5 h-3.5" />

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

          <InstrumentDivider vertical className="mx-0.5 h-3.5" />

          {/* 顶栏一键银白（Silver）/ 暗钛（Titanium）双主题快切 */}
          <StudioButton
            onClick={handleQuickToggleTheme}
            title={t('command.toggle_theme_tooltip')}
            aria-label={t('command.toggle_theme')}
          >
            {resolvedTheme === 'dark' ? (
              <Sun className="h-[14px] w-[14px]" strokeWidth={1.75} />
            ) : (
              <Moon className="h-[14px] w-[14px]" strokeWidth={1.75} />
            )}
          </StudioButton>

          {/* 外观、观片舱衬底与语言设置面板 */}
          <div ref={settingsRef} className="relative">
            <StudioButton
              active={settingsOpen}
              onClick={() => {
                setSettingsOpen((v) => !v);
              }}
              title={t('web.appearance_and_language_tooltip')}
              aria-label={t('web.appearance_and_language')}
              aria-expanded={settingsOpen}
            >
              <SlidersHorizontal className="h-[14px] w-[14px]" strokeWidth={1.75} />
            </StudioButton>

            {settingsOpen && (
              <div className="instrument-popover absolute right-0 top-[calc(100%+6px)] z-50 w-[292px] p-3.5">
                <div className="mb-3 flex items-center justify-between">
                  <span className="text-xs font-semibold text-studio-fg">
                    {t('web.appearance_and_language')}
                  </span>
                  <span className="instrument-badge px-1.5 py-[1px] text-[10px] text-studio-muted">
                    {t('web.privacy_local_badge')}
                  </span>
                </div>

                <div className="flex flex-col gap-3">
                  {/* 机身主题（银白 / 暗钛 / 跟随系统） */}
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
                          value: 'light',
                          label: t('settings.theme_light'),
                          description: t('settings.theme_light'),
                        },
                        {
                          value: 'dark',
                          label: t('settings.theme_dark'),
                          description: t('settings.theme_dark'),
                        },
                        {
                          value: 'system',
                          label: t('settings.theme_system'),
                          description: t('settings.theme_system'),
                        },
                      ]}
                    />
                  </div>

                  <InstrumentDivider />

                  {/* 观片舱中性衬底（深炭 / 18% 中灰 / 纯黑） */}
                  <div className="flex flex-col gap-1.5">
                    <span className="text-[11px] font-medium text-studio-fg">
                      {t('settings.stage_mat')}
                    </span>
                    <PillSwitch<StageMatTone>
                      stretch
                      ariaLabel={t('settings.stage_mat')}
                      value={settings.stageMat}
                      onChange={(stageMat) => onUpdateSettings({ stageMat })}
                      options={[
                        {
                          value: 'dark-charcoal',
                          label: t('settings.stage_mat_charcoal'),
                          description: t('settings.stage_mat_charcoal'),
                        },
                        {
                          value: 'neutral-gray',
                          label: t('settings.stage_mat_gray'),
                          description: t('settings.stage_mat_gray'),
                        },
                        {
                          value: 'deep-black',
                          label: t('settings.stage_mat_black'),
                          description: t('settings.stage_mat_black'),
                        },
                      ]}
                    />
                  </div>

                  <InstrumentDivider />

                  {/* 界面语言 */}
                  <div className="flex flex-col gap-1.5">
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

                  <InstrumentDivider />

                  {/* 关于与合规入口 */}
                  <div className="flex items-center justify-between gap-2 text-[11px]">
                    <a
                      href={filmsPath(locale)}
                      className="text-studio-muted no-underline transition-colors hover:text-studio-fg"
                    >
                      {t('web.nav_films')}
                    </a>
                    <a
                      href={downloadPath(locale)}
                      className="text-studio-muted no-underline transition-colors hover:text-studio-fg"
                    >
                      {t('web.nav_download_native')}
                    </a>
                    <button
                      type="button"
                      onClick={() => {
                        setSettingsOpen(false);
                        onOpenAboutDialog();
                      }}
                      className="font-medium text-studio-fg transition-opacity hover:opacity-80 cursor-pointer"
                    >
                      {t('about.title')}
                    </button>
                  </div>
                </div>
              </div>
            )}
          </div>

          {/* 银机黑键 / 黑机银键：有照片时导出作为每屏唯一高对比实心主按钮 */}
          <StudioButton
            variant={hasPhoto ? 'primary' : 'ghost'}
            disabled={!canExport || isExporting}
            onClick={() => {
              setSettingsOpen(false);
              onOpenExportDialog();
            }}
            title={`${t('command.export_tooltip')} (${kExport})`}
          >
            {isExporting ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" strokeWidth={1.75} />
            ) : (
              <Share className="h-3.5 w-3.5" strokeWidth={1.75} />
            )}
            <span>{t('command.export')}</span>
          </StudioButton>
        </div>
      </div>
      <InstrumentDivider />
    </header>
  );
}
