/**
 * 34 款胶片与相纸双语总览页（`/films/` 与 `/zh/films/`，W4 / WEB-05 / SIM-05 / SIM-06）：
 * - 按彩色负片（16）、彩色正片/反转片（7）、黑白负片（3）、相纸与电影正片（8）分组展示全部 34 款；
 * - 支持品类与厂商过滤（SSR 默认输出全量 34 款卡片，禁用 JS 下仍可完整浏览与直达任意详情页）；
 * - 零 WebGPU / 零 WASM 加载，手机与桌面端全端自适应。
 */

import { useMemo, useState } from 'react';
import { ArrowRight, BookOpen, Film, Scale, Sparkles } from 'lucide-react';
import {
  CATALOG_BY_ID,
  CATALOG_GROUPS,
  CATALOG_STOCKS,
} from '../data/catalog.generated';
import type { CatalogBrand, CatalogStock } from '../data/catalog.generated';
import { useI18n } from '../i18n';
import type { AppRoute } from '../routing/routes';
import { aboutPath, stockPath, tryStockPath } from '../routing/routes';
import { SiteLayout } from '../components/site/SiteLayout';
import { InstrumentDivider } from '../components/ui/Glass';

type CategoryFilter = 'all' | 'negative' | 'reversal' | 'bw_negative' | 'papers';
type BrandFilter = 'all' | CatalogBrand;

function processCode(stock: CatalogStock): string {
  if (stock.isCinema) return 'CINE';
  switch (stock.kind) {
    case 'negative':
      return 'C-41';
    case 'reversal':
      return 'E-6';
    case 'bw_negative':
    case 'bw_paper':
      return 'B&W';
    case 'paper':
      return 'RA-4';
    case 'print_film':
      return 'ECP';
  }
}

function StockCard({ stock }: { stock: CatalogStock }) {
  const { locale, t } = useI18n();
  const primary = stock.sources[0];
  const recPaper = stock.recommendedPaper ? CATALOG_BY_ID.get(stock.recommendedPaper) : null;

  return (
    <article className="instrument-section group flex flex-col justify-between gap-3 p-4 transition-colors hover:border-studio-border-active">
      <div className="flex flex-col gap-2">
        {/* 顶行：名称 + 工艺凹槽微铭牌 */}
        <div className="flex items-start justify-between gap-2">
          <a
            href={stockPath(locale, stock.id)}
            className="text-[14px] font-semibold leading-snug tracking-[-0.01em] text-studio-fg no-underline group-hover:underline"
          >
            {stock.name}
          </a>
          <div className="flex shrink-0 flex-wrap justify-end gap-1">
            <span className="instrument-badge font-mono-nums px-1.5 py-0.5 text-[10px] font-semibold text-studio-fg">
              {processCode(stock)}
            </span>
            {stock.hasFourthLayer && (
              <span className="instrument-badge px-1.5 py-0.5 text-[10px] font-medium text-studio-muted">
                {t('web.films_badge_4layer')}
              </span>
            )}
            {stock.hasLensFilters && (
              <span className="instrument-badge px-1.5 py-0.5 text-[10px] font-medium text-studio-muted">
                {t('web.films_badge_filters')}
              </span>
            )}
            {stock.hasGrades && (
              <span className="instrument-badge px-1.5 py-0.5 text-[10px] font-medium text-studio-muted">
                {t('web.films_badge_grades')}
              </span>
            )}
          </div>
        </div>

        {/* 元信息徽标行 */}
        <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-studio-muted">
          <span className="instrument-badge px-1.5 py-0.5">{stock.brand}</span>
          {stock.illuminant === 'blackbody-3200' && (
            <span className="instrument-badge px-1.5 py-0.5">{t('web.films_badge_tungsten')}</span>
          )}
          {stock.illuminant === 'D55' && (
            <span className="instrument-badge px-1.5 py-0.5">{t('web.films_badge_daylight')}</span>
          )}
          {primary && (
            <span className="font-mono-nums text-[10.5px] text-studio-tertiary">
              {primary.publication} · {primary.edition}
            </span>
          )}
        </div>

        {/* 搭配关系摘要 */}
        <div className="text-[11.5px] leading-relaxed text-studio-muted">
          {recPaper ? (
            <span>{t('web.films_card_rec_paper', { paper: recPaper.name })}</span>
          ) : stock.pairedBy.length > 0 ? (
            <span>{t('web.films_card_paired_count', { count: stock.pairedBy.length })}</span>
          ) : stock.kind === 'reversal' ? (
            <span>{t('web.films_card_direct_scan')}</span>
          ) : (
            <span>{primary?.publisher ?? stock.brand}</span>
          )}
        </div>
      </div>

      {/* 底部双入口：CNC 刻线 + 详情 + 直达暗房 */}
      <div className="flex flex-col gap-2.5">
        <InstrumentDivider />
        <div className="flex items-center justify-between gap-2 text-[11.5px]">
          <a
            href={stockPath(locale, stock.id)}
            className="inline-flex items-center gap-1 font-medium text-studio-fg no-underline transition-opacity hover:opacity-80"
          >
            <span>{t('web.films_card_view_detail')}</span>
            <ArrowRight className="h-3 w-3" strokeWidth={1.75} />
          </a>

          <a
            href={tryStockPath(locale, stock)}
            className="instrument-keycap inline-flex h-[24px] items-center gap-1 px-2 text-[11px] font-medium text-studio-muted no-underline hover:text-studio-fg"
          >
            <Sparkles className="h-2.5 w-2.5" strokeWidth={1.75} />
            <span>{t('web.films_card_try_short')}</span>
          </a>
        </div>
      </div>
    </article>
  );
}

