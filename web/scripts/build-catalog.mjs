#!/usr/bin/env node
/**
 * 构建期胶片/相纸元数据与合规许可提取脚本（W4 / SIM-05 / SIM-06 / D-27 / D-42）：
 * - 仅读取 `data/films/*.toml` 中 29 款胶片/相纸包（严禁读 `stocks.toml`）；
 * - 严守 D-27：仅提取结构化元数据（id、kind、name、recommended_paper、data_version、
 *   exposure.illuminant、[[source]] 出处与建模特性标志），绝不把原始 81 点光谱数组或特性曲线写入前端/HTML；
 * - 建立胶片与推荐相纸之间的双向内链（recommendedPaper <-> pairedBy）；
 * - 同步读取 `vendor/rawler-0.8.0/LICENSE` 完整 LGPL-2.1 文本供「关于」页合规展示（AGENTS.md 底线 3）；
 * - 复制 `assets/logo/icon.svg` 至 `web/public/favicon.svg`，横排字标 `lockup-{light,dark}.svg` 至
 *   `web/public/`（供全部静态 HTML 直接引用，零手改、零外链）。
 */

import { copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const WEB_ROOT = resolve(__dirname, '..');
const REPO_ROOT = resolve(WEB_ROOT, '..');
const FILMS_DIR = join(REPO_ROOT, 'data', 'films');
const RAWLER_LICENSE_PATH = join(REPO_ROOT, 'vendor', 'rawler-0.8.0', 'LICENSE');
const CARGO_TOML_PATH = join(REPO_ROOT, 'Cargo.toml');
const LOGO_DIR = join(REPO_ROOT, 'assets', 'logo');
const PUBLIC_DIR = join(WEB_ROOT, 'public');
const OUT_CATALOG_TS = join(WEB_ROOT, 'src', 'data', 'catalog.generated.ts');
const OUT_LICENSES_TS = join(WEB_ROOT, 'src', 'data', 'licenses.generated.ts');

/**
 * 与桌面端 `natural_cmp` 一致的自然排序（按数字片段大小比较，字母大小写不敏感）。
 */
function naturalCmp(a, b) {
  const tokRe = /(\d+|\D+)/g;
  const ta = a.match(tokRe) ?? [];
  const tb = b.match(tokRe) ?? [];
  const len = Math.min(ta.length, tb.length);
  for (let i = 0; i < len; i++) {
    const sa = ta[i];
    const sb = tb[i];
    const na = /^\d+$/.test(sa) ? Number(sa) : NaN;
    const nb = /^\d+$/.test(sb) ? Number(sb) : NaN;
    if (!Number.isNaN(na) && !Number.isNaN(nb)) {
      if (na !== nb) return na - nb;
    } else {
      const cmp = sa.toLowerCase().localeCompare(sb.toLowerCase(), 'en');
      if (cmp !== 0) return cmp;
    }
  }
  return ta.length - tb.length;
}

function unquoteTomlString(raw) {
  const s = raw.trim();
  if (s.startsWith('"') && s.endsWith('"')) {
    return JSON.parse(s);
  }
  if (s.startsWith("'") && s.endsWith("'")) {
    return s.slice(1, -1);
  }
  return s;
}

function parseTopString(text, key) {
  const m = text.match(new RegExp(`^${key}\\s*=\\s*("(?:[^"\\\\]|\\\\.)*")`, 'm'));
  return m ? JSON.parse(m[1]) : null;
}

function parseTopInt(text, key) {
  const m = text.match(new RegExp(`^${key}\\s*=\\s*(\\d+)`, 'm'));
  return m ? Number(m[1]) : null;
}

/**
 * 提取单个胶片包中的全部 `[[source]]` 块（零第三方 TOML 依赖）。
 */
function parseSources(text) {
  const lines = text.split(/\r?\n/);
  const sources = [];
  let current = null;

  for (const rawLine of lines) {
    const trimmed = rawLine.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;

    if (trimmed === '[[source]]') {
      if (current) sources.push(current);
      current = {
        publisher: '',
        publication: '',
        title: '',
        edition: '',
        url: '',
        copyright: '',
        usedFor: [],
      };
      continue;
    }

    if (trimmed.startsWith('[')) {
      if (current) {
        sources.push(current);
        current = null;
      }
      continue;
    }

    if (!current) continue;

    const eqIdx = trimmed.indexOf('=');
    if (eqIdx === -1) continue;
    const key = trimmed.slice(0, eqIdx).trim();
    const val = trimmed.slice(eqIdx + 1).trim();

    if (key === 'used_for') {
      const matches = val.match(/"(?:[^"\\]|\\.)*"/g) ?? [];
      current.usedFor = matches.map((m) => JSON.parse(m));
    } else if (
      key === 'publisher' ||
      key === 'publication' ||
      key === 'title' ||
      key === 'edition' ||
      key === 'url' ||
      key === 'copyright'
    ) {
      current[key] = unquoteTomlString(val);
    }
  }

  if (current) sources.push(current);
  return sources;
}

