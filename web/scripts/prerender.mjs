#!/usr/bin/env node
/**
 * Komo Web 端 SSG 静态预渲染脚本（W4 / WEB-05 / D-42 补充二）：
 * - 在 `vite build` 之后执行，通过 Vite 原生 SSR 构建编出 `src/entry-ssg.tsx`（零重型框架、零额外 npm 依赖）；
 * 使用 `react-dom/server` 的 `renderToStaticMarkup` 为全部 231 个路由（33 × 7 语种：中/英/韩/俄/德/西/日）产出独立 `<route>/index.html`：
 *     - `/` 及 `/{en,ko,ru,de,es,ja}/`（暗房多语入口，中文默认根路由）
 *     - `/films/` 及各语种对应路径（29 款胶片与相纸总览）
 *     - `/films/<id>/` 及各语种对应路径（29 × 7 = 203 个原厂品牌名多语 SEO 落地页）
 *     - `/download/`、`/about/` 及各语种对应路径（按 OS 智能导流下载页与完整合规「关于」页）
 * - 基于构建期环境变量 `VITE_SITE_URL`（默认 `https://komo.example`，去尾 `/`）产出 `sitemap.xml` 与 `robots.txt`；
 * - 完成后重算 `dist/sw.js` 版本哈希（确保暗房壳缓存版本与最终 `dist/index.html` 一致）并清理临时 SSR 目录。
 */

import { createHash } from 'node:crypto';
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { build as viteBuild } from 'vite';
import { wasmVersion } from './wasm-version.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));
const WEB_ROOT = resolve(__dirname, '..');
const DIST_DIR = join(WEB_ROOT, 'dist');
const SSR_TMP_DIR = join(WEB_ROOT, '.ssg-tmp');

function escapeXml(value) {
  return value
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&apos;');
}

function writeRouteHtml(distDir, urlPath, html) {
  const clean = urlPath.replace(/^\/+/, '').replace(/\/+$/, '');
  const dest = clean ? join(distDir, clean, 'index.html') : join(distDir, 'index.html');
  mkdirSync(dirname(dest), { recursive: true });
  writeFileSync(dest, html, 'utf8');
  return dest;
}

function injectIntoTemplate(template, { lang, headTags, appHtml }) {
  let out = template.replace(/<html\s+lang="[^"]*"/, `<html lang="${lang}"`);

  // 移除模板中默认 <title> 与默认 <link rel="icon">，由每个路由的完整 SEO headTags 接管
  out = out.replace(/<title>[\s\S]*?<\/title>/, headTags);
  out = out.replace(/\s*<link\s+rel="icon"[^>]*>\s*\n?(?=[\s\S]*<link\s+rel="canonical")/, '\n');

  if (!out.includes('<div id="root"></div>')) {
    throw new Error('dist/index.html 模板中找不到 <div id="root"></div> 挂载占位符');
  }
  out = out.replace('<div id="root"></div>', `<div id="root">${appHtml}</div>`);
  return out;
}

function refreshServiceWorkerManifest(distDir) {
  const swTemplatePath = join(WEB_ROOT, 'public', 'sw.js');
  const swOutPath = join(distDir, 'sw.js');
  const source = readFileSync(swTemplatePath, 'utf8');

  const v = wasmVersion(join(distDir, 'wasm'));
  // 严格只预缓存暗房核心壳与常驻 WASM（严禁预缓存 komo-web-raw 或全部 231 个 HTML）
  const precache = [
    '/',
    '/index.html',
    '/favicon.svg',
    '/lockup-light.svg',
    '/lockup-dark.svg',
    `/wasm/render/komo_web_render.js?v=${v}`,
    `/wasm/render/komo_web_render_bg.wasm?v=${v}`,
    '/films/manifest.json',
    '/films/kodak-portra-400.toml',
    '/films/kodak-portra-endura.toml',
  ];

  const assetsDir = join(distDir, 'assets');
  try {
    for (const name of readdirSync(assetsDir).sort()) {
      precache.push(`/assets/${name}`);
    }
  } catch {
    // ignore
  }

  const hash = createHash('sha256');
  for (const url of precache) {
    const rel = url === '/' ? 'index.html' : url.replace(/^\/+/, '').replace(/\?.*$/, '');
    const full = join(distDir, rel);
    hash.update(url);
    try {
      hash.update(readFileSync(full));
    } catch {
      // ignore missing optional asset
    }
  }
  const version = hash.digest('hex').slice(0, 12);

  const injected = source
    .replace('__KOMO_SW_VERSION__', version)
    .replace('__KOMO_PRECACHE_URLS__', JSON.stringify(precache));
  writeFileSync(swOutPath, injected, 'utf8');
  return { version, count: precache.length };
}

