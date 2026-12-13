/**
 * Web 端轻量外观与暗房偏好设置（持久化于浏览器 localStorage，PRV-01 零远端上报）。
 * 默认暗钛深色（Titanium）机身与 18% 中灰（Neutral Gray）观片舱衬底。
 */

import type { ExportFormat, ExportSpace } from '../engine/types';

export type AppearanceMode = 'light' | 'dark' | 'system';

export type StageMatTone = 'dark-charcoal' | 'neutral-gray' | 'deep-black';

export const STAGE_MAT_CYCLE: readonly StageMatTone[] = [
  'neutral-gray',
  'dark-charcoal',
  'deep-black',
];

export const DEFAULT_EXPORT_QUALITY = 95;
export const MIN_EXPORT_QUALITY = 50;
export const MAX_EXPORT_QUALITY = 100;

export function clampExportQuality(quality: unknown): number {
  if (typeof quality !== 'number' || !Number.isFinite(quality)) {
    return DEFAULT_EXPORT_QUALITY;
  }
  return Math.max(MIN_EXPORT_QUALITY, Math.min(MAX_EXPORT_QUALITY, Math.round(quality)));
}

export interface StudioSettings {
  appearance: AppearanceMode;
  stageMat: StageMatTone;
  exportFormat: ExportFormat;
  exportSpace: ExportSpace;
  /** JPEG 导出质量（50–100，默认 95）。 */
  exportQuality: number;
  /** 左侧胶片工坊栏、底部照片条、右侧参数工坊栏是否展开（手动开合时记下，和桌面端一致）。 */
  sidebarVisible: boolean;
  filmstripVisible: boolean;
  inspectorVisible: boolean;
  /** 底部照片条是否合并同名 RAW+JPG（默认开启，优先 RAW）。 */
  dedupRawJpg: boolean;
  /** 底部照片条是否按修改时间排序（默认 false，按名称自然序）。 */
  filmstripSortByTime: boolean;
}

const STORAGE_KEY = 'komo.web.settings.v1';

export const DEFAULT_SETTINGS: StudioSettings = {
  appearance: 'dark',
  stageMat: 'neutral-gray',
  exportFormat: 'jpeg8',
  exportSpace: 'srgb',
  exportQuality: DEFAULT_EXPORT_QUALITY,
  sidebarVisible: true,
  filmstripVisible: true,
  inspectorVisible: true,
  dedupRawJpg: true,
  filmstripSortByTime: false,
};

export function loadStudioSettings(): StudioSettings {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_SETTINGS;
    const parsed = JSON.parse(raw) as Partial<StudioSettings> & { stageMat?: string };
    const appearance: AppearanceMode =
      parsed.appearance === 'dark' || parsed.appearance === 'light' || parsed.appearance === 'system'
        ? parsed.appearance
        : DEFAULT_SETTINGS.appearance;
    const stageMat: StageMatTone = STAGE_MAT_CYCLE.includes(parsed.stageMat as StageMatTone)
      ? (parsed.stageMat as StageMatTone)
      : DEFAULT_SETTINGS.stageMat;
    const exportFormat: ExportFormat =
      parsed.exportFormat === 'tiff16' ? 'tiff16' : 'jpeg8';
    let exportSpace: ExportSpace =
      parsed.exportSpace === 'display_p3' || parsed.exportSpace === 'adobe_rgb'
        ? parsed.exportSpace
        : 'srgb';
    if (exportFormat === 'jpeg8' && exportSpace === 'adobe_rgb') {
      exportSpace = 'display_p3';
    }
    const exportQuality = clampExportQuality(parsed.exportQuality);
    const visible = (v: unknown) => (typeof v === 'boolean' ? v : true);
    return {
      appearance,
      stageMat,
      exportFormat,
      exportSpace,
      exportQuality,
      sidebarVisible: visible(parsed.sidebarVisible),
      filmstripVisible: visible(parsed.filmstripVisible),
      inspectorVisible: visible(parsed.inspectorVisible),
      dedupRawJpg: typeof parsed.dedupRawJpg === 'boolean' ? parsed.dedupRawJpg : true,
      filmstripSortByTime: Boolean(parsed.filmstripSortByTime),
    };
  } catch {
    return DEFAULT_SETTINGS;
  }
}

/**
 * 「恢复默认设置」（和桌面端一致）：外观与观片舱衬底回到默认；
 * 面板开合、上次导出选项与界面语言保持不变。
 */
export function resetStudioSettings(current: StudioSettings): StudioSettings {
  return {
    ...DEFAULT_SETTINGS,
    exportFormat: current.exportFormat,
    exportSpace: current.exportSpace,
    exportQuality: current.exportQuality,
    sidebarVisible: current.sidebarVisible,
    filmstripVisible: current.filmstripVisible,
    inspectorVisible: current.inspectorVisible,
  };
}

export function saveStudioSettings(settings: StudioSettings): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // ignore storage errors
  }
}

export function resolveTheme(mode: AppearanceMode): 'dark' | 'light' {
  if (mode === 'dark' || mode === 'light') return mode;
  if (typeof window !== 'undefined' && window.matchMedia('(prefers-color-scheme: dark)').matches) {
    return 'dark';
  }
  return 'light';
}

export function applyStudioSettingsToDom(settings: StudioSettings): 'dark' | 'light' {
  const resolved = resolveTheme(settings.appearance);
  const root = document.documentElement;
  root.setAttribute('data-theme', resolved);
  root.setAttribute('data-stage-mat', settings.stageMat);
  return resolved;
}

export function nextStageMat(current: StageMatTone): StageMatTone {
  const idx = STAGE_MAT_CYCLE.indexOf(current);
  if (idx < 0) return 'neutral-gray';
  return STAGE_MAT_CYCLE[(idx + 1) % STAGE_MAT_CYCLE.length];
}
