import { useEffect, type ReactNode } from 'react';
import { Globe, HardDrive, Info, Moon, Palette, Settings, Sun, X } from 'lucide-react';
import { useI18n, LOCALE_OPTIONS } from '../../i18n';
import { APP_VERSION } from '../../data/catalog.generated';
import { websiteUrl } from '../../routing/routes';
import type { AppearanceMode, StageMatTone, StudioSettings } from '../../state/settings';
import { BrandIcon } from '../ui/BrandIcon';
import { InstrumentDivider, PillSwitch, StudioButton } from '../ui/Glass';

/**
 * 暗房「设置」模态弹窗（⌘, / Ctrl+, 与顶栏齿轮，UX-08）：
 * 与桌面端 `settings_page.rs` 同一结构——外观（机身主题、观片舱衬底）→ 工作区与存储（界面语言、
 * 本地数据位置）→ 关于（版本、关于入口、恢复默认设置）。
 * 平台差异只有「本地数据位置」一行：桌面端显示用户目录，Web 端说明数据只存在本浏览器里。
 */
export function SettingsDialog({
  open,
  onClose,
  settings,
  onUpdateSettings,
  onResetDefaults,
  onOpenAbout,
}: {
  open: boolean;
  onClose: () => void;
  settings: StudioSettings;
  onUpdateSettings: (patch: Partial<StudioSettings>) => void;
  onResetDefaults: () => void;
  onOpenAbout: () => void;
}) {
  const { locale, setLocale, t } = useI18n();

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
      aria-label={t('settings.title')}
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="instrument-popover flex max-h-[84vh] w-full max-w-[560px] flex-col overflow-hidden">
        {/* 页头 */}
        <div className="instrument-header flex h-[44px] shrink-0 items-center justify-between px-4">
          <span className="flex items-center gap-2 text-[13px] font-semibold text-studio-fg">
            <Settings className="h-3.5 w-3.5 text-studio-muted" strokeWidth={1.75} />
            {t('settings.title')}
          </span>
          <StudioButton onClick={onClose} aria-label={t('command.close')}>
            <X className="h-3.5 w-3.5" strokeWidth={1.75} />
          </StudioButton>
        </div>
        <InstrumentDivider />

        {/* 可滚动主体 */}
        <div className="studio-scroll flex flex-1 flex-col gap-3 overflow-y-auto p-4">
          {/* 外观 */}
          <section className="instrument-card flex flex-col gap-3.5 p-4">
            <SectionTitle
              icon={<Palette className="h-3.5 w-3.5" strokeWidth={1.75} />}
              title={t('settings.appearance_section')}
              desc={t('settings.appearance_desc')}
            />
            <div className="flex items-center justify-between gap-4">
              <RowText title={t('settings.theme_mode')} desc={t('settings.theme_mode_desc')} />
              <PillSwitch<AppearanceMode>
                ariaLabel={t('settings.theme_mode')}
                value={settings.appearance}
                onChange={(appearance) => onUpdateSettings({ appearance })}
                options={[
                  {
                    value: 'light',
                    label: (
                      <>
                        <Sun className="h-3 w-3" strokeWidth={1.75} />
                        {t('settings.theme_light')}
                      </>
                    ),
                    description: t('settings.theme_light'),
                  },
                  {
                    value: 'dark',
                    label: (
                      <>
                        <Moon className="h-3 w-3" strokeWidth={1.75} />
                        {t('settings.theme_dark')}
                      </>
                    ),
                    description: t('settings.theme_dark'),
                  },
                  {
                    value: 'system',
                    label: t('settings.theme_system'),
                    description: t('settings.theme_system'),
                  },
                ]}
              />
            </div>
            <InstrumentDivider />
            <div className="flex flex-col gap-2">
              <RowText title={t('settings.stage_mat')} desc={t('settings.stage_mat_desc')} />
              <PillSwitch<StageMatTone>
                ariaLabel={t('settings.stage_mat')}
                value={settings.stageMat}
                onChange={(stageMat) => onUpdateSettings({ stageMat })}
                options={[
                  {
                    value: 'neutral-gray',
                    label: t('settings.stage_mat_gray'),
                    description: t('settings.stage_mat_gray'),
                  },
                  {
                    value: 'dark-charcoal',
                    label: t('settings.stage_mat_charcoal'),
                    description: t('settings.stage_mat_charcoal'),
                  },
                  {
                    value: 'deep-black',
                    label: t('settings.stage_mat_black'),
                    description: t('settings.stage_mat_black'),
                  },
                ]}
              />
            </div>
          </section>

          {/* 工作区与存储 */}
          <section className="instrument-card flex flex-col gap-3 p-3.5">
            <SectionTitle
              icon={<HardDrive className="h-3.5 w-3.5" strokeWidth={1.75} />}
              title={t('settings.workspace_section')}
              desc={t('settings.workspace_desc')}
            />
            <div className="flex flex-col gap-2">
              <div className="flex min-w-0 items-center gap-2">
                <Globe className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
                <RowText title={t('settings.language')} desc={t('settings.language_desc')} />
              </div>
              <div
                role="radiogroup"
                aria-label={t('settings.language')}
                className="instrument-recessed flex flex-wrap items-center gap-[2px] p-[2px]"
              >
                {LOCALE_OPTIONS.map((opt) => {
                  const active = locale === opt.code;
                  return (
                    <button
                      key={opt.code}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      onClick={() => setLocale(opt.code)}
                      className={`inline-flex h-[24px] items-center justify-center rounded-segment px-2.5 text-xs transition-colors cursor-pointer ${
                        active
                          ? 'instrument-keycap-active font-medium text-studio-fg'
                          : 'text-studio-muted hover:text-studio-fg'
                      }`}
                    >
                      {opt.nativeLabel}
                    </button>
                  );
                })}
              </div>
            </div>
            <InstrumentDivider />
            <div className="flex flex-col gap-1.5">
              <RowText title={t('web.storage_location')} desc={t('web.storage_location_desc')} />
              <span className="instrument-badge font-mono-nums w-full px-2.5 py-1.5 text-xs text-studio-fg">
                {t('web.storage_location_value')}
              </span>
            </div>
          </section>

          {/* 关于 */}
          <section className="instrument-card flex items-center justify-between gap-3 p-4">
            <div className="flex min-w-0 items-center gap-3">
              <BrandIcon size={30} className="shrink-0 rounded-[5px]" />
              <div className="flex min-w-0 flex-col gap-0.5">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-semibold text-studio-fg">Spektrum</span>
                  <span className="instrument-badge font-mono-nums px-1.5 py-0.5 text-xs text-studio-muted">
                    v{APP_VERSION}
                  </span>
                </div>
                <span className="text-xs text-studio-muted">{t('settings.about_desc')}</span>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              <StudioButton variant="outline" onClick={onOpenAbout}>
                <Info className="h-3 w-3" strokeWidth={1.75} />
                <span>{t('command.about')}</span>
              </StudioButton>
              <a
                href={websiteUrl(locale)}
                target="_blank"
                rel="noopener noreferrer"
                title={t('command.website_tooltip')}
                className="instrument-keycap inline-flex h-[26px] shrink-0 items-center justify-center gap-1.5 rounded-control px-2.5 text-xs font-medium text-studio-fg no-underline"
              >
                <Globe className="h-3 w-3" strokeWidth={1.75} />
                <span>{t('command.website')}</span>
              </a>
              <StudioButton onClick={onResetDefaults}>{t('settings.reset_defaults')}</StudioButton>
            </div>
          </section>
        </div>

        {/* 页脚 */}
        <InstrumentDivider />
        <div className="flex shrink-0 items-center justify-end px-4 py-2.5">
          <StudioButton variant="outline" onClick={onClose}>
            {t('command.close')}
          </StudioButton>
        </div>
      </div>
    </div>
  );
}

function SectionTitle({ icon, title, desc }: { icon: ReactNode; title: string; desc: string }) {
  return (
    <div className="flex flex-col gap-0.5">
      <span className="flex items-center gap-1.5 text-sm font-semibold text-studio-fg">
        <span className="text-studio-muted">{icon}</span>
        {title}
      </span>
      <span className="text-xs text-studio-muted">{desc}</span>
    </div>
  );
}

function RowText({ title, desc }: { title: string; desc: string }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="text-xs font-medium text-studio-fg">{title}</span>
      <span className="text-xs text-studio-muted">{desc}</span>
    </div>
  );
}
