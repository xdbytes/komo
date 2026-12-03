/**
 * 全站双语路由表与路径辅助函数（W4 / WEB-05 / D-42）：
 * - 共 76 个静态预渲染路由（默认中文无前缀，英文挂载于 `/en/`）：
 *   - 暗房入口（2）：`/`、`/en/`
 *   - 胶片与相纸总览（2）：`/films/`、`/en/films/`
 *   - 34 款单品双语落地页（68）：`/films/<id>/`、`/en/films/<id>/`
 *   - 按 OS 导流下载页（2）：`/download/`、`/en/download/`
 *   - 独立合规关于页（2）：`/about/`、`/en/about/`
 */

import { CATALOG_BY_ID, CATALOG_STOCKS } from '../data/catalog.generated';
import type { CatalogStock } from '../data/catalog.generated';
import type { LocaleCode } from '../i18n/generated';

export type AppRoute =
  | { readonly kind: 'darkroom'; readonly locale: LocaleCode }
  | { readonly kind: 'films'; readonly locale: LocaleCode }
  | { readonly kind: 'stock'; readonly locale: LocaleCode; readonly stockId: string }
  | { readonly kind: 'download'; readonly locale: LocaleCode }
  | { readonly kind: 'about'; readonly locale: LocaleCode };

export function darkroomPath(locale: LocaleCode): string {
  return locale === 'en' ? '/en/' : '/';
}

export function filmsPath(locale: LocaleCode): string {
  return locale === 'en' ? '/en/films/' : '/films/';
}

export function stockPath(locale: LocaleCode, stockId: string): string {
  return locale === 'en' ? `/en/films/${stockId}/` : `/films/${stockId}/`;
}

export function downloadPath(locale: LocaleCode): string {
  return locale === 'en' ? '/en/download/' : '/download/';
}

export function aboutPath(locale: LocaleCode): string {
  return locale === 'en' ? '/en/about/' : '/about/';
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

/** 将任意 pathname 解析为类型安全路由（兼容有无尾部斜杠与 `/index.html`）。 */
export function parseRoute(rawPathname: string): AppRoute {
  let clean = (rawPathname || '/').split('?')[0].split('#')[0];
  if (clean.endsWith('/index.html')) {
    clean = clean.slice(0, -'index.html'.length);
  }
  const segments = clean.split('/').filter(Boolean);

  let locale: LocaleCode = 'zh-CN';
  let rest = segments;
  if (segments[0] === 'en') {
    locale = 'en';
    rest = segments.slice(1);
  } else if (segments[0] === 'zh') {
    locale = 'zh-CN';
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

/** 供 SSG 预渲染与 sitemap.xml 消费的全部 76 个规范静态路由。 */
export function getAllStaticRoutes(): AppRoute[] {
  const routes: AppRoute[] = [
    { kind: 'darkroom', locale: 'en' },
    { kind: 'darkroom', locale: 'zh-CN' },
    { kind: 'films', locale: 'en' },
    { kind: 'films', locale: 'zh-CN' },
    { kind: 'download', locale: 'en' },
    { kind: 'download', locale: 'zh-CN' },
    { kind: 'about', locale: 'en' },
    { kind: 'about', locale: 'zh-CN' },
  ];

  for (const stock of CATALOG_STOCKS) {
    routes.push({ kind: 'stock', locale: 'en', stockId: stock.id });
    routes.push({ kind: 'stock', locale: 'zh-CN', stockId: stock.id });
  }

  return routes;
}
