import { useEffect } from 'react';
import { ExternalLink, X } from 'lucide-react';
import { useI18n } from '../../i18n';
import { aboutPath } from '../../routing/routes';
import { AboutContent } from '../site/AboutContent';
import { StudioButton } from '../ui/Glass';

/**
 * 暗房内「关于 Spektrum」悬浮磨砂弹窗（W4 / SIM-06 / D-27 / 底线 3）：
 * - 用户在暗房修图时可随时查阅完整合规声明、rawler LGPL-2.1 文本与 34 款手册出处，不中断当前编辑会话；
 * - 同时提供「打开独立关于页面」直达 `/about/`（或 `/zh/about/`）。
 */
export function AboutDialog({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { locale, t } = useI18n();

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={t('about.title')}
      className="fixed inset-0 z-50 flex items-center justify-center bg-studio-cine-bg/55 p-4 backdrop-blur-sm"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="glass-popover flex max-h-[84vh] w-full max-w-[680px] flex-col overflow-hidden">
        {/* 页头 */}
        <div className="glass-header flex h-[44px] shrink-0 items-center justify-between border-b border-studio-divider px-4">
          <span className="text-[13px] font-semibold text-studio-fg">{t('about.title')}</span>
          <div className="flex items-center gap-1.5">
            <a
              href={aboutPath(locale)}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex h-[26px] items-center gap-1 rounded-control border border-studio-divider bg-studio-control px-2 text-[11px] font-medium text-studio-muted no-underline transition-colors hover:bg-studio-hover hover:text-studio-fg"
            >
              <span>{t('web.about_open_full_page')}</span>
              <ExternalLink className="h-3 w-3" strokeWidth={1.75} />
            </a>
            <StudioButton onClick={onClose} aria-label={t('command.close')}>
              <X className="h-3.5 w-3.5" strokeWidth={1.75} />
            </StudioButton>
          </div>
        </div>

        {/* 可滚动主体 */}
        <div className="studio-scroll flex-1 overflow-y-auto p-4 select-text">
          <AboutContent compact />
        </div>

        {/* 页脚 */}
        <div className="flex shrink-0 items-center justify-end border-t border-studio-divider px-4 py-2.5">
          <StudioButton variant="outline" onClick={onClose}>
            {t('command.close')}
          </StudioButton>
        </div>
      </div>
    </div>
  );
}
