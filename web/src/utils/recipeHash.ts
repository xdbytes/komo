/**
 * 纯本地 URL Hash 配方分享编解码（`/#r=...`，PRV-01 / WEB-03）：
 * - 零服务端请求、零账号，全部状态编码进 URL Hash 片段（浏览器不会把 Hash 发给任何服务器）；
 * - 仅编码相对默认 `EditState` 的非默认字段，保持链接紧凑美观；
 * - 默认不包含个人照片的负片曝光（遵循「包含负片曝光」设置）；
 * - 解码后必须交由引擎 `validateState` 校验（单一真相源，绝不信任未校验外部输入）。
 */

import type { EditState } from '../engine/types';

export const DEFAULT_EDIT_STATE: EditState = {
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
};

interface CompactRecipeV1 {
  v: 1;
  s?: string; // film.stock
  f?: EditState['film']['frame'];
  l?: EditState['film']['light'];
  e?: number; // film.exposure（仅显式勾选包含负片曝光时写入）
  h?: number; // film.halation
  d?: number; // film.dir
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

/** 将当前 `EditState` 编码为紧凑 Base64URL 配方串（仅含非默认字段）。 */
export function encodeRecipeHashPayload(state: EditState, includeExposure: boolean): string {
  const def = DEFAULT_EDIT_STATE;
  const compact: CompactRecipeV1 = { v: 1 };

  if (state.film.stock !== def.film.stock) compact.s = state.film.stock;
  if (state.film.frame !== def.film.frame) compact.f = state.film.frame;
  if (state.film.light !== def.film.light) compact.l = state.film.light;
  if (includeExposure) compact.e = roundClean(state.film.exposure, 2);
  if (Math.abs(state.film.halation - def.film.halation) > 1e-4) {
    compact.h = roundClean(state.film.halation, 2);
  }
  if (Math.abs(state.film.dir - def.film.dir) > 1e-4) {
    compact.d = roundClean(state.film.dir, 2);
  }
  if (Math.abs(state.film.grain - def.film.grain) > 1e-4) {
    compact.g = roundClean(state.film.grain, 2);
  }
  if (state.film.bw_filter !== def.film.bw_filter) compact.bf = state.film.bw_filter;

  if (state.print.paper !== def.print.paper) compact.p = state.print.paper;
  if (state.print.bw_paper !== def.print.bw_paper) compact.bp = state.print.bw_paper;
  if (Math.abs(state.print.bw_grade - def.print.bw_grade) > 1e-4) {
    compact.bg = roundClean(state.print.bw_grade, 1);
  }
  if (state.print.surface !== def.print.surface) compact.sf = state.print.surface;
  if (Math.abs(state.print.exposure - def.print.exposure) > 1e-4) {
    compact.pe = roundClean(state.print.exposure, 2);
  }
  if (Math.abs(state.print.cyan - def.print.cyan) > 1e-4) {
    compact.c = roundClean(state.print.cyan, 1);
  }
  if (Math.abs(state.print.magenta - def.print.magenta) > 1e-4) {
    compact.m = roundClean(state.print.magenta, 1);
  }
  if (Math.abs(state.print.yellow - def.print.yellow) > 1e-4) {
    compact.y = roundClean(state.print.yellow, 1);
  }

  const json = JSON.stringify(compact);
  const bytes = new TextEncoder().encode(json);
  return bytesToBase64Url(bytes);
}

/** 生成包含 `#r=...` 的完整本地分享链接。 */
export function buildRecipeShareUrl(state: EditState, includeExposure: boolean): string {
  const payload = encodeRecipeHashPayload(state, includeExposure);
  const url = new URL(window.location.href);
  url.hash = `r=${payload}`;
  return url.toString();
}

export interface DecodedRecipeCandidate {
  state: EditState;
  hasExposure: boolean;
  hasCustomPaper: boolean;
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
    const parsed = JSON.parse(json) as Partial<CompactRecipeV1>;
    if (!parsed || typeof parsed !== 'object' || parsed.v !== 1) return null;

    const def = DEFAULT_EDIT_STATE;
    const state: EditState = {
      film: {
        stock: typeof parsed.s === 'string' && parsed.s.length > 0 ? parsed.s : def.film.stock,
        frame: typeof parsed.f === 'string' ? (parsed.f as EditState['film']['frame']) : def.film.frame,
        light: typeof parsed.l === 'string' ? (parsed.l as EditState['film']['light']) : def.film.light,
        exposure: typeof parsed.e === 'number' ? parsed.e : def.film.exposure,
        halation: typeof parsed.h === 'number' ? parsed.h : def.film.halation,
        dir: typeof parsed.d === 'number' ? parsed.d : def.film.dir,
        grain: typeof parsed.g === 'number' ? parsed.g : def.film.grain,
        bw_filter:
          typeof parsed.bf === 'string'
            ? (parsed.bf as EditState['film']['bw_filter'])
            : def.film.bw_filter,
      },
      print: {
        paper: typeof parsed.p === 'string' && parsed.p.length > 0 ? parsed.p : def.print.paper,
        bw_paper:
          typeof parsed.bp === 'string' && parsed.bp.length > 0 ? parsed.bp : def.print.bw_paper,
        bw_grade: typeof parsed.bg === 'number' ? parsed.bg : def.print.bw_grade,
        surface:
          typeof parsed.sf === 'string'
            ? (parsed.sf as EditState['print']['surface'])
            : def.print.surface,
        exposure: typeof parsed.pe === 'number' ? parsed.pe : def.print.exposure,
        cyan: typeof parsed.c === 'number' ? parsed.c : def.print.cyan,
        magenta: typeof parsed.m === 'number' ? parsed.m : def.print.magenta,
        yellow: typeof parsed.y === 'number' ? parsed.y : def.print.yellow,
      },
    };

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
