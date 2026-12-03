/**
 * Spektrum Web 轻量原生自托管 Service Worker（PRV-01 / WEB-06）：
 * - 零第三方 Workbox 依赖、零第三方 CDN 请求；
 * - 仅在桌面暗房的生产构建中注册，静态 SEO 页与手机端绝不注册，防止误拉取 `.wasm`；
 * - 预缓存应用外壳（`/`、`/index.html`、`/favicon.svg`、`/assets/*`）、常驻 `spektrum_web_render_bg.wasm`、
 *   `/films/manifest.json` 与默认胶片对（严禁预缓存 `spektrum-web-raw` 或全部 76 个 HTML）；
 * - 按需缓存用户首次触发的 `spektrum_web_raw_bg.wasm` 与其余 32 款 `.toml` 胶片包；
 * - 版本升级 activate 时自动清理所有旧版本缓存。
 */

const CACHE_VERSION = '__SPEKTRUM_SW_VERSION__';
const CACHE_NAME = `spektrum-web-${CACHE_VERSION}`;
const PRECACHE_URLS = __SPEKTRUM_PRECACHE_URLS__;

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(CACHE_NAME)
      .then((cache) =>
        Promise.allSettled(
          PRECACHE_URLS.map((url) =>
            cache.add(new Request(url, { cache: 'reload' })).catch(() => {}),
          ),
        ),
      )
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(
          keys
            .filter((k) => k.startsWith('spektrum-web-') && k !== CACHE_NAME)
            .map((k) => caches.delete(k)),
        ),
      )
      .then(() => self.clients.claim()),
  );
});

function isCacheableStaticPath(pathname) {
  if (
    pathname.startsWith('/assets/') ||
    pathname.startsWith('/wasm/') ||
    pathname.startsWith('/fallback/')
  ) {
    return true;
  }
  if (
    pathname.startsWith('/films/') &&
    (pathname.endsWith('.toml') || pathname.endsWith('/manifest.json'))
  ) {
    return true;
  }
  return (
    pathname === '/favicon.svg' ||
    pathname.endsWith('.wasm') ||
    pathname.endsWith('.js') ||
    pathname.endsWith('.css') ||
    pathname.endsWith('.svg') ||
    pathname.endsWith('.jpg') ||
    pathname.endsWith('.png') ||
    pathname.endsWith('.toml')
  );
}

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;

  const url = new URL(req.url);
  // 严守 PRV-01：仅处理同源请求
  if (url.origin !== self.location.origin) return;

  // 页面导航请求：网络优先，断网自动回退缓存页或暗房外壳（全根绝对路径，兼容 /en/ 等多级路由）
  if (req.mode === 'navigate') {
    event.respondWith(
      fetch(req)
        .then((resp) => {
          if (resp.ok) {
            const copy = resp.clone();
            caches.open(CACHE_NAME).then((c) => c.put(req, copy)).catch(() => {});
          }
          return resp;
        })
        .catch(async () => {
          const cache = await caches.open(CACHE_NAME);
          const enFallback = url.pathname.startsWith('/en') ? await cache.match('/en/') : null;
          return (
            (await cache.match(req)) ||
            enFallback ||
            (await cache.match('/index.html')) ||
            (await cache.match('/')) ||
            Response.error()
          );
        }),
    );
    return;
  }

  // 静态资源 / WASM / 胶片包：缓存优先，未命中时拉取并按需写入离线缓存
  if (isCacheableStaticPath(url.pathname)) {
    event.respondWith(
      caches.open(CACHE_NAME).then(async (cache) => {
        const cached = await cache.match(req);
        if (cached) return cached;
        const resp = await fetch(req);
        if (resp.ok) {
          cache.put(req, resp.clone()).catch(() => {});
        }
        return resp;
      }),
    );
  }
});
