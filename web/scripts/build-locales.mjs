#!/usr/bin/env node
/**
 * 多语言词条单一来源构建与完整性校验脚本（UX-08 / D-42）：
 * - 从 `crates/spektrum-desktop/locales/app.yml` 提取公共界面词条；
 * - 合并 `web/locales/web.yml`（Web 专属词条）；
 * - 校验 7 种语言（zh-CN、en、ko、ru、de、es、ja）：键一致、无空值、占位符 %{name} 一致、
 *   非中日语言无汉字、不用 `...` 代替 `…`、禁用旧术语「印放介质」；
 * - 生成类型安全的 `web/src/i18n/generated.ts`。
 */

import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const WEB_ROOT = resolve(__dirname, '..');
const DESKTOP_YML = resolve(WEB_ROOT, '..', 'crates', 'spektrum-desktop', 'locales', 'app.yml');
const WEB_YML = resolve(WEB_ROOT, 'locales', 'web.yml');
const OUT_TS = resolve(WEB_ROOT, 'src', 'i18n', 'generated.ts');

/** 严格按产品约定的 7 语种顺序：中、英、韩、俄、德、西、日 */
const SUPPORTED_LOCALES = ['zh-CN', 'en', 'ko', 'ru', 'de', 'es', 'ja'];
const NON_CJK_LOCALES = new Set(['en', 'ko', 'ru', 'de', 'es']);
const LANG_LINE_RE = /^(zh-CN|en|ko|ru|de|es|ja):\s*(.+)$/;

/**
 * 解析 rust-i18n 2 级结构 YAML（group -> key -> { zh-CN, en }）。
 * 严格支持单/双引号转义与行内注释，零第三方 npm 依赖。
 */
function parseLocaleYaml(text, sourceName) {
  const entries = new Map(); // fullKey -> { 'zh-CN'?: string, en?: string }
  let currentGroup = null;
  let currentKey = null;

  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i];
    const trimmed = raw.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;

    const indent = raw.length - raw.trimStart().length;

    if (indent === 0) {
      if (trimmed.startsWith('_version:')) continue;
      const m = trimmed.match(/^([a-zA-Z0-9_-]+):\s*$/);
      if (!m) {
        throw new Error(`${sourceName}:${i + 1}: 无法解析顶层分组行: ${raw}`);
      }
      currentGroup = m[1];
      currentKey = null;
      continue;
    }

    if (indent === 2) {
      if (!currentGroup) {
        throw new Error(`${sourceName}:${i + 1}: 缺少顶层分组: ${raw}`);
      }
      const m = trimmed.match(/^([a-zA-Z0-9_-]+):\s*$/);
      if (!m) {
        throw new Error(`${sourceName}:${i + 1}: 无法解析词条键行: ${raw}`);
      }
      currentKey = `${currentGroup}.${m[1]}`;
      if (!entries.has(currentKey)) {
        entries.set(currentKey, {});
      }
      continue;
    }

    if (indent === 4) {
      if (!currentKey) {
        throw new Error(`${sourceName}:${i + 1}: 缺少词条键: ${raw}`);
      }
      const m = trimmed.match(LANG_LINE_RE);
      if (!m) {
        throw new Error(`${sourceName}:${i + 1}: 无法解析语言值行: ${raw}`);
      }
      const lang = m[1];
      const val = parseYamlScalar(m[2].trim(), `${sourceName}:${i + 1}`);
      entries.get(currentKey)[lang] = val;
      continue;
    }

    throw new Error(`${sourceName}:${i + 1}: 意外缩进 (${indent}): ${raw}`);
  }

  return entries;
}

function parseYamlScalar(rawVal, loc) {
  if (rawVal.startsWith('"')) {
    if (!rawVal.endsWith('"') || rawVal.length < 2) {
      throw new Error(`${loc}: 未闭合的双引号字符串: ${rawVal}`);
    }
    // JSON.parse 精确解码 YAML 双引号字符串内的转义
    return JSON.parse(rawVal);
  }
  if (rawVal.startsWith("'")) {
    if (!rawVal.endsWith("'") || rawVal.length < 2) {
      throw new Error(`${loc}: 未闭合的单引号字符串: ${rawVal}`);
    }
    return rawVal.slice(1, -1).replace(/''/g, "'");
  }
  return rawVal;
}

