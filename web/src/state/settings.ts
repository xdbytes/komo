/**
 * Web 端轻量外观与暗房偏好设置（持久化于浏览器 localStorage，PRV-01 零远端上报）。
 * 默认银白浅色（Silver）机身与暗房深炭（Dark Charcoal）观片舱衬底。
 */

import type { ExportFormat, ExportSpace } from '../engine/types';

export type AppearanceMode = 'light' | 'dark' | 'system';

export type StageMatTone = 'dark-charcoal' | 'neutral-gray' | 'deep-black';

export const STAGE_MAT_CYCLE: readonly StageMatTone[] = [
  'dark-charcoal',
  'neutral-gray',
  'deep-black',
];

export interface StudioSettings {
  appearance: AppearanceMode;
  stageMat: StageMatTone;
  /** 应用预设、粘贴参数与生成分享链接时是否包含负片曝光（默认 false，对齐 D-37）。 */
  includeExposureInPreset: boolean;
  exportFormat: ExportFormat;
  exportSpace: ExportSpace;
}

const STORAGE_KEY = 'spektrum.web.settings.v1';

export const DEFAULT_SETTINGS: StudioSettings = {
  appearance: 'light',
  stageMat: 'dark-charcoal',
  includeExposureInPreset: false,
  exportFormat: 'jpeg8',
  exportSpace: 'srgb',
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
    const includeExposureInPreset = Boolean(parsed.includeExposureInPreset);
    const exportFormat: ExportFormat =
      parsed.exportFormat === 'tiff16' ? 'tiff16' : 'jpeg8';
    let exportSpace: ExportSpace =
      parsed.exportSpace === 'display_p3' || parsed.exportSpace === 'adobe_rgb'
        ? parsed.exportSpace
        : 'srgb';
    if (exportFormat === 'jpeg8' && exportSpace === 'adobe_rgb') {
      exportSpace = 'display_p3';
    }
    return {
      appearance,
      stageMat,
      includeExposureInPreset,
      exportFormat,
      exportSpace,
    };
  } catch {
    return DEFAULT_SETTINGS;
  }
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
  if (idx < 0) return 'dark-charcoal';
  return STAGE_MAT_CYCLE[(idx + 1) % STAGE_MAT_CYCLE.length];
}
