/**
 * Vite 构建期静态预渲染（SSG）入口（W4 / WEB-05 / D-42）：
 * - 使用 `react-dom/server` 的 `renderToStaticMarkup` 将全部 76 个路由渲染为纯静态 HTML；
 * - 静态内容页（`/films/`、`/films/<id>/`、`/download/`、`/about/` 及其 `/zh/...`）完整输出语义化内容与双向内链，
 *   禁用 JS 下 100% 可读、可切换语言、可查阅全部 34 款手册出处与 rawler LGPL-2.1 许可证原文；
 * - 暗房入口（`/` 与 `/zh/`）输出克制语义化首屏与 `<noscript>` 引导，客户端无闪烁接管完整暗房或移动端引导页。
 */

import { renderToStaticMarkup } from 'react-dom/server';
import { CATALOG_BY_ID } from './data/catalog.generated';
import { I18nProvider, translate } from './i18n';
import { AboutPage } from './pages/AboutPage';
import { DownloadPage } from './pages/DownloadPage';
import { FilmsPage } from './pages/FilmsPage';
import { StockDetailPage } from './pages/StockDetailPage';
import type { AppRoute } from './routing/routes';
import {
  aboutPath,
  counterpartPath,
  downloadPath,
  filmsPath,
  getAllStaticRoutes,
  routePath,
} from './routing/routes';
import { buildSeoMeta, normalizeSiteUrl, renderSeoHeadTags } from './routing/seo';

export { CATALOG_BY_ID, counterpartPath, getAllStaticRoutes, normalizeSiteUrl, routePath };

function DarkroomStaticShell({ route }: { route: AppRoute }) {
  const locale = route.locale;
  return (
    <div className="studio-backdrop flex min-h-screen w-full flex-col items-center justify-center px-4 py-10 text-studio-fg">
      <div className="glass-pane flex w-full max-w-[520px] flex-col items-center gap-3 p-6 text-center">
        <img
          src="/favicon.svg"
          alt="Spektrum"
          width={48}
          height={48}
          className="rounded-[12px]"
        />
        <h1 className="text-lg font-semibold tracking-[-0.015em] text-studio-fg">
          {translate(locale, 'web.seo_home_title')}
        </h1>
        <p className="text-xs leading-relaxed text-studio-muted">
          {translate(locale, 'web.seo_home_desc')}
        </p>
        <div className="mt-1 flex flex-wrap items-center justify-center gap-3 text-xs">
          <a
            href={filmsPath(locale)}
            className="text-studio-fg underline-offset-4 hover:underline"
          >
            {translate(locale, 'web.nav_films')}
          </a>
          <a
            href={downloadPath(locale)}
            className="text-studio-fg underline-offset-4 hover:underline"
          >
            {translate(locale, 'web.nav_download')}
          </a>
          <a
            href={aboutPath(locale)}
            className="text-studio-fg underline-offset-4 hover:underline"
          >
            {translate(locale, 'web.nav_about')}
          </a>
        </div>
      </div>
    </div>
  );
}

export function renderStaticRoute(route: AppRoute, rawSiteUrl?: string | null) {
  const meta = buildSeoMeta(route, rawSiteUrl);
  const headTags = renderSeoHeadTags(meta);

  let element: React.ReactElement;
  switch (route.kind) {
    case 'films':
      element = (
        <I18nProvider initialLocale={route.locale}>
          <FilmsPage route={route} />
        </I18nProvider>
      );
      break;
    case 'stock':
      element = (
        <I18nProvider initialLocale={route.locale}>
          <StockDetailPage route={route} stockId={route.stockId} />
        </I18nProvider>
      );
      break;
    case 'download':
      element = (
        <I18nProvider initialLocale={route.locale}>
          <DownloadPage route={route} />
        </I18nProvider>
      );
      break;
    case 'about':
      element = (
        <I18nProvider initialLocale={route.locale}>
          <AboutPage route={route} />
        </I18nProvider>
      );
      break;
    case 'darkroom':
      element = <DarkroomStaticShell route={route} />;
      break;
  }

  const appHtml = renderToStaticMarkup(element);

  return {
    lang: meta.lang,
    headTags,
    appHtml,
    canonical: meta.canonical,
    hreflangs: meta.hreflangs,
    hreflangDefault: meta.hreflangDefault,
  };
}
