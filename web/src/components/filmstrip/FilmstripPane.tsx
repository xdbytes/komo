import { memo } from 'react';
import { FolderOpen, Image as ImageIcon, Plus, Trash2 } from 'lucide-react';
import { useI18n } from '../../i18n';
import { fileFormatTag } from '../../utils/format';
import { StudioButton } from '../ui/Glass';

export interface FilmstripEntry {
  key: string;
  file: File;
  thumbUrl: string | null;
}

export const FilmstripPane = memo(function FilmstripPane({
  entries,
  activeKey,
  onSelectEntry,
  onAddPhotosClick,
  onClearEntries,
}: {
  entries: readonly FilmstripEntry[];
  activeKey: string | null;
  onSelectEntry: (entry: FilmstripEntry) => void;
  onAddPhotosClick: () => void;
  onClearEntries: () => void;
}) {
  const { t } = useI18n();

  return (
    <section className="glass-pane relative z-0 flex h-filmstrip w-full shrink-0 flex-row overflow-hidden">
      {/* 左侧目录/照片信息区（164 px，与 desktop-ui.md 对齐） */}
      <div className="flex h-full w-[164px] shrink-0 flex-col justify-between border-r border-studio-divider px-2.5 py-2">
        <div className="flex min-w-0 flex-col gap-0.5">
          <div className="flex min-w-0 items-center gap-1.5">
            <FolderOpen className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <span className="min-w-0 flex-1 truncate text-xs font-semibold text-studio-fg">
              {t('browser.title')}
            </span>
          </div>
          <span className="font-mono-nums text-[10.5px] text-studio-muted">
            {t('browser.photo_count', { count: entries.length })}
          </span>
        </div>

        <div className="flex items-center gap-0.5">
          <StudioButton
            onClick={onAddPhotosClick}
            title={t('web.add_photos')}
            aria-label={t('web.add_photos')}
            className="h-[24px] px-1.5 text-[11px]"
          >
            <Plus className="h-3.5 w-3.5" strokeWidth={1.75} />
            <span>{t('web.add_photos')}</span>
          </StudioButton>
          {entries.length > 0 && (
            <StudioButton
              onClick={onClearEntries}
              title={t('web.clear_queue')}
              aria-label={t('web.clear_queue')}
              className="h-[24px] px-1.5"
            >
              <Trash2 className="h-3 w-3" strokeWidth={1.75} />
            </StudioButton>
          )}
        </div>
      </div>

      {/* 右侧横向照片条 */}
      {entries.length === 0 ? (
        <div className="flex min-w-0 flex-1 items-center gap-3 px-4">
          <span className="truncate text-xs text-studio-muted">{t('web.filmstrip_empty')}</span>
        </div>
      ) : (
        <div className="studio-scroll flex h-full min-w-0 flex-1 items-center gap-1.5 overflow-x-auto px-2 py-1.5">
          {entries.map((entry) => {
            const active = entry.key === activeKey;
            const tag = fileFormatTag(entry.file.name);
            return (
              <button
                key={entry.key}
                type="button"
                title={entry.file.name}
                onClick={() => onSelectEntry(entry)}
                className={`flex h-[78px] w-[84px] shrink-0 flex-col items-center gap-1 rounded-control border p-1 transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring ${
                  active
                    ? 'glass-pill-active rounded-control border-studio-fg'
                    : 'border-transparent hover:bg-studio-hover'
                }`}
              >
                <div className="relative h-[52px] w-full overflow-hidden rounded-badge border border-studio-divider bg-studio-stage">
                  {entry.thumbUrl ? (
                    <img
                      src={entry.thumbUrl}
                      alt={entry.file.name}
                      draggable={false}
                      className="block h-full w-full select-none object-contain"
                    />
                  ) : (
                    <div className="flex h-full w-full items-center justify-center">
                      <ImageIcon
                        className="h-3.5 w-3.5 text-studio-muted opacity-55"
                        strokeWidth={1.6}
                      />
                    </div>
                  )}
                  <span className="font-mono-nums pointer-events-none absolute bottom-0.5 left-0.5 rounded-[3px] bg-studio-cine-bg px-1 text-[8px] font-medium leading-[1.25] text-studio-photo-badge-fg">
                    {tag}
                  </span>
                </div>
                <span
                  className={`w-full truncate text-center text-[10px] leading-tight ${
                    active ? 'font-semibold text-studio-fg' : 'text-studio-muted'
                  }`}
                >
                  {entry.file.name}
                </span>
              </button>
            );
          })}
        </div>
      )}
    </section>
  );
});
