import { memo } from 'react';
import { FolderOpen, Image as ImageIcon, Lock, Plus, Trash2 } from 'lucide-react';
import { useI18n } from '../../i18n';
import type { FsDirectoryHandle } from '../../storage/directory';
import { fileFormatTag } from '../../utils/format';
import { InstrumentDivider, StudioButton } from '../ui/Glass';

export interface FilmstripEntry {
  key: string;
  file: File;
  thumbUrl: string | null;
  hasSidecar: boolean;
  /** 若由 Chrome/Edge 本地目录打开，附带目录句柄以旁写 `<完整文件名>.spektrum`。 */
  dirHandle?: FsDirectoryHandle;
}

export const FilmstripPane = memo(function FilmstripPane({
  entries,
  activeKey,
  directoryName,
  directoryWritable,
  onSelectEntry,
  onOpenFolderClick,
  onAddPhotosClick,
  onClearEntries,
}: {
  entries: readonly FilmstripEntry[];
  activeKey: string | null;
  directoryName: string | null;
  directoryWritable: boolean;
  onSelectEntry: (entry: FilmstripEntry) => void;
  onOpenFolderClick: () => void;
  onAddPhotosClick: () => void;
  onClearEntries: () => void;
}) {
  const { t } = useI18n();

  return (
    <section className="instrument-panel relative z-0 flex h-filmstrip w-full shrink-0 flex-row overflow-hidden">
      {/* 左侧目录工具区（164 px） */}
      <div className="flex h-full w-[164px] shrink-0 flex-col justify-between px-2.5 py-2">
        <div className="flex min-w-0 flex-col gap-0.5">
          <div className="flex min-w-0 items-center gap-1.5">
            <FolderOpen className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <span
              title={directoryName ?? t('browser.title')}
              className="min-w-0 flex-1 truncate text-xs font-semibold text-studio-fg"
            >
              {directoryName ?? t('browser.title')}
            </span>
            {directoryName && !directoryWritable && (
              <span title={t('web.folder_readonly_tooltip')} className="shrink-0 text-studio-muted">
                <Lock className="h-3 w-3" strokeWidth={1.75} />
              </span>
            )}
          </div>
          <div className="flex items-center gap-1.5">
            <span className="font-mono-nums text-[10.5px] text-studio-muted">
              {t('browser.photo_count', { count: entries.length })}
            </span>
            {directoryName && directoryWritable && (
              <span
                title={t('web.folder_writable_tooltip')}
                className="font-mono-nums truncate text-[10px] text-studio-tertiary"
              >
                · .spektrum
              </span>
            )}
          </div>
        </div>

        <div className="flex items-center gap-0.5">
          <StudioButton
            onClick={onOpenFolderClick}
            title={t('browser.open_folder')}
            aria-label={t('browser.open_folder')}
            className="h-[24px] flex-1 justify-start px-1.5 text-[11px]"
          >
            <FolderOpen className="h-3.5 w-3.5 shrink-0" strokeWidth={1.75} />
            <span className="truncate">{t('web.open_folder_short')}</span>
          </StudioButton>
          <StudioButton
            onClick={onAddPhotosClick}
            title={t('web.add_photos')}
            aria-label={t('web.add_photos')}
            className="h-[24px] px-1.5"
          >
            <Plus className="h-3.5 w-3.5" strokeWidth={1.75} />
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

      <InstrumentDivider vertical className="h-full" />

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
                title={
                  entry.hasSidecar
                    ? `${entry.file.name} · ${t('web.has_sidecar_tooltip')}`
                    : entry.file.name
                }
                onClick={() => onSelectEntry(entry)}
                className={`relative flex h-[78px] w-[84px] shrink-0 flex-col items-center gap-1 overflow-hidden p-1 cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring ${
                  active
                    ? 'instrument-keycap-active !rounded-control'
                    : 'instrument-keycap !rounded-control'
                }`}
              >
                {active && (
                  <span
                    aria-hidden="true"
                    className="pointer-events-none absolute bottom-[3px] left-0 top-[3px] z-10 w-[2.5px] rounded-r-[1.5px] bg-studio-accent-red"
                  />
                )}
                <div className="relative h-[52px] w-full overflow-hidden rounded-segment border border-studio-border bg-studio-stage">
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
                        className="h-3.5 w-3.5 text-studio-tertiary"
                        strokeWidth={1.6}
                      />
                    </div>
                  )}
                  <span className="font-mono-nums pointer-events-none absolute bottom-0.5 left-0.5 rounded-[2.5px] bg-studio-hud-bg px-1 text-[8px] font-medium leading-[1.25] text-studio-hud-fg">
                    {tag}
                  </span>
                  {entry.hasSidecar && (
                    <span
                      aria-label={t('web.has_sidecar_tooltip')}
                      className="pointer-events-none absolute right-1 top-1 h-[5px] w-[5px] rounded-full bg-studio-accent-red"
                    />
                  )}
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