function parseIlluminant(text) {
  const expIdx = text.search(/^\[exposure\]/m);
  if (expIdx === -1) return null;
  const rest = text.slice(expIdx + '[exposure]'.length);
  const nextSection = rest.search(/^\[/m);
  const block = nextSection === -1 ? rest : rest.slice(0, nextSection);
  const m = block.match(/^illuminant\s*=\s*("(?:[^"\\]|\\.)*")/m);
  return m ? JSON.parse(m[1]) : null;
}

function inferBrand(id, name) {
  const lower = `${id} ${name}`.toLowerCase();
  if (lower.includes('fuji')) return 'Fujifilm';
  if (lower.includes('ilford')) return 'Ilford';
  return 'Kodak';
}

// 版本号只有 Cargo.toml 一处真实来源；读不到就报错，不拿过时的兜底值顶替。
function readWorkspaceVersion() {
  const cargo = readFileSync(CARGO_TOML_PATH, 'utf8');
  const pkgIdx = cargo.indexOf('[workspace.package]');
  const m = pkgIdx === -1 ? null : cargo.slice(pkgIdx).match(/^version\s*=\s*"([^"]+)"/m);
  if (!m) throw new Error(`读不到 ${CARGO_TOML_PATH} 的 [workspace.package].version`);
  return m[1];
}

