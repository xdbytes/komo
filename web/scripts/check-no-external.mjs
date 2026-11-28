#!/usr/bin/env node
/**
 * 构建产物零第三方 CDN / 外链资源审计脚本（WEB-06 / PRV-01）：
 * - 扫描 `web/dist/` 中全部 HTML、CSS、JS 文件；
 * - 校验所有资源加载点（`<script src>`、`<link rel="stylesheet|preload|modulepreload|icon|manifest|preconnect|dns-prefetch">`、
 *   `<img src>`、`<source src|srcset>`、`<iframe/object/embed/video/audio>`、CSS `url()` / `@import` 等）100% 同源、零第三方域名；
 * - 允许 `<a href>` 官方技术手册文献链接、`<link rel="canonical|alternate">`、OpenGraph `<meta>` 与 JSON-LD 数据块；
 * - 同时拦截常见第三方 CDN / 统计脚本域名混入 JS/CSS/HTML。
 */

import { readdirSync, readFileSync, statSync } from 'node:fs';
import { extname, join, relative, resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const DIST_DIR = resolve(__dirname, '..', 'dist');

const EXTERNAL_URL_RE = /^(?:https?:)?\/\//i;

const BANNED_CDN_PATTERNS = [
  /fonts\.googleapis\.com/i,
  /fonts\.gstatic\.com/i,
  /cdn\.jsdelivr\.net/i,
  /unpkg\.com/i,
  /cdnjs\.cloudflare\.com/i,
  /esm\.sh/i,
  /skypack\.dev/i,
  /googletagmanager\.com/i,
  /google-analytics\.com/i,
  /plausible\.io/i,
  /sentry\.io/i,
];

function walkFiles(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const full = join(dir, name);
    const st = statSync(full);
    if (st.isDirectory()) {
      walkFiles(full, out);
    } else {
      out.push(full);
    }
  }
  return out;
}

