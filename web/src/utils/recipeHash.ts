/**
 * 纯本地 URL Hash 配方分享编解码（`/#r=...`，PRV-01 / WEB-03）：
 * - 零服务端请求、零账号，全部状态编码进 URL Hash 片段（浏览器不会把 Hash 发给任何服务器）；
 * - 仅编码相对默认 `EditState` 的非默认字段，保持链接紧凑美观；
 * - 按 `v` 区分版本：第 3 版对应编辑状态第 10 版（新增胶片边框）；第 2 版对应编辑状态第 9 版（D-43）；
 *   第 1 版旧链接丢掉场景光源与 DIR、光晕倍率乘 25 换到 0–100，和引擎 `migrate_8_to_9` 一致；其余版本不认；
 * - 默认不包含个人照片的负片曝光（遵循「包含负片曝光」设置）；
 * - 解码后必须交由引擎 `validateState` 校验（单一真相源，绝不信任未校验外部输入）。
 */

import { CATALOG_BY_ID } from '../data/catalog.generated';
import type { EditState } from '../engine/types';

/** 现行默认编辑状态（编辑状态第 10 版，配方链接第 3 版的默认值）。 */
export const DEFAULT_EDIT_STATE: EditState = {
  film: {
    stock: 'kodak-portra-400',
    frame: '135',
    base_exposure: 0,
    exposure: 0,
    temperature: 0,
    tint: 0,
    halation: 25,
    grain: 1,
    bw_filter: 'none',
  },
  print: {
    paper: 'kodak-supra-endura',
    bw_paper: 'ilford-multigrade-v-rc',
    bw_grade: 2,
    surface: 'clean',
    exposure: 0,
    cyan: 0,
    magenta: 0,
    yellow: 0,
  },
  tone: {
    contrast: 0,
    highlights: 0,
    shadows: 0,
    saturation: 0,
    color_depth: 0,
  },
  border: {
    style: 'none',
    width: 1,
    paper_tone: 'warm_white',
    inner_black: true,
  },
};

/**
 * 配方链接第 1 版（编辑状态第 8 版）的默认值，只用来解旧链接：第 1 版只写了和它不同的字段。
 * 场景光源 `light` 与 DIR `dir` 已删除，光晕是倍率制（默认 1）。
 */
const DEFAULT_RECIPE_V1 = {
  film: {
    stock: 'kodak-portra-400',
    frame: '135',
    light: 'matched',
    exposure: 0,
    halation: 1,
    dir: 1,
    grain: 1,
    bw_filter: 'none',
  },
  print: DEFAULT_EDIT_STATE.print,
} as const;

/** 拷一份默认编辑状态（各节分开拷，调用方可以直接改）。 */
export function cloneDefaultEditState(): EditState {
  return {
    film: { ...DEFAULT_EDIT_STATE.film },
    print: { ...DEFAULT_EDIT_STATE.print },
    tone: { ...DEFAULT_EDIT_STATE.tone },
    border: { ...DEFAULT_EDIT_STATE.border },
  };
}

/** 两版共用的短键。 */
interface CompactRecipeCommon {
  s?: string; // film.stock
  f?: EditState['film']['frame'];
  e?: number; // film.exposure（仅显式勾选包含负片曝光时写入）
  h?: number; // film.halation（第 1 版是倍率，第 2 版是 0–100）
  g?: number; // film.grain
  bf?: EditState['film']['bw_filter'];
  p?: string; // print.paper
  bp?: string; // print.bw_paper
  bg?: number; // print.bw_grade
  sf?: EditState['print']['surface'];
  pe?: number; // print.exposure
  c?: number; // print.cyan
  m?: number; // print.magenta
  y?: number; // print.yellow
}

/** 第 1 版（D-43 之前）：多了场景光源 `l` 与 DIR `d`，解码时丢掉。 */
interface CompactRecipeV1 extends CompactRecipeCommon {
  v: 1;
  l?: string; // film.light（已删除）
  d?: number; // film.dir（已删除）
}

/** 第 2 版（编辑状态第 9 版，D-43）：光晕 0–100，加入色温、色调与影调色彩 5 项。 */
interface CompactRecipeV2 extends CompactRecipeCommon {
  v: 2;
  tp?: number; // film.temperature
  tt?: number; // film.tint
  ct?: number; // tone.contrast
  hl?: number; // tone.highlights
  sh?: number; // tone.shadows
  sa?: number; // tone.saturation
  cd?: number; // tone.color_depth
}

