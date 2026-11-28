import type { EditState, ParamSpec, StockGallery, StockTile } from '../engine/types';
import type { LocaleKey } from '../i18n';

export type TranslateFn = (key: LocaleKey, vars?: Record<string, string | number>) => string;

export function isMacPlatform(): boolean {
  if (typeof navigator === 'undefined') return true;
  const plat = (
    (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform ||
    navigator.platform ||
    navigator.userAgent ||
    ''
  ).toLowerCase();
  return plat.includes('mac');
}

/** 按 ParamSpec 步长对齐并夹在 [min, max] 范围内（与 Rust spektrum_core::edit::ParamSpec::snap 对齐）。 */
export function snapParam(spec: ParamSpec, raw: number): number {
  const clamped = Math.max(spec.min, Math.min(spec.max, raw));
  const steps = Math.round(clamped / spec.step);
  const snapped = Number((steps * spec.step).toFixed(6));
  const bounded = Math.max(spec.min, Math.min(spec.max, snapped));
  return Object.is(bounded, -0) ? 0 : bounded;
}

/** 按 ParamSpec 格式化显示文本（含 Ilford 反差号数 00 / 0 / 0.5 .. 5 与带符号小数）。 */
export function formatParam(spec: ParamSpec, raw: number): string {
  const v = snapParam(spec, raw);
  if (spec.style === 'grade') {
    if (v <= -0.25) return '00';
    return Math.abs(v - Math.round(v)) < 1e-6 ? Math.round(v).toString() : v.toFixed(1);
  }
  const absFixed = Math.abs(v).toFixed(spec.decimals);
  if (v < -1e-9) return `−${absFixed}`;
  if (spec.signed && v > 1e-9) return `+${absFixed}`;
  return absFixed;
}

/** 解析数值框输入文本（支持负号 `−` / `-`、反差号数 `00` / `½`）。 */
export function parseParam(spec: ParamSpec, text: string): number | null {
  const trimmed = text.trim().replace(/−/g, '-').replace(/½/g, '.5');
  if (!trimmed) return null;
  if (spec.style === 'grade' && trimmed === '00') {
    return snapParam(spec, -0.5);
  }
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) return null;
  return snapParam(spec, parsed);
}

export interface FrameMeta {
  id: EditState['film']['frame'];
  shortLabel: (t: TranslateFn) => string;
  description: (t: TranslateFn) => string;
  longEdgeMm: string;
}

export const FRAME_OPTIONS: readonly FrameMeta[] = [
  {
    id: 'super16',
    shortLabel: () => 'S16',
    description: (t) => t('inspector.frame_super16'),
    longEdgeMm: '12.35 mm',
  },
  {
    id: 'half',
    shortLabel: (t) => t('inspector.frame_half_label'),
    description: (t) => t('inspector.frame_half'),
    longEdgeMm: '24 mm',
  },
  {
    id: '135',
    shortLabel: () => '135',
    description: (t) => t('inspector.frame_135'),
    longEdgeMm: '36 mm',
  },
  {
    id: '6x6',
    shortLabel: () => '645/66',
    description: (t) => t('inspector.frame_6x6'),
    longEdgeMm: '56 mm',
  },
  {
    id: '6x7',
    shortLabel: () => '67',
    description: (t) => t('inspector.frame_6x7'),
    longEdgeMm: '69 mm',
  },
  {
    id: '6x9',
    shortLabel: () => '69',
    description: (t) => t('inspector.frame_6x9'),
    longEdgeMm: '82.6 mm',
  },
];

export interface LightMeta {
  id: EditState['film']['light'];
  shortLabel: (t: TranslateFn) => string;
  valueLabel: (t: TranslateFn) => string;
  description: (t: TranslateFn) => string;
}

export const LIGHT_OPTIONS: readonly LightMeta[] = [
  {
    id: 'matched',
    shortLabel: (t) => t('inspector.light_matched_label'),
    valueLabel: (t) => t('inspector.light_matched_value'),
    description: (t) => t('inspector.light_matched'),
  },
  {
    id: 'D55',
    shortLabel: () => 'D55',
    valueLabel: () => '5500 K',
    description: (t) => t('inspector.light_d55'),
  },
  {
    id: 'D65',
    shortLabel: () => 'D65',
    valueLabel: () => '6500 K',
    description: (t) => t('inspector.light_d65'),
  },
  {
    id: 'blackbody-3200',
    shortLabel: (t) => t('inspector.light_3200_label'),
    valueLabel: () => '3200 K',
    description: (t) => t('inspector.light_3200'),
  },
  {
    id: 'A',
    shortLabel: () => 'A',
    valueLabel: () => '2856 K',
    description: (t) => t('inspector.light_a'),
  },
];

