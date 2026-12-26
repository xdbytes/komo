import { useCallback, useRef, useState } from 'react';
import { AlertTriangle, BookOpen, Cpu, Download, Globe, Monitor, Moon, Sun } from 'lucide-react';
import { LOCALE_OPTIONS, useI18n } from '../../i18n';
import type { LocaleCode } from '../../i18n';
import { aboutPath, downloadPath, filmsPath } from '../../routing/routes';
import type { AppearanceMode, StudioSettings } from '../../state/settings';
import { BrandLockup } from '../ui/BrandLockup';
import { Tag, Divider, StudioButton } from '../ui/controls';

interface ComparePair {
  id: string;
  beforeUrl: string;
  afterUrl: string;
  titleKey: 'web.fallback_pair1_title' | 'web.fallback_pair2_title';
  recipeKey: 'web.fallback_pair1_recipe' | 'web.fallback_pair2_recipe';
  aspectClass: string;
}

function CompareSliderCard({
  pair,
  beforeLabel,
  afterLabel,
  title,
  recipe,
}: {
  pair: ComparePair;
  beforeLabel: string;
  afterLabel: string;
  title: string;
  recipe: string;
}) {
  const [splitPct, setSplitPct] = useState(52);
  const frameRef = useRef<HTMLDivElement | null>(null);
  const draggingRef = useRef(false);

  const updateFromClientX = useCallback((clientX: number) => {
    const el = frameRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const pct = ((clientX - rect.left) / Math.max(1, rect.width)) * 100;
    setSplitPct(Math.max(2, Math.min(98, pct)));
  }, []);

  return (
    <div className="card flex flex-col gap-2.5 p-3">
      <div className="flex items-center justify-between gap-2">
        <span className="truncate text-xs font-semibold text-studio-fg">{title}</span>
        <Tag className="tabular-nums text-[10.5px]">{recipe}</Tag>
      </div>

      <div>
        <div
          ref={frameRef}
          role="slider"
          tabIndex={0}
          aria-label={title}
          aria-valuemin={2}
          aria-valuemax={98}
          aria-valuenow={Math.round(splitPct)}
          onPointerDown={(e) => {
            if (e.button !== 0) return;
            e.currentTarget.setPointerCapture(e.pointerId);
            draggingRef.current = true;
            updateFromClientX(e.clientX);
          }}
          onPointerMove={(e) => {
            if (!draggingRef.current) return;
            updateFromClientX(e.clientX);
          }}
          onPointerUp={(e) => {
            draggingRef.current = false;
            if (e.currentTarget.hasPointerCapture(e.pointerId)) {
              e.currentTarget.releasePointerCapture(e.pointerId);
            }
          }}
          onPointerCancel={() => {
            draggingRef.current = false;
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowLeft') {
              e.preventDefault();
              setSplitPct((v) => Math.max(2, v - 4));
            } else if (e.key === 'ArrowRight') {
              e.preventDefault();
              setSplitPct((v) => Math.min(98, v + 4));
            }
          }}
          className={`relative w-full overflow-hidden rounded-segment bg-studio-stage select-none touch-none cursor-ew-resize focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-line-strong ${pair.aspectClass}`}
        >
          {/* 右侧底层：胶片成片 */}
          <img
            src={pair.afterUrl}
            alt={afterLabel}
            draggable={false}
            className="block h-full w-full object-cover"
          />

          {/* 左侧裁切层：原图 */}
          <img
            src={pair.beforeUrl}
            alt={beforeLabel}
            draggable={false}
            style={{ clipPath: `inset(0 ${100 - splitPct}% 0 0)` }}
            className="pointer-events-none absolute inset-0 block h-full w-full object-cover"
          />

          {/* 中线与圆形拖柄 */}
          <div
            style={{ left: `${splitPct}%` }}
            className="pointer-events-none absolute inset-y-0 w-px -translate-x-1/2 bg-studio-hud-fg"
          >
            <div className="absolute left-1/2 top-1/2 h-6 w-6 -translate-x-1/2 -translate-y-1/2 rounded-full bg-studio-hud-fg" />
          </div>

          {/* 左右角标：画布内标签 */}
          <span className="pointer-events-none absolute left-2 top-2 rounded-segment bg-studio-hud-bg px-1.5 py-0.5 text-[10px] font-medium text-studio-hud-fg">
            {beforeLabel}
          </span>
          <span className="pointer-events-none absolute right-2 top-2 rounded-segment bg-studio-hud-bg px-1.5 py-0.5 text-[10px] font-medium text-studio-hud-fg">
            {afterLabel}
          </span>
        </div>
      </div>
    </div>
  );
}

/**
 * 桌面无 WebGPU 精致降级对比画廊（守 D-04 不写 WebGL2，WEB-01 / D-42）：
 * - 展示 2 组 100% 本地自托管、CC0 授权的真实引擎渲染原图 vs 胶片成片交互式拉杆对比；
 * - 列出支持 WebGPU 的桌面浏览器清单与双显卡笔记本手动指定高性能 GPU 指引；
 * - 引导下载开源桌面端（macOS / Windows / Linux，GPL-3.0）。
 */
