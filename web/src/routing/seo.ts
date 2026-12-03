/**
 * 全站 SEO 元信息与 JSON-LD 结构化数据生成（W4 / WEB-05 / D-42 补充二）：
 * - 通过构建期环境变量 `VITE_SITE_URL`（默认占位 `https://spektrum.example`）生成全部
 *   `canonical`、`hreflang`、`og:url` 与 JSON-LD 绝对链接；
 * - 零第三方 CDN 依赖，全部内联结构化 JSON-LD 严格兼容 `script-src 'self' 'wasm-unsafe-eval'` CSP。
 */

import { APP_VERSION, CATALOG_BY_ID, CATALOG_STOCKS } from '../data/catalog.generated';
import { getLocaleMeta, LOCALE_OPTIONS, translate } from '../i18n';
import type { LocaleCode } from '../i18n';
import type { AppRoute } from './routes';
import { counterpartPath, filmsPath, routePath, stockPath } from './routes';

export const DEFAULT_SITE_URL = 'https://spektrum.example';

export function normalizeSiteUrl(raw?: string | null): string {
  const trimmed = (raw || '').trim();
  if (!trimmed) return DEFAULT_SITE_URL;
  return trimmed.replace(/\/+$/, '');
}

export interface SeoMeta {
  readonly lang: LocaleCode;
  readonly title: string;
  readonly description: string;
  readonly canonical: string;
  readonly hreflangs: ReadonlyArray<{ readonly lang: LocaleCode; readonly href: string }>;
  readonly hreflangDefault: string;
  readonly ogType: 'website' | 'article';
  readonly ogLocale: string;
  readonly ogLocaleAlternates: readonly string[];
  readonly jsonLd: Record<string, unknown>;
}

export function buildSeoMeta(route: AppRoute, rawSiteUrl?: string | null): SeoMeta {
  const siteUrl = normalizeSiteUrl(rawSiteUrl);
  const locale = route.locale;
  const path = routePath(route);
  const canonical = `${siteUrl}${path}`;
  const hreflangs = LOCALE_OPTIONS.map((opt) => ({
    lang: opt.code,
    href: `${siteUrl}${counterpartPath(route, opt.code)}`,
  }));
  const hreflangDefault = `${siteUrl}${counterpartPath(route, 'zh-CN')}`;
  const ogLocale = getLocaleMeta(locale).ogLocale;
  const ogLocaleAlternates = LOCALE_OPTIONS.filter((opt) => opt.code !== locale).map(
    (opt) => opt.ogLocale,
  );

  const softwareAppLd = {
    '@context': 'https://schema.org',
    '@type': 'SoftwareApplication',
    name: 'Spektrum',
    applicationCategory: 'PhotographyApplication',
    operatingSystem: 'macOS, Windows, Linux, WebGPU Browser',
    softwareVersion: APP_VERSION,
    license: 'https://www.gnu.org/licenses/gpl-3.0.html',
    url: canonical,
    inLanguage: locale,
    offers: {
      '@type': 'Offer',
      price: '0',
      priceCurrency: 'USD',
    },
    description: translate(locale, 'web.seo_home_desc'),
  };

  switch (route.kind) {
    case 'darkroom':
      return {
        lang: locale,
        title: translate(locale, 'web.seo_home_title'),
        description: translate(locale, 'web.seo_home_desc'),
        canonical,
        hreflangs,
        hreflangDefault,
        ogType: 'website',
        ogLocale,
        ogLocaleAlternates,
        jsonLd: softwareAppLd,
      };

    case 'films':
      return {
        lang: locale,
        title: translate(locale, 'web.seo_films_title'),
        description: translate(locale, 'web.seo_films_desc'),
        canonical,
        hreflangs,
        hreflangDefault,
        ogType: 'website',
        ogLocale,
        ogLocaleAlternates,
        jsonLd: {
          '@context': 'https://schema.org',
          '@type': 'CollectionPage',
          name: translate(locale, 'web.films_hero_title'),
          description: translate(locale, 'web.seo_films_desc'),
          url: canonical,
          inLanguage: locale,
          mainEntity: {
            '@type': 'ItemList',
            numberOfItems: CATALOG_STOCKS.length,
            itemListElement: CATALOG_STOCKS.map((stock, idx) => ({
              '@type': 'ListItem',
              position: idx + 1,
              name: stock.name,
              url: `${siteUrl}${stockPath(locale, stock.id)}`,
            })),
          },
        },
      };

    case 'stock': {
      const stock = CATALOG_BY_ID.get(route.stockId) ?? CATALOG_STOCKS[0];
      const primary = stock.sources[0];
      const title = translate(locale, 'web.seo_stock_title', { name: stock.name });
      const description = translate(locale, 'web.seo_stock_desc', {
        name: stock.name,
        publisher: primary?.publisher ?? stock.brand,
        pub: primary?.publication ?? stock.id,
      });

      return {
        lang: locale,
        title,
        description,
        canonical,
        hreflangs,
        hreflangDefault,
        ogType: 'article',
        ogLocale,
        ogLocaleAlternates,
        jsonLd: {
          '@context': 'https://schema.org',
          '@graph': [
            {
              '@type': 'TechArticle',
              headline: title,
              name: stock.name,
              description,
              url: canonical,
              inLanguage: locale,
              dateModified: stock.dataVersion,
              about: {
                '@type': 'Thing',
                name: stock.name,
              },
              citation: stock.sources.map((src) => ({
                '@type': 'CreativeWork',
                name: src.title || src.publication,
                identifier: src.publication,
                publisher: src.publisher,
                datePublished: src.edition,
                url: src.url || undefined,
              })),
            },
            {
              '@type': 'BreadcrumbList',
              itemListElement: [
                {
                  '@type': 'ListItem',
                  position: 1,
                  name: 'Spektrum',
                  item: `${siteUrl}${counterpartPath({ kind: 'darkroom', locale }, locale)}`,
                },
                {
                  '@type': 'ListItem',
                  position: 2,
                  name: translate(locale, 'web.nav_films'),
                  item: `${siteUrl}${filmsPath(locale)}`,
                },
                {
                  '@type': 'ListItem',
                  position: 3,
                  name: stock.name,
                  item: canonical,
                },
              ],
            },
          ],
        },
      };
    }

    case 'download':
      return {
        lang: locale,
        title: translate(locale, 'web.seo_download_title'),
        description: translate(locale, 'web.seo_download_desc'),
        canonical,
        hreflangs,
        hreflangDefault,
        ogType: 'website',
        ogLocale,
        ogLocaleAlternates,
        jsonLd: {
          ...softwareAppLd,
          description: translate(locale, 'web.seo_download_desc'),
        },
      };

    case 'about':
      return {
        lang: locale,
        title: translate(locale, 'web.seo_about_title'),
        description: translate(locale, 'web.seo_about_desc'),
        canonical,
        hreflangs,
        hreflangDefault,
        ogType: 'website',
        ogLocale,
        ogLocaleAlternates,
        jsonLd: {
          '@context': 'https://schema.org',
          '@type': 'AboutPage',
          name: translate(locale, 'web.seo_about_title'),
          description: translate(locale, 'web.seo_about_desc'),
          url: canonical,
          inLanguage: locale,
        },
      };
  }
}

