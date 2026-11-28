import { ArrowRight, Film, Globe, Laptop, Monitor, Moon, Smartphone, Sun } from 'lucide-react';
import { useI18n } from '../../i18n';
import { aboutPath, downloadPath, filmsPath } from '../../routing/routes';
import type { AppearanceMode, StudioSettings } from '../../state/settings';
import { BrandIcon } from '../ui/BrandIcon';
import { GlassBadge, PillSwitch, StudioButton } from '../ui/Glass';

/**
 * 手机与平板访问暗房页时的悬浮磨砂原生 App 下载引导页（D-42 1A / WEB-01）：
 * - 清晰说明完整在线暗房面向桌面浏览器；
 * - 介绍 iOS / 鸿蒙 / 安卓移动端与开源桌面端各自优势；
 * - 预留 W4 `/download` 与 `/films` 导流入口（当前以明确状态呈现）；
 * - 严格使用中性零饱和度悬浮磨砂令牌，浅/深双色与中英双语同等精致。
 */
export function MobileGuidePage({
  settings,
  onUpdateSettings,
  onContinueDesktop,
}: {
  settings: StudioSettings;
  onUpdateSettings: (patch: Partial<StudioSettings>) => void;
  onContinueDesktop: () => void;
}) {
  const { locale, setLocale, t } = useI18n();

  return (
    <div className="studio-backdrop min-h-screen w-full overflow-y-auto text-studio-fg">
      <div className="glass-shell flex min-h-screen w-full flex-col items-center justify-between px-4 py-5">
        {/* 顶栏：品牌 + 外观/语言快速切换 */}
        <header className="flex w-full max-w-[540px] items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <BrandIcon size={24} className="rounded-[6px]" />
            <span className="text-sm font-semibold tracking-[-0.01em] text-studio-fg">
              Spektrum
            </span>
          </div>

          <div className="flex items-center gap-1.5">
            <StudioButton
              variant="outline"
              onClick={() =>
                onUpdateSettings({
                  appearance: (settings.appearance === 'light' ? 'dark' : 'light') as AppearanceMode,
                })
              }
              aria-label={t('settings.theme_mode')}
              className="h-[26px] px-2"
            >
              {settings.appearance === 'light' ? (
                <Moon className="h-3.5 w-3.5" strokeWidth={1.75} />
              ) : (
                <Sun className="h-3.5 w-3.5" strokeWidth={1.75} />
              )}
            </StudioButton>
            <PillSwitch<'zh-CN' | 'en'>
              ariaLabel={t('web.locale_label')}
              value={locale}
              onChange={setLocale}
              options={[
                { value: 'zh-CN', label: '中文', description: t('web.locale_zh') },
                { value: 'en', label: 'EN', description: t('web.locale_en') },
              ]}
            />
          </div>
        </header>

        {/* 核心悬浮磨砂引导卡 */}
        <main className="my-5 flex w-full max-w-[540px] flex-col gap-3.5">
          <div className="glass-pane flex flex-col gap-4 p-5">
            <div className="flex flex-col items-center gap-2.5 text-center">
              <BrandIcon size={56} className="rounded-[14px] shadow-sm" />
              <div className="flex flex-col gap-1">
                <h1 className="text-lg font-semibold tracking-[-0.015em] text-studio-fg">
                  {t('web.mobile_guide_title')}
                </h1>
                <p className="text-xs leading-relaxed text-studio-muted">
                  {t('web.mobile_guide_subtitle')}
                </p>
              </div>
              <div className="flex flex-wrap justify-center gap-1.5">
                <GlassBadge>{t('web.mobile_badge_ios')}</GlassBadge>
                <GlassBadge>{t('web.mobile_badge_harmony')}</GlassBadge>
                <GlassBadge>{t('web.mobile_badge_android')}</GlassBadge>
              </div>
            </div>

            {/* 移动端核心优势（一级 glass-section 分组卡） */}
            <div className="glass-section flex flex-col gap-2.5 p-3.5">
              <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg">
                <Smartphone className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
                <span>{t('web.mobile_app_card_title')}</span>
              </div>
              <p className="text-xs leading-relaxed text-studio-muted">
                {t('web.mobile_app_card_desc')}
              </p>
              <div className="flex flex-wrap items-center gap-2 pt-0.5">
                <a
                  href={downloadPath(locale)}
                  className="inline-flex h-[32px] items-center gap-1.5 rounded-control bg-studio-primary px-3.5 text-xs font-medium text-studio-primary-fg no-underline transition-colors hover:bg-studio-primary-hover"
                >
                  <Smartphone className="h-3.5 w-3.5" strokeWidth={1.75} />
                  <span>{t('web.mobile_download_cta')}</span>
                  <ArrowRight className="h-3 w-3" strokeWidth={1.75} />
                </a>
                <a
                  href={filmsPath(locale)}
                  className="inline-flex h-[32px] items-center gap-1.5 rounded-control border border-studio-divider bg-studio-control px-3 text-xs font-medium text-studio-fg no-underline transition-colors hover:bg-studio-hover"
                >
                  <Film className="h-3.5 w-3.5" strokeWidth={1.75} />
                  <span>{t('web.mobile_browse_films_cta')}</span>
                </a>
              </div>
            </div>

            {/* 桌面端与在线暗房说明（一级 glass-section） */}
            <div className="glass-section flex flex-col gap-2 p-3.5">
              <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg">
                <Laptop className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
                <span>{t('web.mobile_desktop_card_title')}</span>
              </div>
              <p className="text-xs leading-relaxed text-studio-muted">
                {t('web.mobile_desktop_card_desc')}
              </p>
              <div className="flex flex-wrap items-center gap-2 pt-0.5 text-[11px] text-studio-muted">
                <span className="inline-flex items-center gap-1">
                  <Monitor className="h-3 w-3" strokeWidth={1.75} />
                  macOS · Windows · Linux
                </span>
                <span>·</span>
                <span>GPL-3.0</span>
              </div>
            </div>

            {/* 底部快捷入口：关于页 + 极端情况桌面继续 */}
            <div className="flex flex-col gap-2 border-t border-studio-divider pt-3 sm:flex-row sm:items-center sm:justify-between">
              <div className="flex items-center gap-3 text-[11.5px]">
                <a
                  href={filmsPath(locale)}
                  className="font-medium text-studio-muted no-underline transition-colors hover:text-studio-fg"
                >
                  {t('web.nav_films')}
                </a>
                <a
                  href={downloadPath(locale)}
                  className="font-medium text-studio-muted no-underline transition-colors hover:text-studio-fg"
                >
                  {t('web.nav_download')}
                </a>
                <a
                  href={aboutPath(locale)}
                  className="font-medium text-studio-muted no-underline transition-colors hover:text-studio-fg"
                >
                  {t('web.nav_about')}
                </a>
              </div>
              <StudioButton
                variant="outline"
                onClick={onContinueDesktop}
                className="h-[28px] shrink-0 px-2.5 text-[11px]"
              >
                <Globe className="h-3 w-3" strokeWidth={1.75} />
                <span>{t('web.mobile_continue_anyway')}</span>
              </StudioButton>
            </div>
          </div>
        </main>

        <footer className="text-center text-[11px] text-studio-muted">
          {t('web.privacy_local_badge')}
        </footer>
      </div>
    </div>
  );
}