export interface BwFilterMeta {
  id: EditState['film']['bw_filter'];
  shortLabel: (t: TranslateFn) => string;
  description: (t: TranslateFn) => string;
  wratten: string | null;
  dotClass?: string;
}

export const BW_FILTER_OPTIONS: readonly BwFilterMeta[] = [
  {
    id: 'none',
    shortLabel: (t) => t('inspector.lens_none'),
    description: (t) => t('inspector.lens_none_tooltip'),
    wratten: null,
  },
  {
    id: 'yellow',
    shortLabel: (t) => t('inspector.lens_yellow'),
    description: (t) => t('inspector.lens_yellow_tooltip'),
    wratten: 'No. 8',
    dotClass: 'bg-studio-lens-yellow',
  },
  {
    id: 'orange',
    shortLabel: (t) => t('inspector.lens_orange'),
    description: (t) => t('inspector.lens_orange_tooltip'),
    wratten: 'No. 21',
    dotClass: 'bg-studio-lens-orange',
  },
  {
    id: 'red',
    shortLabel: (t) => t('inspector.lens_red'),
    description: (t) => t('inspector.lens_red_tooltip'),
    wratten: 'No. 25',
    dotClass: 'bg-studio-lens-red',
  },
  {
    id: 'green',
    shortLabel: (t) => t('inspector.lens_green'),
    description: (t) => t('inspector.lens_green_tooltip'),
    wratten: 'No. 58',
    dotClass: 'bg-studio-lens-green',
  },
];

export interface PrintSurfaceMeta {
  id: EditState['print']['surface'];
  shortLabel: (t: TranslateFn) => string;
  description: (t: TranslateFn) => string;
  flareLabel: string;
}

export const PRINT_SURFACE_OPTIONS: readonly PrintSurfaceMeta[] = [
  {
    id: 'clean',
    shortLabel: (t) => t('inspector.surface_clean'),
    description: (t) => t('inspector.surface_clean_tooltip'),
    flareLabel: '0%',
  },
  {
    id: 'glossy',
    shortLabel: (t) => t('inspector.surface_glossy'),
    description: (t) => t('inspector.surface_glossy_tooltip'),
    flareLabel: '0.5%',
  },
  {
    id: 'lustre',
    shortLabel: (t) => t('inspector.surface_lustre'),
    description: (t) => t('inspector.surface_lustre_tooltip'),
    flareLabel: '1.2%',
  },
  {
    id: 'matte',
    shortLabel: (t) => t('inspector.surface_matte'),
    description: (t) => t('inspector.surface_matte_tooltip'),
    flareLabel: '2.5%',
  },
];

export function isDirectScanId(id: string): boolean {
  return id === 'direct-scan-standard' || id === 'direct-scan-soft';
}

export function findStockTile(gallery: StockGallery | null, id: string): StockTile | null {
  if (!gallery) return null;
  for (const [, tiles] of gallery.negative_groups) {
    const found = tiles.find((t) => t.id === id);
    if (found) return found;
  }
  for (const [, tiles] of gallery.reversal_groups) {
    const found = tiles.find((t) => t.id === id);
    if (found) return found;
  }
  for (const [, tiles] of gallery.bw_negative_groups) {
    const found = tiles.find((t) => t.id === id);
    if (found) return found;
  }
  const paper =
    gallery.print_tiles.find((t) => t.id === id) ??
    gallery.bw_paper_tiles.find((t) => t.id === id) ??
    gallery.direct_scan_tiles.find((t) => t.id === id);
  return paper ?? null;
}

export function getActiveFilmKind(
  gallery: StockGallery | null,
  stockId: string,
): 'negative' | 'reversal' | 'bw_negative' {
  const tile = findStockTile(gallery, stockId);
  if (tile?.kind === 'reversal') return 'reversal';
  if (tile?.kind === 'bw_negative') return 'bw_negative';
  return 'negative';
}

