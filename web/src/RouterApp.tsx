/**
 * 客户端多路由分发壳（W4 / D-42 1A）：
 * - 暗房路径（`/` 与 `/zh/`）按需懒加载 `App`（含 WebGPU 与双 Worker），手机/平板在暗房内展示 `MobileGuidePage`；
 * - 全部静态内容页（`/films/`、`/films/<id>/`、`/download/`、`/about/` 及其 `/zh/...`）直接渲染对应页面，
 *   绝不导入暗房块、绝不初始化 WebGPU、绝不注册暗房 SW、绝不下载任何 `.wasm` 文件。
 */

import { lazy, Suspense, useCallback, useState } from 'react';
import { I18nProvider } from './i18n';
import type { LocaleCode } from './i18n';
import { AboutPage } from './pages/AboutPage';
import { DownloadPage } from './pages/DownloadPage';
import { FilmsPage } from './pages/FilmsPage';
import { StockDetailPage } from './pages/StockDetailPage';
import { darkroomPath, hasExplicitLocalePrefix, parseRoute } from './routing/routes';

const DarkroomApp = lazy(() => import('./App').then((m) => ({ default: m.App })));

export function RouterApp() {
  const [pathname] = useState(() =>
    typeof window !== 'undefined' ? window.location.pathname : '/',
  );
  const [route] = useState(() => parseRoute(pathname));
  const explicitPrefix = hasExplicitLocalePrefix(pathname);

  // 暗房内切换语言时无刷新同步 URL（`/` <-> `/en/`、`/ko/` 等），避免丢失已打开照片与 WebGPU 上下文
  const handleDarkroomLocaleChange = useCallback((next: LocaleCode) => {
    try {
      const target = darkroomPath(next);
      const url = new URL(window.location.href);
      if (url.pathname !== target) {
        url.pathname = target;
        window.history.replaceState(null, '', url.toString());
      }
    } catch {
      // ignore history errors
    }
  }, []);

  if (route.kind === 'films') {
    return (
      <I18nProvider initialLocale={route.locale}>
        <FilmsPage route={route} />
      </I18nProvider>
    );
  }

  if (route.kind === 'stock') {
    return (
      <I18nProvider initialLocale={route.locale}>
        <StockDetailPage route={route} stockId={route.stockId} />
      </I18nProvider>
    );
  }

  if (route.kind === 'download') {
    return (
      <I18nProvider initialLocale={route.locale}>
        <DownloadPage route={route} />
      </I18nProvider>
    );
  }

  if (route.kind === 'about') {
    return (
      <I18nProvider initialLocale={route.locale}>
        <AboutPage route={route} />
      </I18nProvider>
    );
  }

  return (
    <I18nProvider
      initialLocale={route.locale}
      autoDetectBrowserLocale={!explicitPrefix}
      syncDocumentTitle
      onLocaleChange={handleDarkroomLocaleChange}
    >
      <Suspense
        fallback={
          <div className="studio-backdrop flex h-screen w-screen items-center justify-center text-xs text-studio-muted">
            Spektrum
          </div>
        }
      >
        <DarkroomApp />
      </Suspense>
    </I18nProvider>
  );
}