async function main() {
  const templateHtml = readFileSync(join(DIST_DIR, 'index.html'), 'utf8');

  rmSync(SSR_TMP_DIR, { recursive: true, force: true });

  await viteBuild({
    root: WEB_ROOT,
    configFile: false,
    logLevel: 'silent',
    esbuild: {
      jsx: 'automatic',
    },
    resolve: {
      alias: {
        '@repo-assets': resolve(WEB_ROOT, '..', 'assets'),
      },
    },
    build: {
      ssr: resolve(WEB_ROOT, 'src', 'entry-ssg.tsx'),
      outDir: SSR_TMP_DIR,
      emptyOutDir: true,
      target: 'node20',
      rollupOptions: {
        output: {
          format: 'es',
          entryFileNames: 'entry-ssg.mjs',
        },
      },
    },
  });

  try {
    const ssrModuleUrl = pathToFileURL(join(SSR_TMP_DIR, 'entry-ssg.mjs')).href;
    const mod = await import(ssrModuleUrl);

    const siteUrl = mod.normalizeSiteUrl(process.env.VITE_SITE_URL);
    const routes = mod.getAllStaticRoutes();

    if (routes.length !== 231) {
      throw new Error(`期望 231 个静态预渲染路由（33 × 7 语种），实际为 ${routes.length}`);
    }

    const today = new Date().toISOString().slice(0, 10);
    const sitemapEntries = [];

    for (const route of routes) {
      const rendered = mod.renderStaticRoute(route, siteUrl);
      const html = injectIntoTemplate(templateHtml, rendered);
      const urlPath = mod.routePath(route);
      writeRouteHtml(DIST_DIR, urlPath, html);

      let lastmod = today;
      if (route.kind === 'stock') {
        const stock = mod.CATALOG_BY_ID.get(route.stockId);
        if (stock?.dataVersion) lastmod = stock.dataVersion;
      }

      const priority =
        route.kind === 'darkroom'
          ? '1.0'
          : route.kind === 'films'
            ? '0.9'
            : route.kind === 'stock'
              ? '0.8'
              : route.kind === 'download'
                ? '0.8'
                : '0.6';

      sitemapEntries.push({
        loc: rendered.canonical,
        hreflangs: rendered.hreflangs,
        hreflangDefault: rendered.hreflangDefault,
        lastmod,
        priority,
      });
    }

    const sitemapXml = [
      '<?xml version="1.0" encoding="UTF-8"?>',
      '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">',
      ...sitemapEntries.map(
        (e) =>
          `  <url>\n` +
          `    <loc>${escapeXml(e.loc)}</loc>\n` +
          `    <lastmod>${escapeXml(e.lastmod)}</lastmod>\n` +
          `    <priority>${e.priority}</priority>\n` +
          e.hreflangs
            .map(
              (h) =>
                `    <xhtml:link rel="alternate" hreflang="${escapeXml(h.lang)}" href="${escapeXml(h.href)}" />\n`,
            )
            .join('') +
          `    <xhtml:link rel="alternate" hreflang="x-default" href="${escapeXml(e.hreflangDefault)}" />\n` +
          `  </url>`,
      ),
      '</urlset>',
      '',
    ].join('\n');

    writeFileSync(join(DIST_DIR, 'sitemap.xml'), sitemapXml, 'utf8');

    const robotsTxt = [
      'User-agent: *',
      'Allow: /',
      '',
      `Sitemap: ${siteUrl}/sitemap.xml`,
      '',
    ].join('\n');
    writeFileSync(join(DIST_DIR, 'robots.txt'), robotsTxt, 'utf8');

    const swInfo = refreshServiceWorkerManifest(DIST_DIR);

    console.log(
      `SSG 静态预渲染完成：共生成 ${routes.length} 个多语 HTML、sitemap.xml 与 robots.txt（VITE_SITE_URL=${siteUrl}），SW 缓存版本 ${swInfo.version}（预缓存 ${swInfo.count} 项核心暗房资产）。`,
    );
  } finally {
    rmSync(SSR_TMP_DIR, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error('SSG 预渲染失败：', err);
  process.exit(1);
});