/** 实体反射相纸才支持纸面质感（电影正片 VISION 2383、底片直扫与反转片隐藏并保留原值）。 */
export function supportsPrintSurface(gallery: StockGallery | null, state: EditState): boolean {
  const filmKind = getActiveFilmKind(gallery, state.film.stock);
  if (filmKind === 'reversal') return false;
  if (filmKind === 'bw_negative') return true;
  if (isDirectScanId(state.print.paper)) return false;
  const paperTile = findStockTile(gallery, state.print.paper);
  if (paperTile?.kind === 'print_film') return false;
  return true;
}

/** 生成与桌面端 100% 一致的胶片名与相纸名（彩色正片直扫时 `paperName = null`）。 */
export function formatRecipeParts(
  state: EditState,
  gallery: StockGallery | null,
  gradeSpec: ParamSpec | null,
  t: TranslateFn,
): { filmName: string; paperName: string | null } {
  const filmTile = findStockTile(gallery, state.film.stock);
  const filmName = filmTile?.name ?? state.film.stock;
  const filmKind = getActiveFilmKind(gallery, state.film.stock);

  if (filmKind === 'reversal') {
    return { filmName, paperName: null };
  }

  const surfaceOpt = PRINT_SURFACE_OPTIONS.find((s) => s.id === state.print.surface);
  const surfaceText =
    state.print.surface !== 'clean' && surfaceOpt ? surfaceOpt.shortLabel(t) : null;

  if (filmKind === 'bw_negative') {
    const filterOpt = BW_FILTER_OPTIONS.find((f) => f.id === state.film.bw_filter);
    const filmPart =
      state.film.bw_filter !== 'none' && filterOpt
        ? `${filmName} · ${filterOpt.shortLabel(t)}`
        : filmName;
    const bwPaperTile = findStockTile(gallery, state.print.bw_paper);
    const bwPaperName = bwPaperTile?.name ?? state.print.bw_paper;
    const gradeStr = gradeSpec
      ? formatParam(gradeSpec, state.print.bw_grade)
      : state.print.bw_grade.toString();
    const paperPart = surfaceText
      ? t('inspector.paper_with_grade_surface', {
          paper: bwPaperName,
          grade: gradeStr,
          surface: surfaceText,
        })
      : t('inspector.paper_with_grade', {
          paper: bwPaperName,
          grade: gradeStr,
        });
    return { filmName: filmPart, paperName: paperPart };
  }

  if (state.print.paper === 'direct-scan-standard') {
    return { filmName, paperName: t('inspector.direct_neg_scan_standard_full') };
  }
  if (state.print.paper === 'direct-scan-soft') {
    return { filmName, paperName: t('inspector.direct_neg_scan_soft_full') };
  }

  const paperTile = findStockTile(gallery, state.print.paper);
  const paperName = paperTile?.name ?? state.print.paper;
  const paperPart =
    supportsPrintSurface(gallery, state) && surfaceText
      ? t('inspector.paper_with_surface', { paper: paperName, surface: surfaceText })
      : paperName;
  return { filmName, paperName: paperPart };
}

/** 生成与桌面端舞台页头 100% 一致的当前胶片/相纸配方字符串。 */
export function formatRecipeSubtitle(
  state: EditState,
  gallery: StockGallery | null,
  gradeSpec: ParamSpec | null,
  t: TranslateFn,
): string {
  const { filmName, paperName } = formatRecipeParts(state, gallery, gradeSpec, t);
  return paperName ? `${filmName} → ${paperName}` : filmName;
}

export function fileFormatTag(fileName: string): string {
  const dot = fileName.lastIndexOf('.');
  if (dot < 0 || dot === fileName.length - 1) return 'IMG';
  const ext = fileName.slice(dot + 1).toUpperCase();
  if (ext === 'JPEG') return 'JPG';
  if (ext === 'TIFF') return 'TIF';
  return ext.slice(0, 4);
}

/** 选区缩略图画框宽高比（对齐 desktop stock.rs：限制在 1.0–2.0，默认 1.5）。 */
export function tileAspect(photoW?: number, photoH?: number): number {
  if (!photoW || !photoH) return 1.5;
  const ratio = photoW / Math.max(1, photoH);
  return Math.max(1.0, Math.min(2.0, ratio));
}

export function tileFitsPhoto(photoW?: number, photoH?: number): boolean {
  if (!photoW || !photoH) return true;
  const ratio = photoW / Math.max(1, photoH);
  return ratio >= 1.0 && ratio <= 2.0;
}
