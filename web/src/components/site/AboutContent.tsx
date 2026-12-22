/**
 * 「关于 Komo」共享合规内容组件（SIM-06 / D-27 / AGENTS.md 底线 3 / D-42）：
 * - 复用于独立静态页 `/about/`（含 `/zh/about/`）与暗房内 `AboutDialog`；
 * - 完整列出：
 *   1. 版本号与 GPL-3.0-or-later 开源许可 + PRV-01 隐私承诺；
 *   2. rawler 0.8.0（LGPL-2.1，依第 3 条改按 GPL-3.0-or-later）完整许可证原文与 vendor/rawler-0.8.0 CR3 补丁说明；
 *   3. SIM-06 商标声明与 D-27 胶片数据「保留所有权利」声明；
 *   4. 引擎所用公开数据与标准的出处（CIE 数表、ANSI IT2.18；D-25 / D-26）；
 *   5. 按桌面端 6 大品类分组（彩色负片 12 / 彩色正片 6 / 彩色相纸 5 / 电影正片 1 / 黑白负片 3 / 黑白相纸 2）列出全部 29 款官方手册出处。
 */

import {
  BookOpen,
  ChevronDown,
  Database,
  ExternalLink,
  FileCode2,
  Globe,
  Scale,
  ShieldCheck,
} from 'lucide-react';
import {
  APP_VERSION,
  CATALOG_GROUPS,
  CATALOG_STOCKS,
} from '../../data/catalog.generated';
import type { CatalogSource, CatalogStock } from '../../data/catalog.generated';
import { RAWLER_LGPL_2_1_TEXT, RAWLER_VERSION } from '../../data/licenses.generated';
import { useI18n } from '../../i18n';
import type { LocaleKey } from '../../i18n';
import { stockPath, websiteUrl } from '../../routing/routes';
import { BrandIcon } from '../ui/BrandIcon';
import { InstrumentDivider } from '../ui/Glass';

/**
 * 与桌面端 `crates/komo-desktop/src/editor/about.rs::format_source_line` 保持 1:1 一致。
 */
export function formatSourceLine(
  source: CatalogSource,
  t: (key: LocaleKey, vars?: Record<string, string | number>) => string,
): string {
  const parts: string[] = [];
  if (source.publication) parts.push(source.publication);
  if (source.title) parts.push(source.title);
  if (source.edition) parts.push(source.edition);
  if (source.publisher) parts.push(source.publisher);
  const base = parts.join(' · ');

  if (source.usedFor.length > 0 && source.usedFor.every((u) => u === 'lens_filter')) {
    return t('about.source_lens_filter_line', { source: base });
  }

  const isTemplateOnly =
    source.usedFor.length > 0 && source.usedFor.every((u) => u.endsWith('_template'));
  if (!isTemplateOnly) return base;

  const hasMtf = source.usedFor.includes('mtf_template');
  const hasOther = source.usedFor.some((u) => u !== 'mtf_template');
  if (hasMtf && !hasOther) return t('about.source_mtf_template_line', { source: base });
  if (hasMtf && hasOther) return t('about.source_dye_mtf_template_line', { source: base });
  return t('about.source_template_line', { source: base });
}