export function escapeHtmlAttr(value: string): string {
  return value
    .replaceAll('&', '&amp;')
    .replaceAll('"', '&quot;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;');
}

export function escapeHtmlText(value: string): string {
  return value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
}

export function safeJsonLdString(data: Record<string, unknown>): string {
  return JSON.stringify(data).replaceAll('<', '\\u003c').replaceAll('>', '\\u003e');
}

/** 渲染注入 `<head>` 的全部语义化 SEO 标签（供 SSG 脚本写入全部 266 个静态 HTML）。 */
export function renderSeoHeadTags(meta: SeoMeta): string {
  return [
    `<title>${escapeHtmlText(meta.title)}</title>`,
    `<meta name="description" content="${escapeHtmlAttr(meta.description)}" />`,
    `<link rel="icon" type="image/svg+xml" href="/favicon.svg" />`,
    `<link rel="canonical" href="${escapeHtmlAttr(meta.canonical)}" />`,
    ...meta.hreflangs.map(
      (h) => `<link rel="alternate" hreflang="${h.lang}" href="${escapeHtmlAttr(h.href)}" />`,
    ),
    `<link rel="alternate" hreflang="x-default" href="${escapeHtmlAttr(meta.hreflangDefault)}" />`,
    `<meta property="og:type" content="${meta.ogType}" />`,
    `<meta property="og:site_name" content="Spektrum" />`,
    `<meta property="og:title" content="${escapeHtmlAttr(meta.title)}" />`,
    `<meta property="og:description" content="${escapeHtmlAttr(meta.description)}" />`,
    `<meta property="og:url" content="${escapeHtmlAttr(meta.canonical)}" />`,
    `<meta property="og:locale" content="${meta.ogLocale}" />`,
    ...meta.ogLocaleAlternates.map(
      (alt) => `<meta property="og:locale:alternate" content="${alt}" />`,
    ),
    `<meta name="twitter:card" content="summary" />`,
    `<meta name="twitter:title" content="${escapeHtmlAttr(meta.title)}" />`,
    `<meta name="twitter:description" content="${escapeHtmlAttr(meta.description)}" />`,
    `<script type="application/ld+json">${safeJsonLdString(meta.jsonLd)}</script>`,
  ].join('\n    ');
}
