/**
 * 静态内容页统一工业机械仪器外壳（`/films/`、`/films/<id>/`、`/download/`、`/about/`，W4）：
 * - 100% 复用 `tokens.css` 银白（Silver）/ 暗钛（Titanium）双主题中性金属令牌，零硬编码色值；
 * - 手机、平板与桌面全端完美自适应，禁用 JS 下核心导航、语言切换（真实 `<a href>`）与全部内容均完整可用；
 * - 严禁在本布局或任意静态内容页中初始化 WebGPU 或下载任何 `.wasm` 文件（D-42 1A）。
 */

import { useCallback, useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import { Moon, ShieldCheck, Sun } from 'lucide-react';
import { getLocaleMeta, LOCALE_OPTIONS, useI18n } from '../../i18n';
import type { AppRoute } from '../../routing/routes';
import {
  aboutPath,
  counterpartPath,
  darkroomPath,
  downloadPath,
  filmsPath,
  websiteUrl,
} from '../../routing/routes';
import {
  applyStudioSettingsToDom,
  DEFAULT_SETTINGS,
  loadStudioSettings,
  saveStudioSettings,
} from '../../state/settings';
import type { AppearanceMode, StudioSettings } from '../../state/settings';
import { BrandIcon } from '../ui/BrandIcon';
import { InstrumentDivider } from '../ui/Glass';

export function SiteLayout({
  route,
  children,
}: {
  route: AppRoute;
  children: ReactNode;
}) {
  const { locale, t } = useI18n();
  const [settings, setSettings] = useState<StudioSettings>(DEFAULT_SETTINGS);
  const [resolvedTheme, setResolvedTheme] = useState<'dark' | 'light'>('dark');

  // 客户端水合后同步用户保存的浅/深色主题（零内联脚本，严守严格 CSP）
  useEffect(() => {
    const loaded = loadStudioSettings();
    setSettings(loaded);
    setResolvedTheme(applyStudioSettingsToDom(loaded));
  }, []);

  const toggleTheme = useCallback(() => {
    const nextAppearance: AppearanceMode = resolvedTheme === 'light' ? 'dark' : 'light';
    const nextSettings: StudioSettings = { ...settings, appearance: nextAppearance };
    setSettings(nextSettings);
    saveStudioSettings(nextSettings);
    setResolvedTheme(applyStudioSettingsToDom(nextSettings));
  }, [resolvedTheme, settings]);

  const currentLocaleMeta = getLocaleMeta(locale);

  const navItems = [
    {
      key: 'darkroom' as const,
      href: darkroomPath(locale),
      label: t('web.nav_darkroom'),
      active: route.kind === 'darkroom',
    },
    {
      key: 'films' as const,
      href: filmsPath(locale),
      label: t('web.nav_films'),
      active: route.kind === 'films' || route.kind === 'stock',
    },
    {
      key: 'download' as const,
      href: downloadPath(locale),
      label: t('web.nav_download'),
      active: route.kind === 'download',
    },
    {
      key: 'about' as const,
      href: aboutPath(locale),
      label: t('web.nav_about'),
      active: route.kind === 'about',
    },
  ];

  return (
    <div className="instrument-chassis min-h-screen w-full text-studio-fg">
      <div className="flex min-h-screen w-full flex-col">
        {/* 顶部哑光金属仪器导航栏 + CNC 刻槽底边 */}
        <header className="sticky top-0 z-30 bg-studio-chassis">
          <div className="mx-auto flex w-full max-w-[1080px] flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-2.5 sm:px-6">
            {/* 品牌徽标 */}
            <a
              href={darkroomPath(locale)}
              className="flex shrink-0 items-center gap-2 text-studio-fg no-underline transition-opacity hover:opacity-85"
            >
              <BrandIcon size={22} className="rounded-[4px]" />
              <span className="text-[13.5px] font-semibold tracking-[-0.015em]">Spektrum</span>
            </a>

            {/* 右侧暗钛/银白外观切换 + 多语真实链接下拉槽 */}
            <div className="flex shrink-0 items-center gap-1.5 sm:order-3">
              <button
                type="button"
                onClick={toggleTheme}
                title={t('web.theme_switch_tooltip')}
                aria-label={t('web.theme_switch_tooltip')}
                className="instrument-keycap inline-flex h-[26px] w-[26px] items-center justify-center text-studio-muted hover:text-studio-fg cursor-pointer"
              >
                {resolvedTheme === 'light' ? (
                  <Moon className="h-3.5 w-3.5" strokeWidth={1.75} />
                ) : (
                  <Sun className="h-3.5 w-3.5" strokeWidth={1.75} />
                )}
              </button>

              <details className="relative">
                <summary
                  aria-label={t('settings.language')}
                  className="instrument-keycap inline-flex h-[26px] list-none items-center gap-1.5 px-2.5 text-[11px] font-medium text-studio-fg cursor-pointer select-none"
                >
                  <span>{currentLocaleMeta.shortLabel}</span>
                  <span aria-hidden="true" className="text-[9px] text-studio-muted">
                    ▾
                  </span>
                </summary>
                <nav
                  aria-label={t('settings.language')}
                  className="instrument-panel absolute right-0 mt-1.5 z-50 flex min-w-[132px] flex-col gap-0.5 p-1 shadow-lg"
                >
                  {LOCALE_OPTIONS.map((opt) => {
                    const active = opt.code === locale;
                    return (
                      <a
                        key={opt.code}
                        href={counterpartPath(route, opt.code)}
                        hrefLang={opt.code}
                        className={`flex items-center justify-between gap-2 rounded-segment px-2.5 py-1.5 text-xs no-underline transition-colors ${
                          active
                            ? 'instrument-keycap-active font-medium text-studio-fg'
                            : 'text-studio-muted hover:bg-studio-hover hover:text-studio-fg'
                        }`}
                      >
                        <span>{opt.nativeLabel}</span>
                        {active && (
                          <span
                            className="h-1.5 w-1.5 rounded-full bg-studio-accent"
                            aria-hidden="true"
                          />
                        )}
                      </a>
                    );
                  })}
                </nav>
              </details>
            </div>

            {/* 主导航链接：当前页面底部落 2px 正红短标尺杠 */}
            <nav
              aria-label="Primary"
              className="flex w-full items-center gap-1 overflow-x-auto sm:order-2 sm:w-auto sm:overflow-visible"
            >
              <a
                href={websiteUrl(locale)}
                target="_blank"
                rel="noopener noreferrer"
                title={t('command.website_tooltip')}
                className="relative inline-flex h-[28px] shrink-0 items-center rounded-control px-2.5 text-xs font-medium text-studio-muted no-underline transition-colors hover:bg-studio-hover hover:text-studio-fg"
              >
                <span>{t('command.website')}</span>
              </a>
              {navItems.map((item) => (
                <a
                  key={item.key}
                  href={item.href}
                  aria-current={item.active ? 'page' : undefined}
                  className={`relative inline-flex h-[28px] shrink-0 items-center rounded-control px-2.5 text-xs font-medium no-underline transition-colors ${
                    item.active
                      ? 'text-studio-fg font-semibold'
                      : 'text-studio-muted hover:bg-studio-hover hover:text-studio-fg'
                  }`}
                >
                  <span>{item.label}</span>
                  {item.active && (
                    <span
                      aria-hidden="true"
                      className="absolute bottom-0 left-2.5 right-2.5 h-[2px] rounded-full bg-studio-accent-red"
                    />
                  )}
                </a>
              ))}
            </nav>
          </div>
          <InstrumentDivider />
        </header>

        {/* 主内容区 */}
        <main className="mx-auto flex w-full max-w-[1080px] flex-1 flex-col gap-5 px-4 py-6 sm:px-6 sm:py-8">
          {children}
        </main>

        {/* 统一克制页脚 + CNC 刻槽顶边 */}
        <footer className="mt-auto">
          <InstrumentDivider />
          <div className="mx-auto flex w-full max-w-[1080px] flex-col gap-3 px-4 py-6 text-xs text-studio-muted sm:px-6">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex flex-wrap items-center gap-2">
                <BrandIcon size={16} className="rounded-[3.5px]" />
                <span className="font-semibold text-studio-fg">Spektrum</span>
                <span className="instrument-badge inline-flex items-center gap-1 px-1.5 py-0.5 text-[10.5px]">
                  <ShieldCheck className="h-3 w-3" strokeWidth={1.75} />
                  {t('web.privacy_local_badge')}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-3 text-[11.5px]">
                <a
                  href={websiteUrl(locale)}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="text-studio-muted no-underline transition-colors hover:text-studio-fg"
                >
                  {t('command.website')}
                </a>
                <a
                  href={darkroomPath(locale)}
                  className="text-studio-muted no-underline transition-colors hover:text-studio-fg"
                >
                  {t('web.nav_darkroom')}
                </a>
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
                  {t('web.nav_download')}
                </a>
                <a
                  href={aboutPath(locale)}
                  className="text-studio-muted no-underline transition-colors hover:text-studio-fg"
                >
                  {t('web.nav_about')}
                </a>
              </div>
            </div>

            <p className="text-[11px] leading-relaxed text-studio-tertiary">
              {t('web.footer_gpl_note')}
            </p>
          </div>
        </footer>
      </div>
    </div>
  );
}
