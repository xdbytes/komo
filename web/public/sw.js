/**
 * Spektrum Web 轻量原生自托管 Service Worker（PRV-01 / WEB-06）：
 * - 零第三方 Workbox 依赖、零第三方 CDN 请求；
 * - 仅在生产构建（import.meta.env.PROD）注册，不影响 vite dev 热更新；
 * - 预缓存应用外壳（HTML / JS / CSS / 图标）、常驻 spektrum_web_render_bg.wasm、
 *   films/manifest.json 与默认胶片包；
 * - 按需缓存用户首次触发的 spektrum_web_raw_bg.wasm 与其余 32 款 .toml 胶片包；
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
  return (
    pathname.includes('/assets/') ||
    pathname.includes('/wasm/') ||
    pathname.includes('/films/') ||
    pathname.includes('/fallback/') ||
    pathname.endsWith('.wasm') ||
    pathname.endsWith('.js') ||
    pathname.endsWith('.css') ||
    pathname.endsWith('.svg') ||
    pathname.endsWith('.jpg') ||
    pathname.endsWith('.png') ||
    pathname.endsWith('.toml') ||
    pathname.endsWith('/manifest.json')
  );
}

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;

  const url = new URL(req.url);
  // 严守 PRV-01：仅处理同源请求
  if (url.origin !== self.location.origin) return;

  // 页面导航请求：网络优先，断网自动回退缓存首页外壳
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
          return (
            (await cache.match(req)) ||
            (await cache.match('./index.html')) ||
            (await cache.match('./')) ||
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
