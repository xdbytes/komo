/**
 * 全站 7 语种路由表与路径辅助函数（W4 / WEB-05 / D-42）：
 * - 支持中（默认无前缀 `/`）、英（`/en/`）、韩（`/ko/`）、俄（`/ru/`）、德（`/de/`）、西（`/es/`）、日（`/ja/`）；
 * - 共 38 × 7 = 266 个静态预渲染路由：
 *   - 暗房入口（7）：`/`、`/en/`、`/ko/`、`/ru/`、`/de/`、`/es/`、`/ja/`
 *   - 胶片与相纸总览（7）：`/films/` 及 6 个语言前缀路径
 *   - 34 款单品落地页（238）：`/films/<id>/` 及 6 个语言前缀路径
 *   - 按 OS 导流下载页（7）：`/download/` 及 6 个语言前缀路径
 *   - 独立合规关于页（7）：`/about/` 及 6 个语言前缀路径
 */

import { CATALOG_BY_ID, CATALOG_STOCKS } from '../data/catalog.generated';
import type { CatalogStock } from '../data/catalog.generated';
import { getLocaleMeta, LOCALE_CODES } from '../i18n';
import type { LocaleCode } from '../i18n/generated';

export type AppRoute =
  | { readonly kind: 'darkroom'; readonly locale: LocaleCode }
  | { readonly kind: 'films'; readonly locale: LocaleCode }
  | { readonly kind: 'stock'; readonly locale: LocaleCode; readonly stockId: string }
  | { readonly kind: 'download'; readonly locale: LocaleCode }
  | { readonly kind: 'about'; readonly locale: LocaleCode };

function withLocalePrefix(locale: LocaleCode, path: string): string {
  const prefix = getLocaleMeta(locale).urlPrefix;
  if (!prefix) return path;
  return path === '/' ? `/${prefix}/` : `/${prefix}${path}`;
}

export function darkroomPath(locale: LocaleCode): string {
  return withLocalePrefix(locale, '/');
}

export function filmsPath(locale: LocaleCode): string {
  return withLocalePrefix(locale, '/films/');
}

export function stockPath(locale: LocaleCode, stockId: string): string {
  return withLocalePrefix(locale, `/films/${stockId}/`);
}

export function downloadPath(locale: LocaleCode): string {
  return withLocalePrefix(locale, '/download/');
}

export function aboutPath(locale: LocaleCode): string {
  return withLocalePrefix(locale, '/about/');
}

/** Spektrum 官网地址（简体中文进根域，其余语言进英文页）。 */
export function websiteUrl(locale: LocaleCode): string {
  return locale === 'zh-CN' ? 'https://spektrum.cam/' : 'https://spektrum.cam/en/';
}

export function tryStockPath(locale: LocaleCode, stock: Pick<CatalogStock, 'id' | 'kind'>): string {
  const base = darkroomPath(locale);
  if (stock.kind === 'paper' || stock.kind === 'print_film' || stock.kind === 'bw_paper') {
    return `${base}?paper=${encodeURIComponent(stock.id)}`;
  }
  return `${base}?stock=${encodeURIComponent(stock.id)}`;
}

export function routePath(route: AppRoute): string {
  switch (route.kind) {
    case 'darkroom':
      return darkroomPath(route.locale);
    case 'films':
      return filmsPath(route.locale);
    case 'stock':
      return stockPath(route.locale, route.stockId);
    case 'download':
      return downloadPath(route.locale);
    case 'about':
      return aboutPath(route.locale);
  }
}

export function counterpartPath(route: AppRoute, targetLocale: LocaleCode): string {
  return routePath({ ...route, locale: targetLocale });
}

const URL_PREFIX_TO_LOCALE: Record<string, LocaleCode> = {
  zh: 'zh-CN',
  en: 'en',
  ko: 'ko',
  ru: 'ru',
  de: 'de',
  es: 'es',
  ja: 'ja',
};

/** 判断 pathname 是否带有显式语言前缀（如 `/en/`、`/ko/`、`/zh/`）。 */
export function hasExplicitLocalePrefix(rawPathname: string): boolean {
  const clean = (rawPathname || '/').split('?')[0].split('#')[0];
  const first = clean.split('/').filter(Boolean)[0];
  return Boolean(first && first in URL_PREFIX_TO_LOCALE);
}

/** 将任意 pathname 解析为类型安全路由（兼容有无尾部斜杠与 `/index.html`）。 */
export function parseRoute(rawPathname: string): AppRoute {
  let clean = (rawPathname || '/').split('?')[0].split('#')[0];
  if (clean.endsWith('/index.html')) {
    clean = clean.slice(0, -'index.html'.length);
  }
  const segments = clean.split('/').filter(Boolean);

  let locale: LocaleCode = 'zh-CN';
  let rest = segments;
  if (segments[0] && segments[0] in URL_PREFIX_TO_LOCALE) {
    locale = URL_PREFIX_TO_LOCALE[segments[0]];
    rest = segments.slice(1);
  }

  if (rest.length === 0) {
    return { kind: 'darkroom', locale };
  }
  if (rest[0] === 'films') {
    if (rest.length === 1) {
      return { kind: 'films', locale };
    }
    if (rest.length === 2 && CATALOG_BY_ID.has(rest[1])) {
      return { kind: 'stock', locale, stockId: rest[1] };
    }
    return { kind: 'films', locale };
  }
  if (rest[0] === 'download') {
    return { kind: 'download', locale };
  }
  if (rest[0] === 'about') {
    return { kind: 'about', locale };
  }

  return { kind: 'darkroom', locale };
}

/** 供 SSG 预渲染与 sitemap.xml 消费的全部 266 个规范静态路由。 */
export function getAllStaticRoutes(): AppRoute[] {
  const routes: AppRoute[] = [];
  for (const locale of LOCALE_CODES) {
    routes.push({ kind: 'darkroom', locale });
    routes.push({ kind: 'films', locale });
    routes.push({ kind: 'download', locale });
    routes.push({ kind: 'about', locale });
    for (const stock of CATALOG_STOCKS) {
      routes.push({ kind: 'stock', locale, stockId: stock.id });
    }
  }
  return routes;
}
