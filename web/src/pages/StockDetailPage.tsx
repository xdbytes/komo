/**
 * 68 个单款胶片 / 相纸专属双语 SEO 落地页（`/films/<id>/` 与 `/zh/films/<id>/`，W4）：
 * - 原厂商品全名、品类与标定光源、推荐相纸/胶片双向内链、官方数据手册引用表、物理建模要点、SIM-06 与 D-27 声明；
 * - 桌面端主 CTA 直达 `/?stock=<id>`（或 `/zh/?stock=<id>`，相纸为 `?paper=<id>`），用户拖入照片即刻生效；
 * - 手机/平板访问完美自适应可读、零 WebGPU / 零 `.wasm` 下载，并优雅提示引导至 `/download/`；
 * - 严守 D-27：绝不向 HTML 泄露 81 点原始光谱数组。
 */

import { useEffect, useState } from 'react';
import {
  ArrowLeft,
  ArrowRight,
  BookOpen,
  ChevronRight,
  Cpu,
  ExternalLink,
  Layers,
  Scale,
  Smartphone,
  Sparkles,
} from 'lucide-react';
import {
  CATALOG_BY_ID,
  CATALOG_GROUPS,
  CATALOG_STOCKS,
} from '../data/catalog.generated';
import type { CatalogStock, CatalogStockKind } from '../data/catalog.generated';
import { useI18n } from '../i18n';
import type { LocaleKey } from '../i18n';
import type { AppRoute } from '../routing/routes';
import {
  aboutPath,
  darkroomPath,
  downloadPath,
  filmsPath,
  stockPath,
  tryStockPath,
} from '../routing/routes';
import { isMobileOrTabletDevice } from '../utils/deviceDetect';
import { SiteLayout } from '../components/site/SiteLayout';

function kindLabelKey(kind: CatalogStockKind): LocaleKey {
  switch (kind) {
    case 'negative':
      return 'web.stock_kind_negative';
    case 'reversal':
      return 'web.stock_kind_reversal';
    case 'bw_negative':
      return 'web.stock_kind_bw_negative';
    case 'paper':
      return 'web.stock_kind_paper';
    case 'print_film':
      return 'web.stock_kind_print_film';
    case 'bw_paper':
      return 'web.stock_kind_bw_paper';
  }
}

function usageLabelKey(usage: string): LocaleKey | null {
  switch (usage) {
    case 'characteristic':
      return 'web.stock_usage_characteristic';
    case 'spectral_sensitivity':
      return 'web.stock_usage_spectral_sensitivity';
    case 'spectral_dye_density':
      return 'web.stock_usage_spectral_dye_density';
    case 'mtf':
      return 'web.stock_usage_mtf';
    case 'granularity':
      return 'web.stock_usage_granularity';
    case 'lens_filter':
      return 'web.stock_usage_lens_filter';
    case 'dye_template':
      return 'web.stock_usage_dye_template';
    case 'granularity_template':
      return 'web.stock_usage_granularity_template';
    case 'mtf_template':
      return 'web.stock_usage_mtf_template';
    default:
      return null;
  }
}

function buildStockSummary(
  stock: CatalogStock,
  t: (key: LocaleKey, vars?: Record<string, string | number>) => string,
): string {
  const recPaperName =
    (stock.recommendedPaper ? CATALOG_BY_ID.get(stock.recommendedPaper)?.name : null) ??
    'Kodak Supra Endura';

  if (stock.kind === 'negative') {
    if (stock.isCinema) {
      return t('web.stock_summary_negative_cine', { paper: recPaperName });
    }
    if (stock.hasFourthLayer) {
      return t('web.stock_summary_negative_4layer', { paper: recPaperName });
    }
    return t('web.stock_summary_negative_still', { paper: recPaperName });
  }
  if (stock.kind === 'reversal') return t('web.stock_summary_reversal');
  if (stock.kind === 'bw_negative') {
    return t('web.stock_summary_bw_negative', { paper: recPaperName });
  }
  if (stock.kind === 'paper') return t('web.stock_summary_paper');
  if (stock.kind === 'print_film') return t('web.stock_summary_print_film');
  return t('web.stock_summary_bw_paper');
}