export function AboutContent({ compact = false }: { compact?: boolean }) {
  const { locale, t } = useI18n();

  const groups: { title: string; stocks: readonly CatalogStock[] }[] = [
    {
      title: t('about.group_negatives', { count: CATALOG_GROUPS.negatives.length }),
      stocks: CATALOG_GROUPS.negatives,
    },
    {
      title: t('about.group_reversals', { count: CATALOG_GROUPS.reversals.length }),
      stocks: CATALOG_GROUPS.reversals,
    },
    {
      title: t('about.group_papers', { count: CATALOG_GROUPS.papers.length }),
      stocks: CATALOG_GROUPS.papers,
    },
    {
      title: t('about.group_print_films', { count: CATALOG_GROUPS.printFilms.length }),
      stocks: CATALOG_GROUPS.printFilms,
    },
    {
      title: t('about.group_bw_negatives', { count: CATALOG_GROUPS.bwNegatives.length }),
      stocks: CATALOG_GROUPS.bwNegatives,
    },
    {
      title: t('about.group_bw_papers', { count: CATALOG_GROUPS.bwPapers.length }),
      stocks: CATALOG_GROUPS.bwPapers,
    },
  ];

  // 引擎所用公开数据与标准的出处：名称、引用（可多条）、用途。与桌面端 about.rs 的 `data_sources` 一一对应。
  const dataSources: { name: string; cites: string[]; usage: string }[] = [
    {
      name: t('about.data_cie_name'),
      cites: [t('about.data_cie_cmf'), t('about.data_cie_d65'), t('about.data_cie_d55')],
      usage: t('about.data_cie_usage'),
    },
    {
      name: t('about.data_ansi_name'),
      cites: [],
      usage: t('about.data_ansi_usage'),
    },
    {
      name: t('about.data_interlayer_name'),
      cites: [t('about.data_interlayer_patents'), t('about.data_interlayer_adx')],
      usage: t('about.data_interlayer_usage'),
    },
  ];

  return (
    <div className={`flex flex-col ${compact ? 'gap-4' : 'gap-5'}`}>
      {/* 品牌与版本头卡 */}
      <section className={`${compact ? 'instrument-section p-4' : 'instrument-panel p-5 sm:p-6'}`}>
        <div className="flex flex-col gap-4 sm:flex-row sm:items-start">
          <BrandIcon
            size={compact ? 48 : 56}
            className="rounded-[6px]"
          />
          <div className="flex min-w-0 flex-1 flex-col gap-1.5">
            <div className="flex flex-wrap items-center gap-2">
              {compact ? (
                <h2 className="text-base font-semibold tracking-[-0.015em] text-studio-fg">
                  Komo
                </h2>
              ) : (
                <h1 className="text-xl font-semibold tracking-[-0.02em] text-studio-fg sm:text-2xl">
                  {t('about.title')}
                </h1>
              )}
              <span className="instrument-badge font-mono-nums px-2 py-0.5 text-[11px] text-studio-muted">
                {t('about.version', { version: APP_VERSION })}
              </span>
              <span className="instrument-badge font-mono-nums px-2 py-0.5 text-[11px] text-studio-muted">
                GPL-3.0-or-later
              </span>
            </div>
            <p className="text-xs leading-relaxed text-studio-fg/90 sm:text-[13px]">
              {t('about.subtitle')}
            </p>
            <p className="text-xs leading-relaxed text-studio-muted">
              {t('web.about_web_license_body')}
            </p>
            <div className="pt-1">
              <a
                href={websiteUrl(locale)}
                target="_blank"
                rel="noopener noreferrer"
                title={t('command.website_tooltip')}
                className="instrument-keycap inline-flex h-[26px] items-center gap-1.5 rounded-control px-2.5 text-xs font-medium text-studio-fg no-underline"
              >
                <Globe className="h-3 w-3 text-studio-muted" strokeWidth={1.75} />
                <span>{t('command.visit_website')}</span>
              </a>
            </div>
          </div>
        </div>
      </section>

      {/* 商标声明（SIM-06）与胶片数据版权（D-27） */}
      <div className={`grid grid-cols-1 gap-3.5 ${compact ? '' : 'md:grid-cols-2'}`}>
        <section className={`${compact ? 'instrument-section p-3.5' : 'instrument-panel p-5'} flex flex-col gap-2`}>
          <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg">
            <Scale className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <span>{t('about.trademarks_title')}</span>
          </div>
          <p className="text-xs leading-relaxed text-studio-muted">
            {t('about.trademarks_body')}
          </p>
        </section>

        <section className={`${compact ? 'instrument-section p-3.5' : 'instrument-panel p-5'} flex flex-col gap-2`}>
          <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg">
            <ShieldCheck className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <span>{t('web.about_d27_heading')}</span>
          </div>
          <p className="text-xs leading-relaxed text-studio-muted">
            {t('web.about_d27_body')}
          </p>
        </section>
      </div>

      {/* rawler 0.8.0（LGPL-2.1 → GPL-3.0-or-later）与 CR3 最小补丁说明（底线 3） */}
      <section className={`${compact ? 'instrument-section p-3.5' : 'instrument-panel p-5'} flex flex-col gap-3`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 text-xs font-semibold text-studio-fg sm:text-[13px]">
            <FileCode2 className="h-4 w-4 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <span>{t('web.about_rawler_heading')}</span>
          </div>
          <span className="instrument-badge font-mono-nums px-2 py-0.5 text-[10.5px] text-studio-muted">
            rawler {RAWLER_VERSION} · LGPL-2.1 → GPL-3.0-or-later
          </span>
        </div>

        <p className="text-xs leading-relaxed text-studio-muted">
          {t('web.about_rawler_body')}
        </p>

        <div className="instrument-recessed flex flex-col gap-1.5 p-3">
          <div className="text-[11.5px] font-semibold text-studio-fg">
            {t('web.about_rawler_patch_title')}
          </div>
          <p className="text-[11.5px] leading-relaxed text-studio-muted">
            {t('web.about_rawler_patch_body')}
          </p>
        </div>

        {/* 原生 <details> 确保禁用 JS 时仍可完整阅读 LGPL-2.1 许可证全文 */}
        <details className="instrument-recessed group overflow-hidden">
          <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-3 py-2 text-xs font-medium text-studio-fg transition-colors hover:bg-studio-hover">
            <span>{t('web.about_rawler_license_toggle')}</span>
            <ChevronDown
              className="h-3.5 w-3.5 shrink-0 text-studio-muted transition-transform group-open:rotate-180"
              strokeWidth={1.75}
            />
          </summary>
          <InstrumentDivider />
          <pre className="studio-scroll max-h-[360px] overflow-auto p-3.5 font-mono text-[10.5px] leading-relaxed text-studio-muted whitespace-pre-wrap break-words">
            {RAWLER_LGPL_2_1_TEXT}
          </pre>
        </details>
      </section>

      {/* 引擎所用公开数据与标准的出处（D-25 / D-26，与桌面端 about.rs 1:1 对齐） */}
      <section className={`${compact ? 'flex flex-col gap-3' : 'instrument-panel flex flex-col gap-4 p-5 sm:p-6'}`}>
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center gap-2">
            <Database className="h-4 w-4 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <h2 className="text-sm font-semibold text-studio-fg sm:text-[15px]">
              {t('about.data_title')}
            </h2>
          </div>
          <p className="text-xs leading-relaxed text-studio-muted">{t('about.data_intro')}</p>
        </div>

        <div className="flex flex-col gap-2">
          {dataSources.map((item) => (
            <div key={item.name} className="instrument-section flex flex-col gap-1.5 px-3.5 py-2.5">
              <div className="text-[13px] font-medium text-studio-fg">{item.name}</div>
              <div className="flex flex-col gap-1">
                {item.cites.map((cite) => (
                  <div key={cite} className="break-words text-[11.5px] leading-relaxed text-studio-muted">
                    {cite}
                  </div>
                ))}
                <div className="text-[11px] leading-relaxed text-studio-muted opacity-80">{item.usage}</div>
              </div>
            </div>
          ))}
        </div>
      </section>

      {/* 全部 29 款胶片与相纸官方手册出处清单（与桌面端 about.rs 1:1 对齐） */}
      <section className={`${compact ? 'flex flex-col gap-3' : 'instrument-panel flex flex-col gap-4 p-5 sm:p-6'}`}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <BookOpen className="h-4 w-4 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <h2 className="text-sm font-semibold text-studio-fg sm:text-[15px]">
              {t('about.sources_title', { count: CATALOG_STOCKS.length })}
            </h2>
          </div>
          <span className="instrument-badge font-mono-nums px-2 py-0.5 text-[10.5px] text-studio-muted">
            FilmStock format = 4
          </span>
        </div>

        <div className="flex flex-col gap-5">
          {groups.map((group) => (
            <div key={group.title} className="flex flex-col gap-2">
              <h3 className="text-[11px] font-semibold tracking-[0.02em] text-studio-muted">
                {group.title}
              </h3>
              <div className="flex flex-col gap-2">
                {group.stocks.map((stock) => (
                  <div
                    key={stock.id}
                    className="instrument-section flex flex-col gap-1.5 px-3.5 py-2.5"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <a
                        href={stockPath(locale, stock.id)}
                        className="inline-flex items-center gap-1 text-[13px] font-medium text-studio-fg no-underline transition-opacity hover:opacity-80"
                      >
                        <span>{stock.name}</span>
                        <ExternalLink className="h-3 w-3 text-studio-muted" strokeWidth={1.75} />
                      </a>
                      <span className="instrument-badge font-mono-nums px-1.5 py-0.5 text-[10.5px] text-studio-muted">
                        {stock.id} · {stock.dataVersion}
                      </span>
                    </div>

                    <div className="flex flex-col gap-1">
                      {stock.sources.map((src, idx) => (
                        <div key={`${stock.id}-${idx}`} className="flex flex-col gap-0.5">
                          <div className="text-[11.5px] leading-relaxed text-studio-muted">
                            {formatSourceLine(src, t)}
                          </div>
                          {src.copyright && (
                            <div className="text-[10.5px] text-studio-tertiary">
                              {src.copyright}
                            </div>
                          )}
                        </div>
                      ))}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
