/**
 * Web 端轻量外观与暗房偏好设置（持久化于浏览器 localStorage，PRV-01 零远端上报）。
 */

export type AppearanceMode = 'dark' | 'light' | 'system';

export type StageMatTone = 'neutral-gray' | 'dark-charcoal' | 'deep-black' | 'follow-theme';

export const STAGE_MAT_CYCLE: readonly StageMatTone[] = [
  'neutral-gray',
  'dark-charcoal',
  'deep-black',
  'follow-theme',
];

export const DEFAULT_GLASS_TRANSPARENCY = 0.48;
export const MAX_GLASS_TRANSPARENCY = 0.85;

export interface StudioSettings {
  appearance: AppearanceMode;
  glassTransparency: number;
  stageMat: StageMatTone;
}

const STORAGE_KEY = 'spektrum.web.settings.v1';

export const DEFAULT_SETTINGS: StudioSettings = {
  appearance: 'dark',
  glassTransparency: DEFAULT_GLASS_TRANSPARENCY,
  stageMat: 'neutral-gray',
};

export function clampGlassTransparency(v: number): number {
  if (!Number.isFinite(v)) return DEFAULT_GLASS_TRANSPARENCY;
  return Math.max(0, Math.min(MAX_GLASS_TRANSPARENCY, v));
}

export function loadStudioSettings(): StudioSettings {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_SETTINGS;
    const parsed = JSON.parse(raw) as Partial<StudioSettings>;
    const appearance: AppearanceMode =
      parsed.appearance === 'dark' || parsed.appearance === 'light' || parsed.appearance === 'system'
        ? parsed.appearance
        : DEFAULT_SETTINGS.appearance;
    const stageMat: StageMatTone = STAGE_MAT_CYCLE.includes(parsed.stageMat as StageMatTone)
      ? (parsed.stageMat as StageMatTone)
      : DEFAULT_SETTINGS.stageMat;
    const glassTransparency = clampGlassTransparency(
      typeof parsed.glassTransparency === 'number'
        ? parsed.glassTransparency
        : DEFAULT_GLASS_TRANSPARENCY,
    );
    return { appearance, glassTransparency, stageMat };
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
  if (typeof window !== 'undefined' && window.matchMedia('(prefers-color-scheme: light)').matches) {
    return 'light';
  }
  return 'dark';
}

export function applyStudioSettingsToDom(settings: StudioSettings): 'dark' | 'light' {
  const resolved = resolveTheme(settings.appearance);
  const root = document.documentElement;
  root.setAttribute('data-theme', resolved);
  root.setAttribute('data-stage-mat', settings.stageMat);
  const normalized = clampGlassTransparency(settings.glassTransparency) / MAX_GLASS_TRANSPARENCY;
  root.style.setProperty('--glass-t', normalized.toFixed(4));
  return resolved;
}

export function nextStageMat(current: StageMatTone): StageMatTone {
  const idx = STAGE_MAT_CYCLE.indexOf(current);
  return STAGE_MAT_CYCLE[(idx + 1) % STAGE_MAT_CYCLE.length];
}