function illuminantDisplay(
  stock: CatalogStock,
  t: (key: LocaleKey) => string,
): string {
  if (stock.illuminant === 'blackbody-3200') return t('web.stock_spec_illuminant_3200');
  if (stock.illuminant === 'D55') return t('web.stock_spec_illuminant_d55');
  if (stock.kind === 'print_film') return t('web.stock_spec_illuminant_theater');
  if (stock.kind === 'bw_paper') return t('web.stock_spec_illuminant_bw_paper');
  return t('web.stock_spec_illuminant_enlarger');
}

export function StockDetailPage({
  route,
  stockId,
}: {
  route: AppRoute;
  stockId: string;
}) {
  const { locale, t } = useI18n();
  const [isMobile, setIsMobile] = useState(false);

  // 客户端水合后再探测移动端设备，避免 SSR 与客户端水合错位
  useEffect(() => {
    setIsMobile(isMobileOrTabletDevice());
  }, []);

  const stock = CATALOG_BY_ID.get(stockId) ?? CATALOG_STOCKS[0];
  const recPaper = stock.recommendedPaper ? CATALOG_BY_ID.get(stock.recommendedPaper) ?? null : null;
  const pairedFilms = stock.pairedBy
    .map((id) => CATALOG_BY_ID.get(id))
    .filter((s): s is CatalogStock => Boolean(s));

  const siblings = CATALOG_STOCKS.filter((s) => s.kind === stock.kind && s.id !== stock.id);

  const features: string[] = [];
  if (stock.hasSpatial) features.push(t('web.stock_feature_spatial'));
  if (stock.hasGranularity) features.push(t('web.stock_feature_grain'));
  // 基础调参与高光光晕（D-43）：彩色负片、正片 7 项全开，黑白负片只有高光、阴影。
  if (stock.kind === 'negative' || stock.kind === 'reversal') {
    features.push(t('web.stock_feature_basic_adjust'));
  } else if (stock.kind === 'bw_negative') {
    features.push(t('web.stock_feature_basic_adjust_bw'));
  }
  if (stock.kind === 'negative' || stock.kind === 'reversal' || stock.kind === 'bw_negative') {
    features.push(t('web.stock_feature_halation'));
  }
  if (stock.hasFourthLayer) features.push(t('web.stock_feature_4layer'));
  if (stock.hasLensFilters) features.push(t('web.stock_feature_filters'));
  if (stock.kind === 'paper' || stock.kind === 'bw_paper') {
    features.push(t('web.stock_feature_surface'));
  }
  if (stock.hasGrades) features.push(t('web.stock_feature_grades'));

  const tryHref = tryStockPath(locale, stock);

  return (
    <SiteLayout route={route}>
      {/* 面包屑导航 */}
      <nav
        aria-label="Breadcrumb"
        className="flex flex-wrap items-center gap-1 text-[11.5px] text-studio-muted"
      >
        <a
          href={darkroomPath(locale)}
          className="text-studio-muted no-underline transition-colors hover:text-studio-fg"
        >
          {t('web.stock_breadcrumb_home')}
        </a>
        <ChevronRight className="h-3 w-3 shrink-0 opacity-60" strokeWidth={1.75} />
        <a
          href={filmsPath(locale)}
          className="text-studio-muted no-underline transition-colors hover:text-studio-fg"
        >
          {t('web.nav_films')}
        </a>
        <ChevronRight className="h-3 w-3 shrink-0 opacity-60" strokeWidth={1.75} />
        <span className="font-medium text-studio-fg">{stock.name}</span>
      </nav>

      {/* Hero 主卡 */}
      <section className="glass-pane flex flex-col gap-5 p-5 sm:p-7">
        <div className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
            <span className="glass-badge px-2 py-0.5 font-medium text-studio-fg">
              {t(kindLabelKey(stock.kind))}
            </span>
            <span className="glass-badge px-2 py-0.5 text-studio-muted">{stock.brand}</span>
            {stock.isCinema && (
              <span className="rounded-badge bg-studio-cine-bg px-2 py-0.5 font-semibold text-studio-cine-fg">
                {t('inspector.cinema_tag')}
              </span>
            )}
            {stock.hasFourthLayer && (
              <span className="glass-badge px-2 py-0.5 text-studio-muted">
                {t('web.films_badge_4layer')}
              </span>
            )}
            <span className="glass-badge font-mono-nums px-2 py-0.5 text-studio-muted">
              {stock.id} · v4 · {stock.dataVersion}
            </span>
          </div>

          <h1 className="text-2xl font-semibold tracking-[-0.025em] text-studio-fg sm:text-3xl">
            {stock.name}
          </h1>

          <p className="max-w-[780px] text-xs leading-relaxed text-studio-muted sm:text-[13.5px]">
            {buildStockSummary(stock, t)}
          </p>
        </div>

        {/* 主行动召唤（桌面端直达暗房锁定该卷，移动端清晰引导至 /download/） */}
        {isMobile ? (
          <div className="glass-section flex flex-col gap-3 border border-studio-divider p-4">
            <div className="flex items-start gap-2.5 text-xs leading-relaxed text-studio-muted">
              <Smartphone className="mt-0.5 h-4 w-4 shrink-0 text-studio-fg" strokeWidth={1.75} />
              <span>{t('web.stock_try_mobile_hint')}</span>
            </div>
            <div className="flex flex-wrap items-center gap-2.5">
              <a
                href={downloadPath(locale)}
                className="inline-flex h-[36px] items-center gap-2 rounded-control bg-studio-primary px-4 text-xs font-medium text-studio-primary-fg no-underline transition-colors hover:bg-studio-primary-hover"
              >
                <Smartphone className="h-3.5 w-3.5" strokeWidth={1.75} />
                <span>{t('web.stock_try_mobile_cta')}</span>
              </a>
              <a
                href={filmsPath(locale)}
                className="inline-flex h-[36px] items-center gap-1.5 rounded-control border border-studio-divider bg-studio-control px-3.5 text-xs font-medium text-studio-fg no-underline transition-colors hover:bg-studio-hover"
              >
                <ArrowLeft className="h-3.5 w-3.5" strokeWidth={1.75} />
                <span>{t('web.stock_back_to_library')}</span>
              </a>
            </div>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-2.5">
            <a
              href={tryHref}
              className="inline-flex h-[38px] items-center gap-2 rounded-control bg-studio-primary px-4 text-[13px] font-medium text-studio-primary-fg no-underline shadow-sm transition-colors hover:bg-studio-primary-hover"
            >
              <Sparkles className="h-4 w-4" strokeWidth={1.75} />
              <span>{t('web.stock_try_cta', { name: stock.name })}</span>
              <ArrowRight className="h-3.5 w-3.5" strokeWidth={1.75} />
            </a>
            <a
              href={filmsPath(locale)}
              className="inline-flex h-[38px] items-center gap-1.5 rounded-control border border-studio-divider bg-studio-control px-3.5 text-xs font-medium text-studio-fg no-underline transition-colors hover:bg-studio-hover"
            >
              <ArrowLeft className="h-3.5 w-3.5" strokeWidth={1.75} />
              <span>{t('web.stock_back_to_library')}</span>
            </a>
          </div>
        )}
      </section>

      {/* 双列信息卡：暗房搭配内链 + 物理建模要点 */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        {/* 暗房搭配与双向关联 */}
        <section className="glass-pane flex flex-col gap-3.5 p-5">
          <div className="flex items-center gap-2 text-sm font-semibold text-studio-fg">
            <Layers className="h-4 w-4 text-studio-muted" strokeWidth={1.75} />
            <h2>{t('web.stock_pairing_heading')}</h2>
          </div>

          {stock.kind === 'negative' && recPaper && (
            <div className="flex flex-col gap-3">
              <div className="glass-section flex flex-col gap-1.5 border border-studio-divider/70 p-3.5">
                <span className="text-[11px] font-medium text-studio-muted">
                  {t('web.stock_pairing_recommended_paper')}
                </span>
                <a
                  href={stockPath(locale, recPaper.id)}
                  className="inline-flex items-center justify-between gap-2 text-[14px] font-semibold text-studio-fg no-underline hover:underline"
                >
                  <span>{recPaper.name}</span>
                  <ArrowRight className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
                </a>
                <span className="font-mono-nums text-[11px] text-studio-muted">
                  {recPaper.sources[0]?.publication} · {recPaper.sources[0]?.edition}
                </span>
              </div>
              <p className="text-xs leading-relaxed text-studio-muted">
                {t('web.stock_pairing_direct_scan_note')}
              </p>
            </div>
          )}

          {stock.kind === 'bw_negative' && (
            <div className="flex flex-col gap-3">
              <span className="text-[11.5px] font-medium text-studio-muted">
                {t('web.stock_pairing_bw_papers_heading')}
              </span>
              <div className="flex flex-col gap-2">
                {CATALOG_GROUPS.bwPapers.map((paper) => (
                  <a
                    key={paper.id}
                    href={stockPath(locale, paper.id)}
                    className="glass-section flex items-center justify-between gap-2 border border-studio-divider/70 px-3.5 py-2.5 text-xs font-medium text-studio-fg no-underline transition-colors hover:bg-studio-hover"
                  >
                    <span>{paper.name}</span>
                    <ArrowRight className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
                  </a>
                ))}
              </div>
              <p className="text-xs leading-relaxed text-studio-muted">
                {t('web.stock_pairing_bw_filters_note')}
              </p>
            </div>
          )}

          {(stock.kind === 'paper' || stock.kind === 'print_film' || stock.kind === 'bw_paper') && (
            <div className="flex flex-col gap-3">
              {pairedFilms.length > 0 && (
                <div className="flex flex-col gap-2">
                  <span className="text-[11.5px] font-medium text-studio-muted">
                    {t('web.stock_pairing_used_by_films')}
                  </span>
                  <div className="flex flex-wrap gap-1.5">
                    {pairedFilms.map((film) => (
                      <a
                        key={film.id}
                        href={stockPath(locale, film.id)}
                        className="inline-flex items-center gap-1 rounded-control border border-studio-divider bg-studio-control px-2.5 py-1 text-xs font-medium text-studio-fg no-underline transition-colors hover:bg-studio-hover"
                      >
                        <span>{film.name}</span>
                        <ArrowRight className="h-3 w-3 text-studio-muted" strokeWidth={1.75} />
                      </a>
                    ))}
                  </div>
                </div>
              )}
              <p className="text-xs leading-relaxed text-studio-muted">
                {t('web.stock_pairing_free_combine_note')}
              </p>
            </div>
          )}

          {stock.kind === 'reversal' && (
            <div className="flex flex-col gap-3">
              <p className="text-xs leading-relaxed text-studio-muted">
                {t('web.stock_pairing_reversal_note')}
              </p>
              <div className="flex flex-wrap gap-1.5">
                {siblings.map((rev) => (
                  <a
                    key={rev.id}
                    href={stockPath(locale, rev.id)}
                    className="inline-flex items-center gap-1 rounded-control border border-studio-divider bg-studio-control px-2.5 py-1 text-xs font-medium text-studio-fg no-underline transition-colors hover:bg-studio-hover"
                  >
                    <span>{rev.name}</span>
                    <ArrowRight className="h-3 w-3 text-studio-muted" strokeWidth={1.75} />
                  </a>
                ))}
              </div>
            </div>
          )}
        </section>

        {/* 物理建模要点 */}
        <section className="glass-pane flex flex-col gap-3.5 p-5">
          <div className="flex items-center gap-2 text-sm font-semibold text-studio-fg">
            <Cpu className="h-4 w-4 text-studio-muted" strokeWidth={1.75} />
            <h2>{t('web.stock_specs_heading')}</h2>
          </div>

          <dl className="grid grid-cols-1 gap-2.5 text-xs sm:grid-cols-2">
            <div className="glass-section flex flex-col gap-0.5 p-3">
              <dt className="text-[10.5px] text-studio-muted">{t('web.stock_spec_id')}</dt>
              <dd className="font-mono-nums font-medium text-studio-fg">{stock.id}</dd>
            </div>
            <div className="glass-section flex flex-col gap-0.5 p-3">
              <dt className="text-[10.5px] text-studio-muted">{t('web.stock_spec_version')}</dt>
              <dd className="font-mono-nums font-medium text-studio-fg">
                format 4 · {stock.dataVersion}
              </dd>
            </div>
            <div className="glass-section flex flex-col gap-0.5 p-3 sm:col-span-2">
              <dt className="text-[10.5px] text-studio-muted">{t('web.stock_spec_illuminant')}</dt>
              <dd className="font-medium text-studio-fg">{illuminantDisplay(stock, t)}</dd>
            </div>
            <div className="glass-section flex flex-col gap-0.5 p-3 sm:col-span-2">
              <dt className="text-[10.5px] text-studio-muted">{t('web.stock_spec_spectral')}</dt>
              <dd className="leading-relaxed text-studio-fg/90">{t('web.stock_spec_spectral_val')}</dd>
            </div>
            {features.length > 0 && (
              <div className="glass-section flex flex-col gap-1.5 p-3 sm:col-span-2">
                <dt className="text-[10.5px] text-studio-muted">{t('web.stock_spec_features')}</dt>
                <dd className="flex flex-wrap gap-1.5">
                  {features.map((feat) => (
                    <span
                      key={feat}
                      className="glass-badge px-2 py-0.5 text-[11px] text-studio-fg/90"
                    >
                      {feat}
                    </span>
                  ))}
                </dd>
              </div>
            )}
          </dl>
        </section>
      </div>

      {/* 官方技术手册引用表（[[source]] 全量列出） */}
      <section className="glass-pane flex flex-col gap-3.5 p-5 sm:p-6">
        <div className="flex items-center gap-2 text-sm font-semibold text-studio-fg">
          <BookOpen className="h-4 w-4 text-studio-muted" strokeWidth={1.75} />
          <h2>{t('web.stock_sources_heading')}</h2>
        </div>

        <div className="flex flex-col gap-2.5">
          {stock.sources.map((src, idx) => (
            <div
              key={`${src.publication}-${idx}`}
              className="glass-section flex flex-col gap-2 border border-studio-divider/70 p-4"
            >
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="flex flex-col gap-0.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="glass-badge font-mono-nums px-2 py-0.5 text-[11px] font-semibold text-studio-fg">
                      {src.publication}
                    </span>
                    <span className="text-[13px] font-semibold text-studio-fg">
                      {src.title}
                    </span>
                  </div>
                  <div className="text-xs text-studio-muted">
                    {src.publisher} · {src.edition}
                  </div>
                </div>

                {src.url && (
                  <a
                    href={src.url}
                    target="_blank"
                    rel="noopener noreferrer nofollow"
                    className="inline-flex h-[26px] shrink-0 items-center gap-1 rounded-control border border-studio-divider bg-studio-control px-2.5 text-[11px] font-medium text-studio-muted no-underline transition-colors hover:bg-studio-hover hover:text-studio-fg"
                  >
                    <span>{t('web.stock_sources_open_ref')}</span>
                    <ExternalLink className="h-3 w-3" strokeWidth={1.75} />
                  </a>
                )}
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-studio-divider/60 pt-2">
                <div className="flex flex-wrap gap-1.5">
                  {src.usedFor.map((u) => {
                    const key = usageLabelKey(u);
                    return (
                      <span
                        key={u}
                        className="glass-badge px-2 py-0.5 text-[10.5px] text-studio-muted"
                      >
                        {key ? t(key) : u}
                      </span>
                    );
                  })}
                </div>
                {src.copyright && (
                  <span className="text-[11px] text-studio-muted/80">{src.copyright}</span>
                )}
              </div>
            </div>
          ))}
        </div>
      </section>

      {/* SIM-06 商标免责与 D-27 数据声明 */}
      <section className="glass-pane flex flex-col gap-2.5 p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg">
            <Scale className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
            <h2>{t('web.stock_compliance_heading')}</h2>
          </div>
          <a
            href={aboutPath(locale)}
            className="text-xs font-medium text-studio-fg no-underline hover:underline"
          >
            {t('web.stock_view_full_about')} →
          </a>
        </div>
        <p className="text-[11.5px] leading-relaxed text-studio-muted">
          {t('about.trademarks_body')}
        </p>
        <p className="text-[11.5px] leading-relaxed text-studio-muted">
          {t('web.stock_d27_notice')}
        </p>
      </section>

      {/* 同类胶片快速内链 */}
      {siblings.length > 0 && stock.kind !== 'reversal' && (
        <section className="glass-pane flex flex-col gap-3 p-5">
          <h2 className="text-xs font-semibold text-studio-muted">
            {t('web.stock_prev_next_heading')}
          </h2>
          <div className="flex flex-wrap gap-2">
            {siblings.map((item) => (
              <a
                key={item.id}
                href={stockPath(locale, item.id)}
                className="inline-flex items-center gap-1 rounded-control border border-studio-divider bg-studio-control px-2.5 py-1 text-xs font-medium text-studio-muted no-underline transition-colors hover:bg-studio-hover hover:text-studio-fg"
              >
                <span>{item.name}</span>
              </a>
            ))}
          </div>
        </section>
      )}
    </SiteLayout>
  );
}