export function FilmsPage({ route }: { route: AppRoute }) {
  const { locale, t } = useI18n();
  const [category, setCategory] = useState<CategoryFilter>('all');
  const [brand, setBrand] = useState<BrandFilter>('all');

  const sections = useMemo(() => {
    const allGroups: {
      id: Exclude<CategoryFilter, 'all'>;
      title: string;
      stocks: readonly CatalogStock[];
    }[] = [
      {
        id: 'negative',
        title: t('about.group_negatives', { count: CATALOG_GROUPS.negatives.length }),
        stocks: CATALOG_GROUPS.negatives,
      },
      {
        id: 'reversal',
        title: t('about.group_reversals', { count: CATALOG_GROUPS.reversals.length }),
        stocks: CATALOG_GROUPS.reversals,
      },
      {
        id: 'bw_negative',
        title: t('about.group_bw_negatives', { count: CATALOG_GROUPS.bwNegatives.length }),
        stocks: CATALOG_GROUPS.bwNegatives,
      },
      {
        id: 'papers',
        title: t('web.films_stat_papers', { count: CATALOG_GROUPS.allPapersAndPrint.length }),
        stocks: CATALOG_GROUPS.allPapersAndPrint,
      },
    ];

    return allGroups
      .filter((g) => category === 'all' || g.id === category)
      .map((g) => ({
        ...g,
        filtered:
          brand === 'all' ? g.stocks : g.stocks.filter((stock) => stock.brand === brand),
      }))
      .filter((g) => g.filtered.length > 0);
  }, [category, brand, t]);

  const categoryOptions: { value: CategoryFilter; label: string }[] = [
    { value: 'all', label: `${t('web.films_filter_all')} (${CATALOG_STOCKS.length})` },
    { value: 'negative', label: `${t('inspector.color_negative')} (${CATALOG_GROUPS.negatives.length})` },
    { value: 'reversal', label: `${t('inspector.color_reversal')} (${CATALOG_GROUPS.reversals.length})` },
    { value: 'bw_negative', label: `${t('inspector.bw_negative')} (${CATALOG_GROUPS.bwNegatives.length})` },
    {
      value: 'papers',
      label: `${t('web.films_filter_papers_all')} (${CATALOG_GROUPS.allPapersAndPrint.length})`,
    },
  ];

  const brandOptions: { value: BrandFilter; label: string }[] = [
    { value: 'all', label: t('web.films_filter_all') },
    { value: 'Kodak', label: 'Kodak' },
    { value: 'Fujifilm', label: 'Fujifilm' },
    { value: 'Ilford', label: 'Ilford' },
  ];

  return (
    <SiteLayout route={route}>
      {/* Hero 工业机械仪器总览面板 */}
      <section className="instrument-panel flex flex-col gap-4 p-5 sm:p-7">
        <div className="flex flex-col gap-2">
          <div className="instrument-badge inline-flex w-fit items-center gap-1.5 px-2 py-0.5 text-[11px] font-medium text-studio-muted">
            <Film className="h-3 w-3" strokeWidth={1.75} />
            <span>{t('web.films_hero_eyebrow')}</span>
          </div>
          <h1 className="text-2xl font-semibold tracking-[-0.025em] text-studio-fg sm:text-3xl">
            {t('web.films_hero_title')}
          </h1>
          <p className="max-w-[740px] text-xs leading-relaxed text-studio-muted sm:text-[13.5px]">
            {t('web.films_hero_subtitle')}
          </p>
        </div>

        {/* 数量概览微徽标 */}
        <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
          <span className="instrument-badge font-mono-nums px-2.5 py-1 text-studio-fg">
            {t('web.films_stat_negatives', { count: CATALOG_GROUPS.negatives.length })}
          </span>
          <span className="instrument-badge font-mono-nums px-2.5 py-1 text-studio-fg">
            {t('web.films_stat_reversals', { count: CATALOG_GROUPS.reversals.length })}
          </span>
          <span className="instrument-badge font-mono-nums px-2.5 py-1 text-studio-fg">
            {t('web.films_stat_bw', { count: CATALOG_GROUPS.bwNegatives.length })}
          </span>
          <span className="instrument-badge font-mono-nums px-2.5 py-1 text-studio-fg">
            {t('web.films_stat_papers', { count: CATALOG_GROUPS.allPapersAndPrint.length })}
          </span>
        </div>

        <InstrumentDivider />

        {/* 交互式筛选栏：品类用底部 CNC 刻线 + 2px 正红短标尺杠，厂商用 CNC 凹槽分段选择器 */}
        <div className="flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between">
          <div className="flex flex-wrap items-center gap-1">
            <span className="mr-1 text-[11px] font-medium text-studio-muted">
              {t('web.films_filter_category')}
            </span>
            {categoryOptions.map((opt) => {
              const active = category === opt.value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  onClick={() => setCategory(opt.value)}
                  className={`relative h-[28px] rounded-control px-2.5 text-[11.5px] font-medium transition-colors cursor-pointer ${
                    active
                      ? 'text-studio-fg font-semibold'
                      : 'text-studio-muted hover:bg-studio-hover hover:text-studio-fg'
                  }`}
                >
                  <span>{opt.label}</span>
                  {active && (
                    <span
                      aria-hidden="true"
                      className="absolute bottom-0 left-2 right-2 h-[2px] rounded-full bg-studio-accent-red"
                    />
                  )}
                </button>
              );
            })}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[11px] font-medium text-studio-muted">
              {t('web.films_filter_brand')}
            </span>
            <div className="instrument-recessed inline-flex items-center p-[2px]">
              {brandOptions.map((opt) => {
                const active = brand === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    onClick={() => setBrand(opt.value)}
                    className={`h-[24px] rounded-segment px-2.5 text-[11.5px] font-medium transition-colors cursor-pointer ${
                      active
                        ? 'instrument-keycap-active text-studio-fg'
                        : 'text-studio-muted hover:text-studio-fg'
                    }`}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>
        </div>
      </section>

      {/* 分组卡片列表 */}
      {sections.length === 0 ? (
        <div className="instrument-panel p-8 text-center text-xs text-studio-muted">
          {t('web.films_filter_empty')}
        </div>
      ) : (
        sections.map((section) => (
          <section key={section.id} className="instrument-panel flex flex-col gap-3.5 p-5 sm:p-6">
            <div className="flex items-center justify-between gap-2">
              <h2 className="text-sm font-semibold tracking-[-0.01em] text-studio-fg sm:text-[15px]">
                {section.title}
              </h2>
              <span className="instrument-badge font-mono-nums px-2 py-0.5 text-[11px] text-studio-muted">
                {section.filtered.length}
              </span>
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
              {section.filtered.map((stock) => (
                <StockCard key={stock.id} stock={stock} />
              ))}
            </div>
          </section>
        ))
      )}

      {/* 底部商标与数据合规声明 */}
      <section className="instrument-panel flex flex-col gap-2.5 p-5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg">
            <Scale className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
            <span>{t('web.stock_compliance_heading')}</span>
          </div>
          <a
            href={aboutPath(locale)}
            className="inline-flex items-center gap-1 text-xs font-medium text-studio-fg no-underline hover:underline"
          >
            <BookOpen className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
            <span>{t('web.stock_view_full_about')}</span>
          </a>
        </div>
        <p className="text-[11.5px] leading-relaxed text-studio-muted">
          {t('about.trademarks_body')}
        </p>
        <p className="text-[11.5px] leading-relaxed text-studio-muted">
          {t('web.stock_d27_notice')}
        </p>
      </section>
    </SiteLayout>
  );
}
