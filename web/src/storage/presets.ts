/**
 * 本地预设管理（UX-04 / D-37 / WEB-03）：
 * - 全部预设以标准引擎第 9 版 `.spektrum` TOML 文本存储于浏览器本地 IndexedDB；
 * - 支持 `.spektrum` 文件导入与导出，与桌面端/移动端 100% 双向无损互通；
 * - 名称校验限制最长 64 字符并禁止非法路径字符（见 `docs/design/desktop-ui.md` 第 5 节）。
 */

import { idbDeletePreset, idbListPresets, idbPutPreset } from './idb';
import type { PresetRecord } from './idb';

export type { PresetRecord };

export const MAX_PRESET_NAME_LEN = 64;

const FORBIDDEN_CHARS = /[/\\:*?"<>|\x00-\x1f]/;

export type PresetNameError = 'empty_name' | 'too_long' | 'invalid_name';

export function validatePresetName(raw: string): { ok: true; name: string } | { ok: false; error: PresetNameError } {
  const trimmed = raw.trim();
  if (!trimmed) return { ok: false, error: 'empty_name' };
  if (trimmed.length > MAX_PRESET_NAME_LEN) return { ok: false, error: 'too_long' };
  if (trimmed === '.' || trimmed === '..' || FORBIDDEN_CHARS.test(trimmed)) {
    return { ok: false, error: 'invalid_name' };
  }
  return { ok: true, name: trimmed };
}

export async function listPresets(): Promise<PresetRecord[]> {
  return idbListPresets();
}

export async function savePreset(name: string, toml: string): Promise<PresetRecord> {
  const record: PresetRecord = {
    name,
    toml,
    updatedAt: Date.now(),
  };
  await idbPutPreset(record);
  return record;
}

export async function deletePreset(name: string): Promise<void> {
  await idbDeletePreset(name);
}

/** 触发下载标准第 9 版 `.spektrum` 预设文件（供跨设备与桌面端无损互通）。 */
export function downloadSpektrumPresetFile(name: string, toml: string): void {
  const safeName = name.trim().replace(FORBIDDEN_CHARS, '_') || 'spektrum-preset';
  const fileName = safeName.endsWith('.spektrum') ? safeName : `${safeName}.spektrum`;
  const blob = new Blob([toml], { type: 'text/plain;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = fileName;
  a.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 5_000);
}
