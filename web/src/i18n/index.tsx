import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import { MESSAGES } from './generated';
import type { LocaleCode, LocaleKey } from './generated';

export type { LocaleCode, LocaleKey };

const STORAGE_KEY = 'spektrum.web.locale';

export function detectSystemLocale(): LocaleCode {
  if (typeof navigator === 'undefined') return 'zh-CN';
  const lang = (navigator.language || '').toLowerCase();
  if (!lang) return 'zh-CN';
  return lang.startsWith('en') ? 'en' : 'zh-CN';
}

export function loadInitialLocale(fallback?: LocaleCode): LocaleCode {
  if (fallback) return fallback;
  if (typeof window === 'undefined') return 'zh-CN';
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved === 'zh-CN' || saved === 'en') return saved;
  } catch {
    // 隐私模式可能禁用 localStorage
  }
  return 'zh-CN';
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
  onLocaleChange,
  syncDocumentTitle = false,
  children,
}: {
  /** URL 路由决定的语言（SSG 与客户端一致，避免语言闪烁与水合错位）。 */
  initialLocale?: LocaleCode;
  /** 可选语言切换回调（例如在暗房内无刷新同步 `/` ↔ `/zh/`）。 */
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
