import { ArrowRight, Film, Globe, Laptop, Monitor, Moon, Smartphone, Sun } from 'lucide-react';
import { LOCALE_OPTIONS, useI18n } from '../../i18n';
import type { LocaleCode } from '../../i18n';
import { APP_STORE_URL } from '../../data/appStore';
import { aboutPath, downloadPath, filmsPath } from '../../routing/routes';
import type { AppearanceMode, StudioSettings } from '../../state/settings';
import { isIosDevice } from '../../utils/deviceDetect';
import { BrandIcon } from '../ui/BrandIcon';
import { GlassBadge, InstrumentDivider, StudioButton } from '../ui/Glass';

/**
 * 手机与平板访问暗房页时的工业机械原生 App 下载引导页（D-42 1A / WEB-01）：
 * - 清晰说明完整在线暗房面向桌面浏览器；
 * - 介绍 iOS / 鸿蒙 / 安卓移动端与开源桌面端各自优势；iPhone / iPad 的主按钮直接去 App Store，其他设备去下载页；
 * - 严格使用中性零饱和度工业机械仪器令牌，银白浅色与暗钛深色双主题同等精致。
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
  const isIos = isIosDevice();

  return (
    <div className="instrument-chassis min-h-screen w-full overflow-y-auto text-studio-fg">
      <div className="flex min-h-screen w-full flex-col items-center justify-between px-4 py-5">
        {/* 顶栏：品牌 + 外观/语言快速切换 */}
        <header className="flex w-full max-w-[540px] items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <BrandIcon size={24} className="rounded-[4.5px]" />
            <span className="text-sm font-semibold tracking-[-0.01em] text-studio-fg">
              Komo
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
            <select
              aria-label={t('settings.language')}
              value={locale}
              onChange={(e) => setLocale(e.target.value as LocaleCode)}
              className="instrument-keycap h-[26px] px-2 text-[11px] font-medium text-studio-fg cursor-pointer"
            >
              {LOCALE_OPTIONS.map((opt) => (
                <option key={opt.code} value={opt.code}>
                  {opt.nativeLabel}
                </option>
              ))}
            </select>
          </div>
        </header>

        {/* 核心工业机械引导面板 */}
        <main className="my-5 flex w-full max-w-[540px] flex-col gap-3.5">
          <div className="instrument-panel flex flex-col gap-4 p-5">
            <div className="flex flex-col items-center gap-2.5 text-center">
              <BrandIcon size={56} className="rounded-[8px]" />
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

            {/* 移动端核心优势（一级 instrument-section 分组卡） */}
            <div className="instrument-section flex flex-col gap-2.5 p-3.5">
              <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg">
                <Smartphone className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
                <span>{t('web.mobile_app_card_title')}</span>
              </div>
              <p className="text-xs leading-relaxed text-studio-muted">
                {t('web.mobile_app_card_desc')}
              </p>
              <div className="flex flex-wrap items-center gap-2 pt-0.5">
                <a
                  href={isIos ? APP_STORE_URL : downloadPath(locale)}
                  className="inline-flex h-[32px] items-center gap-1.5 rounded-control bg-studio-primary px-3.5 text-xs font-medium text-studio-primary-fg no-underline transition-colors hover:bg-studio-primary-hover"
                >
                  <Smartphone className="h-3.5 w-3.5" strokeWidth={1.75} />
                  <span>{t(isIos ? 'web.app_store_cta' : 'web.mobile_download_cta')}</span>
                  <ArrowRight className="h-3 w-3" strokeWidth={1.75} />
                </a>
                <a
                  href={filmsPath(locale)}
                  className="instrument-keycap inline-flex h-[32px] items-center gap-1.5 px-3 text-xs font-medium text-studio-fg no-underline"
                >
                  <Film className="h-3.5 w-3.5" strokeWidth={1.75} />
                  <span>{t('web.mobile_browse_films_cta')}</span>
                </a>
              </div>
              {isIos && (
                <p className="text-[11px] leading-relaxed text-studio-muted">
                  {t('web.app_store_region_note')}
                </p>
              )}
            </div>

            {/* 桌面端与在线暗房说明（一级 instrument-section） */}
            <div className="instrument-section flex flex-col gap-2 p-3.5">
              <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg">
                <Laptop className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
                <span>{t('web.mobile_desktop_card_title')}</span>
              </div>
              <p className="text-xs leading-relaxed text-studio-muted">
                {t('web.mobile_desktop_card_desc')}
              </p>
              <div className="flex flex-wrap items-center gap-2 pt-0.5 font-mono-nums text-[11px] text-studio-muted">
                <span className="inline-flex items-center gap-1">
                  <Monitor className="h-3 w-3" strokeWidth={1.75} />
                  macOS · Windows · Linux
                </span>
                <span>·</span>
                <span>GPL-3.0</span>
              </div>
            </div>

            <InstrumentDivider />

            {/* 底部快捷入口：关于页 + 极端情况桌面继续 */}
            <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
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

        <footer className="text-center text-[11px] text-studio-tertiary">
          {t('web.privacy_local_badge')}
        </footer>
      </div>
    </div>
  );
}