/** 第 3 版（编辑状态第 10 版）：加入胶片边框 `bs` / `bw` / `bt` / `bi`。 */
interface CompactRecipeV3 extends Omit<CompactRecipeV2, 'v'> {
  v: 3;
  bs?: EditState['border']['style'];
  bw?: number; // border.width
  bt?: EditState['border']['paper_tone'];
  bi?: boolean; // border.inner_black
}

/** 现在写出的配方链接版本。 */
export const RECIPE_HASH_VERSION = 3;

function roundClean(n: number, digits = 3): number {
  const fixed = Number(n.toFixed(digits));
  return Object.is(fixed, -0) ? 0 : fixed;
}

function bytesToBase64Url(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
}

function base64UrlToBytes(input: string): Uint8Array {
  const normalized = input.replace(/-/g, '+').replace(/_/g, '/');
  const pad = normalized.length % 4 === 0 ? '' : '='.repeat(4 - (normalized.length % 4));
  const binary = atob(normalized + pad);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

/** 将当前 `EditState` 编码为紧凑 Base64URL 配方串（第 3 版，仅含非默认字段）。 */
export function encodeRecipeHashPayload(state: EditState, includeExposure: boolean): string {
  const def = DEFAULT_EDIT_STATE;
  const compact: CompactRecipeV3 = { v: 3 };
  const differs = (a: number, b: number) => Math.abs(a - b) > 1e-4;

  if (state.film.stock !== def.film.stock) compact.s = state.film.stock;
  if (state.film.frame !== def.film.frame) compact.f = state.film.frame;
  if (includeExposure) compact.e = roundClean(state.film.exposure, 2);
  if (differs(state.film.temperature, def.film.temperature)) {
    compact.tp = roundClean(state.film.temperature, 1);
  }
  if (differs(state.film.tint, def.film.tint)) compact.tt = roundClean(state.film.tint, 1);
  if (differs(state.film.halation, def.film.halation)) {
    compact.h = roundClean(state.film.halation, 2);
  }
  if (differs(state.film.grain, def.film.grain)) compact.g = roundClean(state.film.grain, 2);
  if (state.film.bw_filter !== def.film.bw_filter) compact.bf = state.film.bw_filter;

  if (state.print.paper !== def.print.paper) compact.p = state.print.paper;
  if (state.print.bw_paper !== def.print.bw_paper) compact.bp = state.print.bw_paper;
  if (differs(state.print.bw_grade, def.print.bw_grade)) {
    compact.bg = roundClean(state.print.bw_grade, 1);
  }
  if (state.print.surface !== def.print.surface) compact.sf = state.print.surface;
  if (differs(state.print.exposure, def.print.exposure)) {
    compact.pe = roundClean(state.print.exposure, 2);
  }
  if (differs(state.print.cyan, def.print.cyan)) compact.c = roundClean(state.print.cyan, 1);
  if (differs(state.print.magenta, def.print.magenta)) {
    compact.m = roundClean(state.print.magenta, 1);
  }
  if (differs(state.print.yellow, def.print.yellow)) compact.y = roundClean(state.print.yellow, 1);

  if (differs(state.tone.contrast, def.tone.contrast)) compact.ct = roundClean(state.tone.contrast, 1);
  if (differs(state.tone.highlights, def.tone.highlights)) {
    compact.hl = roundClean(state.tone.highlights, 1);
  }
  if (differs(state.tone.shadows, def.tone.shadows)) compact.sh = roundClean(state.tone.shadows, 1);
  if (differs(state.tone.saturation, def.tone.saturation)) {
    compact.sa = roundClean(state.tone.saturation, 1);
  }
  if (differs(state.tone.color_depth, def.tone.color_depth)) {
    compact.cd = roundClean(state.tone.color_depth, 1);
  }

  if (state.border.style !== def.border.style) compact.bs = state.border.style;
  if (differs(state.border.width, def.border.width)) {
    compact.bw = roundClean(state.border.width, 2);
  }
  if (state.border.paper_tone !== def.border.paper_tone) compact.bt = state.border.paper_tone;
  if (state.border.inner_black !== def.border.inner_black) compact.bi = state.border.inner_black;

  const json = JSON.stringify(compact);
  const bytes = new TextEncoder().encode(json);
  return bytesToBase64Url(bytes);
}

/** 生成包含 `#r=...` 的完整本地分享链接（自动剥离临时 `?stock=`/`?paper=` 参数）。 */
export function buildRecipeShareUrl(state: EditState, includeExposure: boolean): string {
  const payload = encodeRecipeHashPayload(state, includeExposure);
  const url = new URL(window.location.href);
  url.searchParams.delete('stock');
  url.searchParams.delete('paper');
  url.hash = `r=${payload}`;
  return url.toString();
}

export interface DecodedRecipeCandidate {
  state: EditState;
  hasExposure: boolean;
  hasCustomPaper: boolean;
}

const num = (value: unknown, fallback: number): number =>
  typeof value === 'number' && Number.isFinite(value) ? value : fallback;

const str = <T extends string>(value: unknown, fallback: T): T =>
  typeof value === 'string' && value.length > 0 ? (value as T) : fallback;

/**
 * 第 1 版旧链接的光晕倍率换成 0–100：和引擎 `migrate_8_to_9` 一样乘 25、夹到 [0, 100]；
 * 没写 `h` 的是旧默认 1 倍，正好对应新默认 25。
 */
export function migrateRecipeHalationV1(h: unknown): number {
  if (typeof h !== 'number' || !Number.isFinite(h)) {
    return DEFAULT_RECIPE_V1.film.halation * 25;
  }
  return Math.min(Math.max(h * 25, 0), 100);
}

/** 解出两版共用的短键；`base` 是这一版的默认编辑状态（第 1 版的光晕另算）。 */
function decodeCommon(parsed: CompactRecipeCommon, base: EditState): EditState {
  return {
    film: {
      stock: str(parsed.s, base.film.stock),
      frame: str(parsed.f, base.film.frame),
      base_exposure: 0,
      exposure: num(parsed.e, base.film.exposure),
      temperature: base.film.temperature,
      tint: base.film.tint,
      halation: num(parsed.h, base.film.halation),
      grain: num(parsed.g, base.film.grain),
      bw_filter: str(parsed.bf, base.film.bw_filter),
    },
    print: {
      paper: str(parsed.p, base.print.paper),
      bw_paper: str(parsed.bp, base.print.bw_paper),
      bw_grade: num(parsed.bg, base.print.bw_grade),
      surface: str(parsed.sf, base.print.surface),
      exposure: num(parsed.pe, base.print.exposure),
      cyan: num(parsed.c, base.print.cyan),
      magenta: num(parsed.m, base.print.magenta),
      yellow: num(parsed.y, base.print.yellow),
    },
    tone: { ...base.tone },
    border: { ...base.border },
  };
}

/** 把配方 JSON 解成编辑状态：`v === 1` 按旧规则迁移，`v === 2/3` 走新规则，其余版本返回 `null`。 */
export function decodeRecipeObject(parsed: unknown): EditState | null {
  if (!parsed || typeof parsed !== 'object') return null;
  const version = (parsed as { v?: unknown }).v;
  if (version === 1) {
    const v1 = parsed as CompactRecipeV1;
    const state = decodeCommon(v1, cloneDefaultEditState());
    // 第 1 版的 `l`（场景光源）与 `d`（DIR）直接丢掉；光晕倍率换算到 0–100。
    state.film.halation = migrateRecipeHalationV1(v1.h);
    return state;
  }
  if (version === 2 || version === 3) {
    const v2 = parsed as CompactRecipeV2 | CompactRecipeV3;
    const def = DEFAULT_EDIT_STATE;
    const state = decodeCommon(v2, cloneDefaultEditState());
    state.film.temperature = num(v2.tp, def.film.temperature);
    state.film.tint = num(v2.tt, def.film.tint);
    state.tone = {
      contrast: num(v2.ct, def.tone.contrast),
      highlights: num(v2.hl, def.tone.highlights),
      shadows: num(v2.sh, def.tone.shadows),
      saturation: num(v2.sa, def.tone.saturation),
      color_depth: num(v2.cd, def.tone.color_depth),
    };
    if (version === 3) {
      const v3 = parsed as CompactRecipeV3;
      const rawStyle = (v3.bs as string | undefined) === 'strip' ? 'strip_135' : v3.bs;
      state.border = {
        style: str(rawStyle, def.border.style),
        width: num(v3.bw, def.border.width),
        paper_tone: str(v3.bt, def.border.paper_tone),
        inner_black: typeof v3.bi === 'boolean' ? v3.bi : def.border.inner_black,
      };
    }
    return state;
  }
  return null;
}

/** 从 `window.location.hash` 提取并解码 `#r=...` 候选配方（仍需经引擎 `validateState` 校验）。 */
export function extractRecipeFromHash(hash: string): DecodedRecipeCandidate | null {
  const clean = hash.startsWith('#') ? hash.slice(1) : hash;
  if (!clean) return null;

  let encoded: string | null = null;
  for (const part of clean.split('&')) {
    if (part.startsWith('r=')) {
      encoded = part.slice(2);
      break;
    }
  }
  if (!encoded || encoded.length > 4096) return null;

  try {
    const bytes = base64UrlToBytes(encoded);
    const json = new TextDecoder().decode(bytes);
    const parsed = JSON.parse(json) as Partial<
      CompactRecipeV3 | CompactRecipeV2 | CompactRecipeV1
    >;
    const state = decodeRecipeObject(parsed);
    if (!state) return null;
    return {
      state,
      hasExposure: typeof parsed.e === 'number',
      hasCustomPaper: typeof parsed.p === 'string' && parsed.p.length > 0,
    };
  } catch {
    return null;
  }
}

export function clearRecipeHashFromUrl(): void {
  try {
    const url = new URL(window.location.href);
    if (url.hash.includes('r=')) {
      url.hash = '';
      window.history.replaceState(null, '', url.toString());
    }
  } catch {
    // ignore history errors
  }
}

/**
 * 从暗房入口查询参数（`/?stock=<id>` / `/?paper=<id>`，W4 SEO 详情页 CTA 直达）提取初始胶片/相纸预设：
 * - 支持全部 6 种介质品类（彩负、反转片、黑白负片、彩纸、电影正片 2383、黑白相纸）；
 * - 若 `?stock=` 指向相纸/电影正片，自动智能映射为相纸并搭配合适负片；
 * - 返回的候选状态仍须交由引擎 `validateState` 校验。
 */
export function extractStockPresetFromSearch(search: string): DecodedRecipeCandidate | null {
  if (!search) return null;
  const params = new URLSearchParams(search);
  const rawStock = params.get('stock')?.trim() || null;
  const rawPaper = params.get('paper')?.trim() || null;
  if (!rawStock && !rawPaper) return null;

  const state = cloneDefaultEditState();
  let hasCustomPaper = false;
  let matchedAny = false;

  if (rawStock) {
    const entry = CATALOG_BY_ID.get(rawStock);
    if (entry) {
      matchedAny = true;
      if (entry.kind === 'negative') {
        state.film.stock = entry.id;
        if (entry.recommendedPaper) {
          state.print.paper = entry.recommendedPaper;
        }
      } else if (entry.kind === 'reversal' || entry.kind === 'bw_negative') {
        state.film.stock = entry.id;
      } else if (entry.kind === 'paper' || entry.kind === 'print_film') {
        state.print.paper = entry.id;
        hasCustomPaper = true;
        if (entry.pairedBy.length > 0) {
          state.film.stock = entry.pairedBy[0];
        }
      } else if (entry.kind === 'bw_paper') {
        state.print.bw_paper = entry.id;
        state.film.stock = 'kodak-tri-x-400';
        hasCustomPaper = true;
      }
    }
  }

  if (rawPaper) {
    if (rawPaper === 'direct-scan-standard' || rawPaper === 'direct-scan-soft') {
      matchedAny = true;
      state.print.paper = rawPaper;
      hasCustomPaper = true;
    } else {
      const entry = CATALOG_BY_ID.get(rawPaper);
      if (entry && (entry.kind === 'paper' || entry.kind === 'print_film')) {
        matchedAny = true;
        state.print.paper = entry.id;
        hasCustomPaper = true;
        if (!rawStock && entry.pairedBy.length > 0) {
          state.film.stock = entry.pairedBy[0];
        }
      } else if (entry && entry.kind === 'bw_paper') {
        matchedAny = true;
        state.print.bw_paper = entry.id;
        if (!rawStock) {
          state.film.stock = 'kodak-tri-x-400';
        }
        hasCustomPaper = true;
      }
    }
  }

  if (!matchedAny) return null;
  return {
    state,
    hasExposure: false,
    hasCustomPaper,
  };
}

export function clearStockQueryFromUrl(): void {
  try {
    const url = new URL(window.location.href);
    if (url.searchParams.has('stock') || url.searchParams.has('paper')) {
      url.searchParams.delete('stock');
      url.searchParams.delete('paper');
      window.history.replaceState(null, '', url.toString());
    }
  } catch {
    // ignore history errors
  }
}