function main() {
  const files = readdirSync(FILMS_DIR)
    .filter((f) => f.endsWith('.toml') && f !== 'stocks.toml')
    .sort();

  if (files.length !== 29) {
    throw new Error(`期望 29 款胶片/相纸包，实际读取到 ${files.length} 份`);
  }

  const rawStocks = [];
  for (const file of files) {
    const text = readFileSync(join(FILMS_DIR, file), 'utf8');
    const format = parseTopInt(text, 'format');
    const id = parseTopString(text, 'id');
    const kind = parseTopString(text, 'kind');
    const name = parseTopString(text, 'name');
    const recommendedPaper = parseTopString(text, 'recommended_paper');
    const dataVersion = parseTopString(text, 'data_version');
    const illuminant = parseIlluminant(text);
    const sources = parseSources(text);

    if (format !== 4 || !id || !kind || !name || !dataVersion) {
      throw new Error(`胶片包 ${file} 缺少必要元数据（format=${format}, id=${id}, kind=${kind}）`);
    }
    if (sources.length === 0) {
      throw new Error(`胶片包 ${file} 缺少 [[source]] 手册出处`);
    }

    const brand = inferBrand(id, name);
    const isCinema =
      kind === 'print_film' ||
      id.includes('vision3') ||
      id === 'fujifilm-reala-500d' ||
      id === 'fujifilm-eterna-vivid-160';
    const hasFourthLayer = text.includes('[spectral.donor]');
    const hasLensFilters = text.includes('[filters]');
    const hasGrades = text.includes('[[characteristic.grade]]');
    const hasSpatial = text.includes('[spatial]');
    const hasGranularity = text.includes('[granularity]');

    rawStocks.push({
      id,
      kind,
      name,
      brand,
      isCinema,
      recommendedPaper,
      pairedBy: [],
      dataVersion,
      illuminant,
      hasFourthLayer,
      hasLensFilters,
      hasGrades,
      hasSpatial,
      hasGranularity,
      sources,
    });
  }

  // 自然排序（同桌面端）
  rawStocks.sort((a, b) => naturalCmp(a.name, b.name) || a.id.localeCompare(b.id, 'en'));

  // 构建双向内链：胶片 <-> 推荐相纸（含黑白负片 <-> 黑白相纸）
  const byId = new Map(rawStocks.map((s) => [s.id, s]));
  const bwNegIds = rawStocks.filter((s) => s.kind === 'bw_negative').map((s) => s.id);
  const bwPaperIds = rawStocks.filter((s) => s.kind === 'bw_paper').map((s) => s.id);

  for (const stock of rawStocks) {
    if (stock.recommendedPaper) {
      const target = byId.get(stock.recommendedPaper);
      if (!target) {
        throw new Error(`${stock.id} 的 recommended_paper=${stock.recommendedPaper} 不存在`);
      }
      target.pairedBy.push(stock.id);
    }
    if (stock.kind === 'bw_negative') {
      stock.recommendedPaper = 'ilford-multigrade-v-rc';
    }
    if (stock.kind === 'bw_paper') {
      stock.pairedBy = [...bwNegIds];
    }
  }

  // 确认黑白相纸和负片双向连接完整
  if (bwPaperIds.length === 0 || bwNegIds.length === 0) {
    throw new Error('黑白胶片或黑白相纸列表为空');
  }

  const appVersion = readWorkspaceVersion();
  const rawlerLicenseText = readFileSync(RAWLER_LICENSE_PATH, 'utf8').trim();

  // 同步品牌图标与横排字标（零手改、零外链）
  mkdirSync(PUBLIC_DIR, { recursive: true });
  copyFileSync(join(LOGO_DIR, 'icon.svg'), join(PUBLIC_DIR, 'favicon.svg'));
  for (const name of ['lockup-light.svg', 'lockup-dark.svg']) {
    copyFileSync(join(LOGO_DIR, name), join(PUBLIC_DIR, name));
  }

  mkdirSync(dirname(OUT_CATALOG_TS), { recursive: true });

  const catalogTs = `/* eslint-disable */
// 此文件由 web/scripts/build-catalog.mjs 自动生成，请勿手改。
// 数据来源：data/films/*.toml（共 ${rawStocks.length} 款，不含 stocks.toml，不含 81 点原始光谱数组，遵守 D-27）。

export type CatalogStockKind =
  | 'negative'
  | 'reversal'
  | 'bw_negative'
  | 'paper'
  | 'print_film'
  | 'bw_paper';

export type CatalogBrand = 'Kodak' | 'Fujifilm' | 'Ilford';

export interface CatalogSource {
  readonly publisher: string;
  readonly publication: string;
  readonly title: string;
  readonly edition: string;
  readonly url: string;
  readonly copyright: string;
  readonly usedFor: readonly string[];
}

export interface CatalogStock {
  readonly id: string;
  readonly kind: CatalogStockKind;
  readonly name: string;
  readonly brand: CatalogBrand;
  readonly isCinema: boolean;
  readonly recommendedPaper: string | null;
  readonly pairedBy: readonly string[];
  readonly dataVersion: string;
  readonly illuminant: string | null;
  readonly hasFourthLayer: boolean;
  readonly hasLensFilters: boolean;
  readonly hasGrades: boolean;
  readonly hasSpatial: boolean;
  readonly hasGranularity: boolean;
  readonly sources: readonly CatalogSource[];
}

export const APP_VERSION = ${JSON.stringify(appVersion)} as const;

export const CATALOG_STOCKS: readonly CatalogStock[] = ${JSON.stringify(rawStocks, null, 2)} as const;

export const CATALOG_BY_ID: ReadonlyMap<string, CatalogStock> = new Map(
  CATALOG_STOCKS.map((stock) => [stock.id, stock]),
);

export const CATALOG_GROUPS = {
  negatives: CATALOG_STOCKS.filter((s) => s.kind === 'negative'),
  reversals: CATALOG_STOCKS.filter((s) => s.kind === 'reversal'),
  bwNegatives: CATALOG_STOCKS.filter((s) => s.kind === 'bw_negative'),
  papers: CATALOG_STOCKS.filter((s) => s.kind === 'paper'),
  printFilms: CATALOG_STOCKS.filter((s) => s.kind === 'print_film'),
  bwPapers: CATALOG_STOCKS.filter((s) => s.kind === 'bw_paper'),
  allPapersAndPrint: CATALOG_STOCKS.filter(
    (s) => s.kind === 'paper' || s.kind === 'print_film' || s.kind === 'bw_paper',
  ),
} as const;
`;

  const licensesTs = `/* eslint-disable */
// 此文件由 web/scripts/build-catalog.mjs 自动生成，请勿手改。
// 原文取自 vendor/rawler-0.8.0/LICENSE（LGPL-2.1，依第 3 条改按 GPL-3.0-or-later 使用，AGENTS.md 底线 3）。

export const RAWLER_VERSION = '0.8.0' as const;
export const RAWLER_LGPL_2_1_TEXT = ${JSON.stringify(rawlerLicenseText)} as const;
`;

  writeFileSync(OUT_CATALOG_TS, catalogTs, 'utf8');
  writeFileSync(OUT_LICENSES_TS, licensesTs, 'utf8');

  const counts = {
    negative: rawStocks.filter((s) => s.kind === 'negative').length,
    reversal: rawStocks.filter((s) => s.kind === 'reversal').length,
    bw_negative: rawStocks.filter((s) => s.kind === 'bw_negative').length,
    paper: rawStocks.filter((s) => s.kind === 'paper').length,
    print_film: rawStocks.filter((s) => s.kind === 'print_film').length,
    bw_paper: rawStocks.filter((s) => s.kind === 'bw_paper').length,
  };
  console.log(
    `胶片元数据与合规许可构建完成：共 ${rawStocks.length} 款（彩负 ${counts.negative} / 反转 ${counts.reversal} / 黑白负 ${counts.bw_negative} / 彩纸 ${counts.paper} / 电影正片 ${counts.print_film} / 黑白相纸 ${counts.bw_paper}），版本 ${appVersion}，已同步 favicon.svg 与横排字标。`,
  );
}

main();
