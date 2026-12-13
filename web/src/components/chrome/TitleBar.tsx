import {
  BookOpen,
  Download,
  FileImage,
  Globe,
  Info,
  Loader2,
  Moon,
  PanelBottomClose,
  PanelBottomOpen,
  PanelLeftClose,
  PanelLeftOpen,
  PanelRightClose,
  PanelRightOpen,
  Redo2,
  Share,
  Settings,
  Sun,
  Undo2,
} from 'lucide-react';
import { useI18n } from '../../i18n';
import { downloadPath, filmsPath, websiteUrl } from '../../routing/routes';
import type { StudioSettings } from '../../state/settings';
import { isMacPlatform } from '../../utils/format';
import { BrandIcon } from '../ui/BrandIcon';
import { InstrumentDivider, StudioButton } from '../ui/Glass';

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
  cropMode = false,
  canExport,
  canUndo,
  canRedo,
  onUndo,
  onRedo,
  isExporting,
  onOpenExportDialog,
  onOpenAboutDialog,
  onOpenSettings,
  resolvedTheme,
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
  cropMode?: boolean;
  canExport: boolean;
  canUndo: boolean;
  canRedo: boolean;
  onUndo: () => void;
  onRedo: () => void;
  isExporting: boolean;
  onOpenExportDialog: () => void;
  onOpenAboutDialog: () => void;
  onOpenSettings: () => void;
  resolvedTheme: 'dark' | 'light';
  onUpdateSettings: (patch: Partial<StudioSettings>) => void;
}) {
  const { locale, t } = useI18n();
  const isMac = isMacPlatform();

  const kSidebar = isMac ? '⌘B' : 'Ctrl+B';
  const kFilmstrip = isMac ? '⌘⇧B' : 'Ctrl+Shift+B';
  const kInspector = isMac ? '⌥⌘B' : 'Ctrl+Alt+B';
  const kOpen = isMac ? '⌘O' : 'Ctrl+O';
  const kUndo = isMac ? '⌘Z' : 'Ctrl+Z';
  const kRedo = isMac ? '⇧⌘Z' : 'Ctrl+Y';
  const kExport = isMac ? '⌘E' : 'Ctrl+E';
  const kSettings = isMac ? '⌘,' : 'Ctrl+,';

  const handleQuickToggleTheme = () => {
    onUpdateSettings({ appearance: resolvedTheme === 'dark' ? 'light' : 'dark' });
  };

  return (
    <header className="relative z-20 flex w-full shrink-0 flex-col bg-studio-chassis">
      <div className="flex h-titlebar w-full shrink-0 items-center justify-between gap-2.5 px-2.5">
        {/* 左区：Komo 18 px 徽标与字标（最前）+ 三枚面板折叠按钮 + 克制静态站导航 */}
        <div className="flex shrink-0 items-center gap-1.5">
          <div className="ml-0.5 flex items-center gap-1.5">
            <BrandIcon size={18} className="rounded-[4px]" />
            <span className="text-xs font-semibold tracking-[-0.01em] text-studio-fg">Komo</span>
          </div>

          <div className="ml-1 flex items-center gap-0.5">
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

          <InstrumentDivider vertical className="ml-1.5 hidden h-3.5 md:block" />

          <nav
            aria-label="Site"
            className="hidden items-center gap-0.5 pl-1 md:flex"
          >
            <a
              href={websiteUrl(locale)}
              target="_blank"
              rel="noopener noreferrer"
              title={t('command.website_tooltip')}
              className="inline-flex h-[24px] items-center gap-1 rounded-control px-2 text-[11.5px] font-medium text-studio-muted no-underline transition-colors hover:bg-studio-hover hover:text-studio-fg"
            >
              <Globe className="h-3 w-3 opacity-80" strokeWidth={1.75} />
              <span>{t('command.website')}</span>
            </a>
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

          {/* 设置（⌘, / Ctrl+,）：和桌面端一样打开独立设置弹窗 */}
          <StudioButton
            onClick={onOpenSettings}
            title={`${t('command.settings_tooltip')} (${kSettings})`}
            aria-label={t('command.settings')}
          >
            <Settings className="h-[14px] w-[14px]" strokeWidth={1.75} />
          </StudioButton>

          <InstrumentDivider vertical className="mx-0.5 h-3.5" />

          {/* 银机黑键 / 黑机银键：常规模式下导出为每屏唯一高对比实心主按钮；裁剪模式下让位给「确认」 */}
          <StudioButton
            variant={hasPhoto && !cropMode ? 'primary' : 'ghost'}
            disabled={!canExport || isExporting || cropMode}
            onClick={onOpenExportDialog}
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
