/**
 * 按访客 OS 智能高亮导流下载页（`/download/` 与 `/zh/download/`，W4 / PLT-02 / D-12 / D-38 / D-42）：
 * - 客户端自动识别访客操作系统（macOS Apple Silicon / macOS Intel / Windows / Linux / iOS / 鸿蒙 / 安卓）
 *   高亮推荐入口；
 * - 清晰对比 Web 在线暗房、开源桌面端与闭源移动端的能力矩阵与系统要求；
 * - 零 WebGPU / 零 `.wasm` 加载，手机与桌面端全端自适应。
 */

import { useEffect, useState } from 'react';
import {
  ArrowRight,
  Check,
  Download,
  ExternalLink,
  Globe,
  Laptop,
  Monitor,
  Smartphone,
  Sparkles,
  Terminal,
} from 'lucide-react';
import { APP_STORE_URL } from '../data/appStore';
import { APP_VERSION } from '../data/catalog.generated';
import { useI18n } from '../i18n';
import type { LocaleKey } from '../i18n';
import type { AppRoute } from '../routing/routes';
import { darkroomPath, filmsPath } from '../routing/routes';
import { isIosDevice } from '../utils/deviceDetect';
import { SiteLayout } from '../components/site/SiteLayout';
import { InstrumentDivider } from '../components/ui/Glass';

type VisitorOs =
  | 'macos-arm'
  | 'macos-intel'
  | 'windows'
  | 'linux'
  | 'ios'
  | 'harmonyos'
  | 'android'
  | 'unknown';

function detectInitialOs(): VisitorOs {
  if (typeof navigator === 'undefined') return 'unknown';
  const ua = navigator.userAgent || '';
  if (/HarmonyOS|OpenHarmony/i.test(ua)) return 'harmonyos';
  if (isIosDevice()) return 'ios';
  if (/Android/i.test(ua)) return 'android';
  if (/Windows|Win32|Win64/i.test(ua)) return 'windows';
  if (/Macintosh|Mac OS X/i.test(ua)) return 'macos-arm';
  if (/Linux|X11/i.test(ua)) return 'linux';
  return 'unknown';
}

function osLabelKey(os: VisitorOs): LocaleKey {
  switch (os) {
    case 'macos-arm':
      return 'web.download_os_macos_arm';
    case 'macos-intel':
      return 'web.download_os_macos_intel';
    case 'windows':
      return 'web.download_os_windows';
    case 'linux':
      return 'web.download_os_linux';
    case 'ios':
      return 'web.download_os_ios';
    case 'harmonyos':
      return 'web.download_os_harmony';
    case 'android':
      return 'web.download_os_android';
    case 'unknown':
      return 'web.download_os_unknown';
  }
}