export function NoWebGpuGallery({
  errorDetail,
  settings,
  onUpdateSettings,
}: {
  errorDetail: string | null;
  settings: StudioSettings;
  onUpdateSettings: (patch: Partial<StudioSettings>) => void;
}) {
  const { locale, setLocale, t } = useI18n();

  const pairs: readonly ComparePair[] = [
    {
      id: 'color',
      beforeUrl: '/fallback/compare-color-before.jpg',
      afterUrl: '/fallback/compare-color-after.jpg',
      titleKey: 'web.fallback_pair1_title',
      recipeKey: 'web.fallback_pair1_recipe',
      aspectClass: 'aspect-[16/9]',
    },
    {
      id: 'bw',
      beforeUrl: '/fallback/compare-bw-before.jpg',
      afterUrl: '/fallback/compare-bw-after.jpg',
      titleKey: 'web.fallback_pair2_title',
      recipeKey: 'web.fallback_pair2_recipe',
      aspectClass: 'aspect-[16/9]',
    },
  ];

  return (
    <div className="bg-studio-bg h-screen w-screen overflow-y-auto text-studio-fg">
      <div className="flex min-h-full w-full flex-col items-center px-6 py-6">
        {/* 顶栏 */}
        <header className="flex w-full max-w-[980px] items-center justify-between gap-3">
          <div className="flex items-center gap-2">
            <BrandLockup height={15} />
            <Tag>{t('web.privacy_local_badge')}</Tag>
          </div>

          <div className="flex items-center gap-2">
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
              className="btn-outline h-[26px] px-2 text-[11px] font-medium text-studio-fg cursor-pointer"
            >
              {LOCALE_OPTIONS.map((opt) => (
                <option key={opt.code} value={opt.code}>
                  {opt.nativeLabel}
                </option>
              ))}
            </select>
          </div>
        </header>

        {/* 主体 */}
        <main className="my-6 flex w-full max-w-[980px] flex-col gap-4">
          <div className="card flex flex-col gap-5 p-6">
            {/* 头部说明 */}
            <div className="flex flex-col gap-2 md:flex-row md:items-start md:justify-between">
              <div className="flex items-start gap-3">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-card border border-studio-notice-border bg-studio-notice-bg text-studio-notice-fg">
                  <AlertTriangle className="h-4 w-4" strokeWidth={1.75} />
                </div>
                <div className="flex flex-col gap-1">
                  <h1 className="text-base font-semibold tracking-[-0.01em] text-studio-fg">
                    {t('web.no_webgpu_title')}
                  </h1>
                  <p className="max-w-[640px] text-xs leading-relaxed text-studio-muted">
                    {t('web.no_webgpu_subtitle')}
                  </p>
                  {errorDetail && (
                    <p className="tabular-nums text-[11px] text-studio-tertiary">{errorDetail}</p>
                  )}
                </div>
              </div>

              <div className="flex shrink-0 flex-wrap items-center gap-2">
                <a
                  href={downloadPath(locale)}
                  className="inline-flex h-[32px] items-center gap-1.5 rounded-control bg-studio-primary px-3.5 text-xs font-medium text-studio-primary-fg no-underline transition-colors hover:bg-studio-primary-hover"
                >
                  <Download className="h-3.5 w-3.5" strokeWidth={1.75} />
                  <span>{t('web.no_webgpu_download_desktop')}</span>
                </a>
                <a
                  href={filmsPath(locale)}
                  className="btn-outline inline-flex h-[32px] items-center gap-1.5 px-3 text-xs font-medium text-studio-fg no-underline"
                >
                  <BookOpen className="h-3.5 w-3.5" strokeWidth={1.75} />
                  <span>{t('web.no_webgpu_browse_films')}</span>
                </a>
              </div>
            </div>

            {/* 2 组 100% 本地自托管交互式对比拉杆画廊 */}
            <div className="flex flex-col gap-2">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-studio-muted">
                  {t('web.fallback_gallery_heading')}
                </span>
                <span className="text-[11px] text-studio-tertiary">
                  {t('web.fallback_gallery_drag_hint')}
                </span>
              </div>
              <div className="grid grid-cols-1 gap-3.5 md:grid-cols-2">
                {pairs.map((pair) => (
                  <CompareSliderCard
                    key={pair.id}
                    pair={pair}
                    beforeLabel={t('command.compare_original')}
                    afterLabel={t('web.fallback_film_output')}
                    title={t(pair.titleKey)}
                    recipe={t(pair.recipeKey)}
                  />
                ))}
              </div>
            </div>

            {/* 浏览器要求 + 双显卡指引 + 开源桌面版 */}
            <div className="grid grid-cols-1 gap-3.5 md:grid-cols-3">
              <div className="card flex flex-col gap-2 p-3.5">
                <div className="flex items-center gap-1.5 text-xs font-semibold text-studio-fg">
                  <Globe className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
                  <span>{t('web.no_webgpu_browsers_title')}</span>
                </div>
                <ul className="flex flex-col gap-1 tabular-nums text-xs leading-relaxed text-studio-muted">
                  <li>Chrome 113+ / Edge 113+</li>
                  <li>Safari 26+ (macOS)</li>
                  <li>Firefox 141+ (WebGPU)</li>
                </ul>
              </div>

              <div className="card flex flex-col gap-2 p-3.5">
                <div className="flex items-center gap-1.5 text-xs font-semibold text-studio-fg">
                  <Cpu className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
                  <span>{t('web.no_webgpu_dual_gpu_title')}</span>
                </div>
                <p className="text-xs leading-relaxed text-studio-muted">
                  {t('web.no_webgpu_dual_gpu_desc')}
                </p>
              </div>

              <div className="card flex flex-col gap-2 p-3.5">
                <div className="flex items-center gap-1.5 text-xs font-semibold text-studio-fg">
                  <Monitor className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
                  <span>{t('web.no_webgpu_desktop_title')}</span>
                </div>
                <p className="text-xs leading-relaxed text-studio-muted">
                  {t('web.no_webgpu_desktop_desc')}
                </p>
              </div>
            </div>

            <Divider />
            <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-studio-muted">
              <span>{t('web.footer_gpl_note')}</span>
              <a
                href={aboutPath(locale)}
                className="font-medium text-studio-fg no-underline hover:underline"
              >
                {t('about.title')}
              </a>
            </div>
          </div>
        </main>
      </div>
    </div>
  );
}