function checkHtml(filePath, content, violations) {
  const rel = relative(DIST_DIR, filePath);

  // 剥离 JSON-LD 数据块，不误判其结构化 URL 字段
  const withoutJsonLd = content.replace(
    /<script\b[^>]*type=["']application\/ld\+json["'][^>]*>[\s\S]*?<\/script>/gi,
    '',
  );

  // 1. 检查 <script src="...">
  for (const m of withoutJsonLd.matchAll(/<script\b[^>]*\bsrc=["']([^"']+)["'][^>]*>/gi)) {
    const src = m[1].trim();
    if (EXTERNAL_URL_RE.test(src)) {
      violations.push(`${rel}: 外部脚本 <script src="${src}">`);
    }
  }

  // 2. 检查 <link rel="..." href="...">（排除 canonical / alternate）
  for (const m of withoutJsonLd.matchAll(/<link\b([^>]*)>/gi)) {
    const attrs = m[1];
    const relMatch = attrs.match(/\brel=["']([^"']+)["']/i);
    const hrefMatch = attrs.match(/\bhref=["']([^"']+)["']/i);
    if (!hrefMatch) continue;
    const relVal = (relMatch?.[1] ?? '').toLowerCase().trim();
    const href = hrefMatch[1].trim();
    if (relVal === 'canonical' || relVal === 'alternate') continue;
    if (EXTERNAL_URL_RE.test(href)) {
      violations.push(`${rel}: 外部资源 <link rel="${relVal}" href="${href}">`);
    }
  }

  // 3. 检查 <img> / <source> / <iframe> / <object> / <embed> / <video> / <audio>
  const mediaTagRe =
    /<(img|source|iframe|object|embed|video|audio)\b[^>]*\b(src|srcset|data|poster)=["']([^"']+)["'][^>]*>/gi;
  for (const m of withoutJsonLd.matchAll(mediaTagRe)) {
    const tag = m[1].toLowerCase();
    const attr = m[2].toLowerCase();
    const val = m[3].trim();
    const candidates = attr === 'srcset' ? val.split(',').map((p) => p.trim().split(/\s+/)[0]) : [val];
    for (const url of candidates) {
      if (EXTERNAL_URL_RE.test(url)) {
        violations.push(`${rel}: 外部媒体 <${tag} ${attr}="${url}">`);
      }
    }
  }

  // 4. 检查内联 <style> 与 style="..." 中的 url() / @import
  for (const m of withoutJsonLd.matchAll(/url\(\s*["']?([^"')]+)["']?\s*\)/gi)) {
    const url = m[1].trim();
    if (EXTERNAL_URL_RE.test(url)) {
      violations.push(`${rel}: 外部 CSS url(${url})`);
    }
  }
  for (const m of withoutJsonLd.matchAll(/@import\s+(?:url\()?["']([^"']+)["']/gi)) {
    const url = m[1].trim();
    if (EXTERNAL_URL_RE.test(url)) {
      violations.push(`${rel}: 外部 CSS @import "${url}"`);
    }
  }

  // 5. 拦截常见第三方 CDN / 追踪域名
  for (const re of BANNED_CDN_PATTERNS) {
    if (re.test(withoutJsonLd)) {
      violations.push(`${rel}: 命中禁止的第三方 CDN/统计域名 (${re.source})`);
    }
  }
}

function checkCss(filePath, content, violations) {
  const rel = relative(DIST_DIR, filePath);
  for (const m of content.matchAll(/url\(\s*["']?([^"')]+)["']?\s*\)/gi)) {
    const url = m[1].trim();
    if (EXTERNAL_URL_RE.test(url)) {
      violations.push(`${rel}: CSS 外部资源 url(${url})`);
    }
  }
  for (const m of content.matchAll(/@import\s+(?:url\()?["']([^"']+)["']/gi)) {
    const url = m[1].trim();
    if (EXTERNAL_URL_RE.test(url)) {
      violations.push(`${rel}: CSS 外部 @import "${url}"`);
    }
  }
  for (const re of BANNED_CDN_PATTERNS) {
    if (re.test(content)) {
      violations.push(`${rel}: CSS 命中禁止的第三方 CDN 域名 (${re.source})`);
    }
  }
}

function checkJs(filePath, content, violations) {
  const rel = relative(DIST_DIR, filePath);
  for (const re of BANNED_CDN_PATTERNS) {
    if (re.test(content)) {
      violations.push(`${rel}: JS 命中禁止的第三方 CDN/统计域名 (${re.source})`);
    }
  }
  // 检查主动向外部 URL 发起网络请求或脚本导入的字面量
  const netCallRe = /\b(?:fetch|import|importScripts)\(\s*["'`]((?:https?:)?\/\/[^"'`]+)["'`]/gi;
  for (const m of content.matchAll(netCallRe)) {
    violations.push(`${rel}: JS 包含外部网络加载调用 ${m[0]}`);
  }
}

function main() {
  const allFiles = walkFiles(DIST_DIR);
  let htmlCount = 0;
  let cssCount = 0;
  let jsCount = 0;
  const violations = [];

  for (const file of allFiles) {
    const ext = extname(file).toLowerCase();
    if (ext === '.html') {
      htmlCount++;
      checkHtml(file, readFileSync(file, 'utf8'), violations);
    } else if (ext === '.css') {
      cssCount++;
      checkCss(file, readFileSync(file, 'utf8'), violations);
    } else if (ext === '.js' || ext === '.mjs') {
      jsCount++;
      checkJs(file, readFileSync(file, 'utf8'), violations);
    }
  }

  console.log(
    `零第三方外链审计完成：已扫描 ${htmlCount} 份 HTML、${cssCount} 份 CSS、${jsCount} 份 JS（web/dist/）。`,
  );

  if (htmlCount < 76) {
    violations.push(`HTML 页面数量不足：期望 ≥ 76，实际 ${htmlCount}`);
  }

  if (violations.length > 0) {
    console.error(`发现 ${violations.length} 项外链或构建违规：`);
    for (const v of violations) console.error(`  - ${v}`);
    process.exit(1);
  }

  console.log('PRV-01 / WEB-06 零第三方 CDN 校验全部通过（100% 同源自托管）。');
}

main();