export function DownloadPage({ route }: { route: AppRoute }) {
  const { locale, t } = useI18n();
  const [visitorOs, setVisitorOs] = useState<VisitorOs>('unknown');

  useEffect(() => {
    const initial = detectInitialOs();
    setVisitorOs(initial);

    // Chromium 下通过 User-Agent Client Hints 进一步区分 Apple Silicon vs Intel Mac（D-12）
    if (initial === 'macos-arm') {
      const nav = navigator as Navigator & {
        userAgentData?: {
          getHighEntropyValues?: (hints: string[]) => Promise<{ architecture?: string }>;
        };
      };
      if (typeof nav.userAgentData?.getHighEntropyValues === 'function') {
        void nav.userAgentData
          .getHighEntropyValues(['architecture'])
          .then((vals) => {
            if (vals.architecture && vals.architecture.toLowerCase() === 'x86') {
              setVisitorOs('macos-intel');
            }
          })
          .catch(() => {});
      }
    }
  }, []);

  const isDesktopOs =
    visitorOs === 'macos-arm' ||
    visitorOs === 'macos-intel' ||
    visitorOs === 'windows' ||
    visitorOs === 'linux';

const R2_STABLE_BASE = 'https://updates.komocam.com/stable';
const GITHUB_RELEASES_URL = 'https://github.com/xdbytes/komo/releases/latest';

  const desktopPlatforms: {
    id: 'macos-arm' | 'windows' | 'linux';
    titleKey: LocaleKey;
    reqKey: LocaleKey;
    ctaKey: LocaleKey;
    href: string;
    secondary?: { labelKey: LocaleKey; href: string };
    icon: typeof Laptop;
  }[] = [
    {
      id: 'macos-arm',
      titleKey: 'web.download_desktop_macos_title',
      reqKey: 'web.download_desktop_macos_req',
      ctaKey: 'web.download_desktop_macos_cta',
      href: `${R2_STABLE_BASE}/Komo-macos-arm64.dmg`,
      icon: Laptop,
    },
    {
      id: 'windows',
      titleKey: 'web.download_desktop_win_title',
      reqKey: 'web.download_desktop_win_req',
      ctaKey: 'web.download_desktop_win_cta',
      href: `${R2_STABLE_BASE}/Komo-win-Setup.exe`,
      secondary: {
        labelKey: 'web.download_desktop_win_portable',
        href: `${R2_STABLE_BASE}/Komo-win-Portable.zip`,
      },
      icon: Monitor,
    },
    {
      id: 'linux',
      titleKey: 'web.download_desktop_linux_title',
      reqKey: 'web.download_desktop_linux_req',
      ctaKey: 'web.download_desktop_linux_cta',
      href: `${R2_STABLE_BASE}/Komo.AppImage`,
      icon: Terminal,
    },
  ];

  const mobilePlatforms: {
    id: 'ios' | 'harmonyos' | 'android';
    titleKey: LocaleKey;
    reqKey: LocaleKey;
    /** 已上架的商店页；没有就显示“即将发布”。 */
    storeUrl?: string;
  }[] = [
    {
      id: 'ios',
      titleKey: 'web.download_mobile_ios_title',
      reqKey: 'web.download_mobile_ios_req',
      storeUrl: APP_STORE_URL,
    },
    {
      id: 'harmonyos',
      titleKey: 'web.download_mobile_harmony_title',
      reqKey: 'web.download_mobile_harmony_req',
    },
    {
      id: 'android',
      titleKey: 'web.download_mobile_android_title',
      reqKey: 'web.download_mobile_android_req',
    },
  ];

  const matrixRows: {
    featureKey: LocaleKey;
    webKey: LocaleKey;
    desktopKey: LocaleKey;
    mobileKey: LocaleKey;
  }[] = [
    {
      featureKey: 'web.download_row_license',
      webKey: 'web.download_row_license_web',
      desktopKey: 'web.download_row_license_desktop',
      mobileKey: 'web.download_row_license_mobile',
    },
    {
      featureKey: 'web.download_row_engine',
      webKey: 'web.download_row_engine_val',
      desktopKey: 'web.download_row_engine_val',
      mobileKey: 'web.download_row_engine_val',
    },
    {
      featureKey: 'web.download_row_raw',
      webKey: 'web.download_row_raw_web',
      desktopKey: 'web.download_row_raw_desktop',
      mobileKey: 'web.download_row_raw_mobile',
    },
    {
      featureKey: 'web.download_row_sidecar',
      webKey: 'web.download_row_sidecar_web',
      desktopKey: 'web.download_row_sidecar_desktop',
      mobileKey: 'web.download_row_sidecar_mobile',
    },
    {
      featureKey: 'web.download_row_color',
      webKey: 'web.download_row_color_web',
      desktopKey: 'web.download_row_color_desktop',
      mobileKey: 'web.download_row_color_mobile',
    },
    {
      featureKey: 'web.download_row_camera',
      webKey: 'web.download_row_camera_no',
      desktopKey: 'web.download_row_camera_no',
      mobileKey: 'web.download_row_camera_yes',
    },
  ];

  return (
    <SiteLayout route={route}>
      {/* Hero 头部 */}
      <section className="instrument-panel flex flex-col gap-3 p-5 sm:p-7">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="instrument-badge px-2.5 py-0.5 text-[11px] font-medium text-studio-muted">
            {t('web.download_eyebrow')}
          </span>
          {visitorOs !== 'unknown' && (
            <span className="instrument-badge font-mono-nums px-2.5 py-0.5 text-[11px] text-studio-fg">
              {t('web.download_detected_os', { os: t(osLabelKey(visitorOs)) })}
            </span>
          )}
        </div>

        <h1 className="text-2xl font-semibold tracking-[-0.025em] text-studio-fg sm:text-3xl">
          {t('web.download_title')}
        </h1>
        <p className="max-w-[740px] text-xs leading-relaxed text-studio-muted sm:text-[13.5px]">
          {t('web.download_subtitle')}
        </p>
      </section>

      {/* 在线 WebGPU 暗房（现已可用，全屏唯一高对比实心主按钮） */}
      <section
        className={`instrument-panel relative flex flex-col gap-4 overflow-hidden p-5 sm:p-6 ${
          visitorOs === 'macos-intel' || isDesktopOs ? 'border-studio-border-active' : ''
        }`}
      >
        {(visitorOs === 'macos-intel' || isDesktopOs) && (
          <span
            aria-hidden="true"
            className="absolute bottom-0 left-0 top-0 w-[2.5px] bg-studio-accent-red"
          />
        )}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Globe className="h-4 w-4 text-studio-fg" strokeWidth={1.75} />
            <h2 className="text-[15px] font-semibold text-studio-fg">
              {t('web.download_web_title')}
            </h2>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {visitorOs === 'macos-intel' && (
              <span className="instrument-badge inline-flex items-center gap-1.5 px-2 py-0.5 text-[10.5px] font-semibold text-studio-accent-red">
                <span className="h-[4.5px] w-[4.5px] rounded-full bg-studio-accent-red" />
                <span>{t('web.download_recommended_badge')}</span>
              </span>
            )}
            <span className="instrument-badge px-2 py-0.5 text-[11px] font-medium text-studio-fg">
              {t('web.download_web_badge')}
            </span>
          </div>
        </div>

        <p className="max-w-[780px] text-xs leading-relaxed text-studio-muted sm:text-[13px]">
          {t('web.download_web_desc')}
        </p>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap items-center gap-2.5">
            <a
              href={darkroomPath(locale)}
              className="inline-flex h-[36px] items-center gap-2 rounded-control bg-studio-primary px-4 text-xs font-medium text-studio-primary-fg no-underline transition-colors hover:bg-studio-primary-hover"
            >
              <Sparkles className="h-3.5 w-3.5" strokeWidth={1.75} />
              <span>{t('web.download_web_cta')}</span>
              <ArrowRight className="h-3.5 w-3.5" strokeWidth={1.75} />
            </a>
            <a
              href={filmsPath(locale)}
              className="instrument-keycap inline-flex h-[36px] items-center gap-1.5 px-3.5 text-xs font-medium text-studio-fg no-underline"
            >
              <span>{t('web.mobile_browse_films_cta')}</span>
            </a>
          </div>
          <span className="text-[11px] text-studio-tertiary">{t('web.download_web_req')}</span>
        </div>
      </section>

      {/* 原生开源桌面端（macOS Apple Silicon / Windows / Linux） */}
      <section className="instrument-panel flex flex-col gap-4 p-5 sm:p-6">
        <div className="flex flex-col gap-1">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-[15px] font-semibold text-studio-fg">
              {t('web.download_desktop_section')}
            </h2>
            <span className="instrument-badge font-mono-nums px-2 py-0.5 text-[11px] font-medium text-studio-fg">
              v{APP_VERSION}
            </span>
          </div>
          <p className="text-xs leading-relaxed text-studio-muted">
            {t('web.download_desktop_subtitle')}
          </p>
        </div>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
          {desktopPlatforms.map((plat) => {
            const Icon = plat.icon;
            const highlighted = visitorOs === plat.id;
            return (
              <div
                key={plat.id}
                className={`relative flex flex-col justify-between gap-3 overflow-hidden p-4 ${
                  highlighted
                    ? 'instrument-keycap-active rounded-card'
                    : 'instrument-section'
                }`}
              >
                {highlighted && (
                  <span
                    aria-hidden="true"
                    className="absolute bottom-0 left-0 top-0 w-[2.5px] bg-studio-accent-red"
                  />
                )}
                <div className="flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2 text-[13.5px] font-semibold text-studio-fg">
                      <Icon className="h-4 w-4 text-studio-muted" strokeWidth={1.75} />
                      <span>{t(plat.titleKey)}</span>
                    </div>
                    {highlighted && (
                      <span className="inline-flex items-center gap-1 text-[10px] font-semibold text-studio-accent-red">
                        <span className="h-[4.5px] w-[4.5px] rounded-full bg-studio-accent-red" />
                        <span>{t('web.download_recommended_badge')}</span>
                      </span>
                    )}
                  </div>
                  <p className="text-[11.5px] leading-relaxed text-studio-muted">
                    {t(plat.reqKey)}
                  </p>
                </div>

                <div className="flex flex-col gap-2.5">
                  <InstrumentDivider />
                  <a
                    href={plat.href}
                    download
                    className="instrument-keycap inline-flex h-[34px] w-full items-center justify-center gap-1.5 px-3 text-xs font-medium text-studio-fg no-underline"
                  >
                    <Download className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
                    <span>{t(plat.ctaKey)}</span>
                  </a>
                  <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-studio-tertiary">
                    <span>{t('web.download_desktop_auto_update')}</span>
                    {plat.secondary && (
                      <a
                        href={plat.secondary.href}
                        download
                        className="font-medium text-studio-muted underline decoration-studio-border underline-offset-2 transition-colors hover:text-studio-fg"
                      >
                        {t(plat.secondary.labelKey)}
                      </a>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-studio-border pt-3 text-[11px] text-studio-tertiary">
          <span>{t('web.download_desktop_mirrors')}</span>
          <div className="flex flex-wrap items-center gap-3 font-mono-nums">
            <a
              href={GITHUB_RELEASES_URL}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-1 text-studio-muted no-underline transition-colors hover:text-studio-fg"
            >
              <span>GitHub Releases</span>
              <ExternalLink className="h-3 w-3" strokeWidth={1.75} />
            </a>
            <a
              href={`${R2_STABLE_BASE}/SHA256SUMS.txt`}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex items-center gap-1 text-studio-muted no-underline transition-colors hover:text-studio-fg"
            >
              <span>SHA256SUMS.txt</span>
              <ExternalLink className="h-3 w-3" strokeWidth={1.75} />
            </a>
          </div>
        </div>
      </section>

      {/* 原生移动端 App（iOS / 鸿蒙 / 安卓） */}
      <section className="instrument-panel flex flex-col gap-4 p-5 sm:p-6">
        <div className="flex flex-col gap-1">
          <h2 className="text-[15px] font-semibold text-studio-fg">
            {t('web.download_mobile_section')}
          </h2>
          <p className="text-xs leading-relaxed text-studio-muted">
            {t('web.download_mobile_subtitle')}
          </p>
        </div>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
          {mobilePlatforms.map((plat) => {
            const highlighted = visitorOs === plat.id;
            return (
              <div
                key={plat.id}
                className={`relative flex flex-col justify-between gap-3 overflow-hidden p-4 ${
                  highlighted
                    ? 'instrument-keycap-active rounded-card'
                    : 'instrument-section'
                }`}
              >
                {highlighted && (
                  <span
                    aria-hidden="true"
                    className="absolute bottom-0 left-0 top-0 w-[2.5px] bg-studio-accent-red"
                  />
                )}
                <div className="flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2 text-[13.5px] font-semibold text-studio-fg">
                      <Smartphone className="h-4 w-4 text-studio-muted" strokeWidth={1.75} />
                      <span>{t(plat.titleKey)}</span>
                    </div>
                    {highlighted && (
                      <span className="inline-flex items-center gap-1 text-[10px] font-semibold text-studio-accent-red">
                        <span className="h-[4.5px] w-[4.5px] rounded-full bg-studio-accent-red" />
                        <span>{t('web.download_recommended_badge')}</span>
                      </span>
                    )}
                  </div>
                  <p className="text-[11.5px] leading-relaxed text-studio-muted">
                    {t(plat.reqKey)}
                  </p>
                </div>

                <div className="flex flex-col gap-2.5">
                  <InstrumentDivider />
                  {plat.storeUrl ? (
                    <>
                      <a
                        href={plat.storeUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="instrument-keycap inline-flex h-[34px] w-full items-center justify-center gap-1.5 px-3 text-xs font-medium text-studio-fg no-underline"
                      >
                        <span>{t('web.app_store_cta')}</span>
                        <ExternalLink className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
                      </a>
                      <span className="text-[11px] text-studio-muted">
                        {t('web.app_store_region_note')}
                      </span>
                    </>
                  ) : (
                    <div className="flex items-center justify-between gap-2 text-[11px] text-studio-muted">
                      <span>{t('web.mobile_download_cta')}</span>
                      <span className="instrument-badge px-1.5 py-0.5 text-[10px]">
                        {t('web.coming_soon_badge')}
                      </span>
                    </div>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </section>

      {/* 三端能力对比矩阵 */}
      <section className="instrument-panel flex flex-col gap-3.5 p-5 sm:p-6">
        <div className="flex items-center gap-2 text-[15px] font-semibold text-studio-fg">
          <Check className="h-4 w-4 text-studio-muted" strokeWidth={1.75} />
          <h2>{t('web.download_matrix_heading')}</h2>
        </div>

        <div className="studio-scroll instrument-recessed overflow-x-auto">
          <table className="w-full min-w-[600px] border-collapse text-left text-xs">
            <thead>
              <tr className="border-b border-studio-border bg-studio-key text-[11px] font-semibold text-studio-muted">
                <th className="px-3.5 py-2.5">{t('web.download_matrix_feature')}</th>
                <th className="px-3.5 py-2.5 text-studio-fg">{t('web.download_matrix_web')}</th>
                <th className="px-3.5 py-2.5 text-studio-fg">
                  {t('web.download_matrix_desktop')}
                </th>
                <th className="px-3.5 py-2.5 text-studio-fg">
                  {t('web.download_matrix_mobile')}
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-studio-border">
              {matrixRows.map((row) => (
                <tr key={row.featureKey} className="transition-colors hover:bg-studio-hover">
                  <th className="px-3.5 py-2.5 font-medium text-studio-fg">
                    {t(row.featureKey)}
                  </th>
                  <td className="px-3.5 py-2.5 text-studio-muted">{t(row.webKey)}</td>
                  <td className="px-3.5 py-2.5 text-studio-muted">{t(row.desktopKey)}</td>
                  <td className="px-3.5 py-2.5 text-studio-muted">{t(row.mobileKey)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </SiteLayout>
  );
}
