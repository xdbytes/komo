/**
 * 暗房默认编辑状态与 SEO 胶片详情页直达参数解析（`/?stock=<id>` / `/?paper=<id>`）。
 */

import { CATALOG_BY_ID } from '../data/catalog.generated';
import type { Composition, EditState } from '../engine/types';
import { cloneToneCurve, createDefaultToneCurve } from './toneCurve';

export const DEFAULT_COMPOSITION: Composition = {
  crop: [0, 0, 1, 1],
  quarter_turns: 0,
  mirror_x: false,
  straighten_degrees: 0,
};

export function cloneComposition(c?: Composition | null): Composition {
  if (!c) {
    return {
      crop: [0, 0, 1, 1],
      quarter_turns: 0,
      mirror_x: false,
      straighten_degrees: 0,
    };
  }
  return {
    crop: [c.crop[0], c.crop[1], c.crop[2], c.crop[3]],
    ...(c.aspect ? { aspect: [c.aspect[0], c.aspect[1]] as [number, number] } : {}),
    quarter_turns: c.quarter_turns,
    mirror_x: c.mirror_x,
    straighten_degrees: c.straighten_degrees,
  };
}

export function isDefaultComposition(c?: Composition | null): boolean {
  if (!c) return true;
  return (
    c.crop[0] === 0 &&
    c.crop[1] === 0 &&
    c.crop[2] === 1 &&
    c.crop[3] === 1 &&
    !c.mirror_x &&
    c.quarter_turns === 0 &&
    c.straighten_degrees === 0 &&
    !c.aspect
  );
}

export const DEFAULT_EDIT_STATE: EditState = {
  vignette: 'off',
  grain: {
    roughness: 'weak',
    size: 'small',
  },
  film: {
    stock: 'kodak-portra-400',
    bw_filter: 'none',
    exposure: 0,
    base_exposure: 0,
    temperature: 0,
    tint: 0,
    halation: 25,
  },
  tone: {
    contrast: 0,
    highlights: 0,
    shadows: 0,
    saturation: 0,
    color_depth: 0,
  },
  curve: createDefaultToneCurve(),
  print: {
    paper: 'kodak-supra-endura',
    bw_paper: 'ilford-multigrade-v-rc',
    surface: 'clean',
    exposure: 0,
    cyan: 0,
    magenta: 0,
    yellow: 0,
    bw_grade: 2.0,
  },
  border: {
    style: 'none',
    width: 1.0,
    paper_tone: 'warm_white',
    inner_black: true,
  },
  composition: cloneComposition(),
  date_stamp: {
    mode: 'off',
  },
};

export function cloneDefaultEditState(): EditState {
  return {
    vignette: DEFAULT_EDIT_STATE.vignette,
    grain: { ...DEFAULT_EDIT_STATE.grain },
    film: { ...DEFAULT_EDIT_STATE.film },
    tone: { ...DEFAULT_EDIT_STATE.tone },
    curve: cloneToneCurve(DEFAULT_EDIT_STATE.curve),
    print: { ...DEFAULT_EDIT_STATE.print },
    border: { ...DEFAULT_EDIT_STATE.border },
    composition: cloneComposition(),
    date_stamp: { ...DEFAULT_EDIT_STATE.date_stamp },
  };
}

export interface DecodedStockQuery {
  state: EditState;
  hasCustomPaper: boolean;
}

const RETIRED_STOCK_ALIASES: Record<string, string> = {
  'fujicolor-pro-160c': 'fujicolor-superia-xtra-400',
  'fujicolor-c200': 'fujicolor-superia-xtra-400',
  'kodak-ektachrome-e100vs': 'kodak-ektachrome-e100',
  'kodak-double-x-5222': 'kodak-tri-x-400',
  'fujicolor-pro-160s': 'fujicolor-pro-400h',
  'kodak-portra-800': 'kodak-portra-400',
  'kodak-vision-premier-2393': 'kodak-vision-2383',
  'kodak-vision3-50d': 'kodak-vision3-500t',
  'kodak-vision3-200t': 'kodak-vision3-500t',
  'kodak-vision3-250d': 'kodak-vision3-500t',
};

function canonicalStockId(id: string): string {
  return RETIRED_STOCK_ALIASES[id] ?? id;
}

/**
 * 从暗房入口查询参数（`/?stock=<id>` / `/?paper=<id>`，SEO 详情页 CTA 直达）提取初始胶片/相纸组合：
 * - 支持全部 6 种介质品类（彩负、反转片、黑白负片、彩纸、电影正片 2383、黑白相纸）；
 * - 若 `?stock=` 指向相纸/电影正片，自动智能映射为相纸并搭配合适负片；
 * - 返回的候选状态仍须交由引擎 `validateState` 校验。
 */
export function extractStockPresetFromSearch(search: string): DecodedStockQuery | null {
  if (!search) return null;
  const params = new URLSearchParams(search);
  const rawStockParam = params.get('stock')?.trim() || null;
  const rawStock = rawStockParam ? canonicalStockId(rawStockParam) : null;
  const rawPaperParam = params.get('paper')?.trim() || null;
  const rawPaper = rawPaperParam ? canonicalStockId(rawPaperParam) : null;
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
