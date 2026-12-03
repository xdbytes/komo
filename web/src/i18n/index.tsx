import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import { MESSAGES } from './generated';
import type { LocaleCode, LocaleKey } from './generated';

export type { LocaleCode, LocaleKey };

const STORAGE_KEY = 'spektrum.web.locale';

export interface LocaleMeta {
  readonly code: LocaleCode;
  /** URL 前缀，简体中文为空串（默认根路由），其余为语言代码。 */
  readonly urlPrefix: string;
  /** 对应语种小国旗图标。 */
  readonly flag: string;
  /** 原生语言名称，保证任意语言下都能一键辨识切换。 */
  readonly nativeLabel: string;
  /** 紧凑短标，用于窄顶栏与移动端。 */
  readonly shortLabel: string;
  /** Open Graph `og:locale` 格式。 */
  readonly ogLocale: string;
}

/** 严格按「中、英、韩、俄、德、西、日」顺序排列。 */
export const LOCALE_OPTIONS: readonly LocaleMeta[] = [
  { code: 'zh-CN', urlPrefix: '', flag: '🇨🇳', nativeLabel: '简体中文', shortLabel: '中文', ogLocale: 'zh_CN' },
  { code: 'en', urlPrefix: 'en', flag: '🇺🇸', nativeLabel: 'English', shortLabel: 'EN', ogLocale: 'en_US' },
  { code: 'ko', urlPrefix: 'ko', flag: '🇰🇷', nativeLabel: '한국어', shortLabel: '한국어', ogLocale: 'ko_KR' },
  { code: 'ru', urlPrefix: 'ru', flag: '🇷🇺', nativeLabel: 'Русский', shortLabel: 'RU', ogLocale: 'ru_RU' },
  { code: 'de', urlPrefix: 'de', flag: '🇩🇪', nativeLabel: 'Deutsch', shortLabel: 'DE', ogLocale: 'de_DE' },
  { code: 'es', urlPrefix: 'es', flag: '🇪🇸', nativeLabel: 'Español', shortLabel: 'ES', ogLocale: 'es_ES' },
  { code: 'ja', urlPrefix: 'ja', flag: '🇯🇵', nativeLabel: '日本語', shortLabel: '日本語', ogLocale: 'ja_JP' },
] as const;

export const LOCALE_CODES: readonly LocaleCode[] = LOCALE_OPTIONS.map((o) => o.code);

export function getLocaleMeta(locale: LocaleCode): LocaleMeta {
  return LOCALE_OPTIONS.find((o) => o.code === locale) ?? LOCALE_OPTIONS[0];
}

export function isSupportedLocale(value: string | null | undefined): value is LocaleCode {
  if (!value) return false;
  return (LOCALE_CODES as readonly string[]).includes(value);
}

/** 将任意 BCP 47 语言标签映射到受支持的 7 种语言之一，无法匹配时返回 null。 */
export function matchLocaleTag(raw?: string | null): LocaleCode | null {
  if (!raw) return null;
  const primary = raw.trim().toLowerCase().split(/[-_]/)[0];
  switch (primary) {
    case 'zh':
      return 'zh-CN';
    case 'en':
      return 'en';
    case 'ko':
      return 'ko';
    case 'ru':
      return 'ru';
    case 'de':
      return 'de';
    case 'es':
      return 'es';
    case 'ja':
      return 'ja';
    default:
      return null;
  }
}

/** 优先匹配浏览器语言偏好列表，取不到时按「中、英、韩、俄、德、西、日」顺序回落首位 zh-CN。 */
export function detectSystemLocale(): LocaleCode {
  if (typeof navigator === 'undefined') return 'zh-CN';
  const candidates: string[] = [];
  if (Array.isArray(navigator.languages)) {
    candidates.push(...navigator.languages);
  }
  if (navigator.language) {
    candidates.push(navigator.language);
  }
  for (const cand of candidates) {
    const matched = matchLocaleTag(cand);
    if (matched) return matched;
  }
  return 'zh-CN';
}

export function getSavedLocale(): LocaleCode | null {
  if (typeof window === 'undefined') return null;
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (isSupportedLocale(saved)) return saved;
  } catch {
    // 隐私模式可能禁用 localStorage
  }
  return null;
}

export function loadInitialLocale(fallback?: LocaleCode): LocaleCode {
  if (fallback) return fallback;
  return getSavedLocale() ?? detectSystemLocale();
}

export function translate(
  locale: LocaleCode,
  key: LocaleKey,
  vars?: Record<string, string | number>,
): string {
  let template: string = MESSAGES[locale][key];
  if (vars) {
    for (const [k, v] of Object.entries(vars)) {
      template = template.replaceAll(`%{${k}}`, String(v));
    }
  }
  return template;
}

interface I18nContextValue {
  locale: LocaleCode;
  setLocale: (next: LocaleCode) => void;
  t: (key: LocaleKey, vars?: Record<string, string | number>) => string;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export function I18nProvider({
  initialLocale,
  autoDetectBrowserLocale = false,
  onLocaleChange,
  syncDocumentTitle = false,
  children,
}: {
  /** URL 路由决定的语言（SSG 与客户端一致，避免语言闪烁与水合错位）。 */
  initialLocale?: LocaleCode;
  /** 无显式语言前缀的入口路由在挂载后自动读取用户偏好或浏览器语言（未命中则回落首位 zh-CN）。 */
  autoDetectBrowserLocale?: boolean;
  /** 可选语言切换回调（例如在暗房内无刷新同步 `/` ↔ `/en/`、`/ko/` 等）。 */
  onLocaleChange?: (next: LocaleCode) => void;
  /** 是否自动将 document.title 同步为暗房标题（静态内容页由各自 SEO 标题接管，保持 false）。 */
  syncDocumentTitle?: boolean;
  children: ReactNode;
}) {
  const [locale, setLocaleState] = useState<LocaleCode>(() => loadInitialLocale(initialLocale));
  // 只在路由给的语言本身变化时才跟随它；不能拿它和当前 locale 比，
  // 否则用户在暗房内切换语言后会被立刻改回路由语言（URL 已改写，刷新后才生效）。
  const [syncedInitial, setSyncedInitial] = useState(initialLocale);
  if (initialLocale !== syncedInitial) {
    setSyncedInitial(initialLocale);
    if (initialLocale) setLocaleState(initialLocale);
  }

  const setLocale = useCallback(
    (next: LocaleCode) => {
      setLocaleState(next);
      try {
        localStorage.setItem(STORAGE_KEY, next);
      } catch {
        // ignore
      }
      onLocaleChange?.(next);
    },
    [onLocaleChange],
  );

  // 客户端首次进入无前缀默认路由时，自动采用已保存偏好或浏览器语言（避免水合错位，在 effect 中同步）
  useEffect(() => {
    if (!autoDetectBrowserLocale) return;
    const preferred = getSavedLocale() ?? detectSystemLocale();
    if (preferred !== locale) {
      setLocaleState(preferred);
      onLocaleChange?.(preferred);
    }
    // 仅在挂载时执行一次自动检测
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoDetectBrowserLocale]);

  useEffect(() => {
    document.documentElement.lang = locale;
    if (syncDocumentTitle) {
      document.title = translate(locale, 'web.seo_home_title');
    }
  }, [locale, syncDocumentTitle]);

  const t = useCallback(
    (key: LocaleKey, vars?: Record<string, string | number>) => translate(locale, key, vars),
    [locale],
  );

  const value = useMemo(() => ({ locale, setLocale, t }), [locale, setLocale, t]);

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error('useI18n must be used inside I18nProvider');
  return ctx;
}