function extractPlaceholders(str) {
  const matches = str.match(/%\{[a-zA-Z0-9_]+\}/g) ?? [];
  return Array.from(new Set(matches)).sort();
}

const desktopEntries = parseLocaleYaml(readFileSync(DESKTOP_YML, 'utf8'), 'app.yml');
const webEntries = parseLocaleYaml(readFileSync(WEB_YML, 'utf8'), 'web.yml');

const merged = new Map(desktopEntries);
for (const [key, val] of webEntries.entries()) {
  if (merged.has(key)) {
    throw new Error(`词条键冲突：${key} 同时存在于 app.yml 与 web.yml`);
  }
  merged.set(key, val);
}

const errors = [];
const CJK_RE = /[\u3400-\u9fff\uf900-\ufaff]/;

for (const [key, entry] of merged.entries()) {
  const zh = entry['zh-CN'];
  if (typeof zh !== 'string' || zh.length === 0) {
    errors.push(`[${key}] 缺少 zh-CN 译文`);
    continue;
  }

  const zhPh = extractPlaceholders(zh);
  if (zh.includes('印放介质')) {
    errors.push(`[${key}] 中文译文出现旧术语「印放介质」（应统一为「相纸」）："${zh}"`);
  }

  for (const lang of SUPPORTED_LOCALES) {
    const val = entry[lang];
    if (typeof val !== 'string' || val.length === 0) {
      errors.push(`[${key}] 缺少 ${lang} 译文`);
      continue;
    }

    const ph = extractPlaceholders(val);
    if (zhPh.join(',') !== ph.join(',')) {
      errors.push(
        `[${key}] 占位符不一致：zh-CN=[${zhPh.join(', ')}] vs ${lang}=[${ph.join(', ')}]`,
      );
    }

    if (
      NON_CJK_LOCALES.has(lang) &&
      key !== 'settings.language_zh' &&
      key !== 'settings.language_ja' &&
      CJK_RE.test(val)
    ) {
      errors.push(`[${key}] ${lang} 译文包含汉字："${val}"`);
    }

    if (val.includes('...')) {
      errors.push(`[${key}] ${lang} 译文包含三个点 "..."（应使用省略号 "…"）："${val}"`);
    }
  }
}

if (errors.length > 0) {
  console.error(`多语言词条校验失败（共 ${errors.length} 项错误）：`);
  for (const e of errors) console.error(`  - ${e}`);
  process.exit(1);
}

const sortedKeys = Array.from(merged.keys()).sort();
const byLocale = Object.fromEntries(SUPPORTED_LOCALES.map((loc) => [loc, {}]));
for (const k of sortedKeys) {
  const entry = merged.get(k);
  for (const loc of SUPPORTED_LOCALES) {
    byLocale[loc][k] = entry[loc];
  }
}

const localeUnion = SUPPORTED_LOCALES.map((loc) => `'${loc}'`).join(' | ');
const messagesBody = SUPPORTED_LOCALES.map(
  (loc) => `  '${loc}': ${JSON.stringify(byLocale[loc], null, 2)},`,
).join('\n');

const tsContent = `/* eslint-disable */
// 此文件由 web/scripts/build-locales.mjs 自动生成，请勿手改。
// 公共词条来源：crates/spektrum-desktop/locales/app.yml
// Web 专属词条来源：web/locales/web.yml

export type LocaleCode = ${localeUnion};

export const SUPPORTED_LOCALES: readonly LocaleCode[] = ${JSON.stringify(SUPPORTED_LOCALES)} as const;

export const MESSAGES = {
${messagesBody}
} as const;

export type LocaleKey = keyof (typeof MESSAGES)['zh-CN'];
`;

mkdirSync(dirname(OUT_TS), { recursive: true });
writeFileSync(OUT_TS, tsContent, 'utf8');
console.log(
  `多语言词条构建与校验通过：7 种语言 ×（桌面公共 ${desktopEntries.size} 条 + Web 专属 ${webEntries.size} 条 = 共 ${sortedKeys.length} 条，0 错误）。`,
);
