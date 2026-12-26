import { memo, useEffect, useRef } from 'react';
import { FolderOpen, Image as ImageIcon, Lock, Plus, Trash2 } from 'lucide-react';
import { useI18n } from '../../i18n';
import type { FsDirectoryHandle } from '../../storage/directory';
import { fileFormatTag } from '../../utils/format';
import { Divider, StudioButton } from '../ui/controls';

export interface FilmstripEntry {
  key: string;
  file: File;
  thumbUrl: string | null;
  hasSidecar: boolean;
  /** 若由 Chrome/Edge 本地目录打开，附带目录句柄以旁写 `<完整文件名>.komo`。 */
  dirHandle?: FsDirectoryHandle;
}

export const FilmstripPane = memo(function FilmstripPane({
  entries,
  rawEntryCount,
  activeKey,
  directoryName,
  directoryWritable,
  sortByTime,
  dedupRawJpg,
  onSelectEntry,
  onOpenFolderClick,
  onAddPhotosClick,
  onClearEntries,
  onToggleSort,
  onToggleDedupRawJpg,
}: {
  entries: readonly FilmstripEntry[];
  rawEntryCount: number;
  activeKey: string | null;
  directoryName: string | null;
  directoryWritable: boolean;
  sortByTime: boolean;
  dedupRawJpg: boolean;
  onSelectEntry: (entry: FilmstripEntry) => void;
  onOpenFolderClick: () => void;
  onAddPhotosClick: () => void;
  onClearEntries: () => void;
  onToggleSort: () => void;
  onToggleDedupRawJpg: () => void;
}) {
  const { t } = useI18n();
  const stripRef = useRef<HTMLDivElement | null>(null);
  const itemRefs = useRef<Map<string, HTMLButtonElement>>(new Map());

  const activeIndex = activeKey ? entries.findIndex((e) => e.key === activeKey) : -1;
  const countLabel =
    activeIndex >= 0
      ? t('browser.photo_progress', { current: activeIndex + 1, total: entries.length })
      : t('browser.photo_count', { count: entries.length });

  const headerTitle =
    directoryName ?? (rawEntryCount > 0 ? t('browser.queue_title') : t('browser.title'));

  // 键盘 ←/→ 或点击切换照片时，自动将当前缩略图平滑滚入可视区域（对应桌面端）。
  useEffect(() => {
    if (!activeKey) return;
    const el = itemRefs.current.get(activeKey);
    if (el) {
      el.scrollIntoView({ behavior: 'smooth', inline: 'nearest', block: 'nearest' });
    }
  }, [activeKey, entries]);

  // 鼠标垂直滚轮自动转为横向滚动照片条（与 Lightroom / Capture One / 桌面端一致）。
  useEffect(() => {
    const el = stripRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (Math.abs(e.deltaY) <= Math.abs(e.deltaX) || e.deltaY === 0) return;
      if (el.scrollWidth <= el.clientWidth) return;
      e.preventDefault();
      el.scrollLeft += e.deltaY;
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [entries.length]);

  const sortModeLabel = sortByTime ? t('browser.sort_time') : t('browser.sort_name');

  return (
    <section className="border-t border-studio-line relative z-0 flex h-filmstrip w-full shrink-0 flex-row overflow-hidden">
      {/* 左侧目录工具区（164 px） */}
      <div className="flex h-full w-[164px] shrink-0 flex-col justify-between px-2.5 py-2">
        <div className="flex min-w-0 flex-col gap-0.5">
          <div className="flex min-w-0 items-center gap-1.5">
            <FolderOpen className="h-3.5 w-3.5 shrink-0 text-studio-muted" strokeWidth={1.75} />
            <span
              title={headerTitle}
              className="min-w-0 flex-1 truncate text-xs font-semibold text-studio-fg"
            >
              {headerTitle}
            </span>
            {directoryName && !directoryWritable && (
              <span title={t('web.folder_readonly_tooltip')} className="shrink-0 text-studio-muted">
                <Lock className="h-3 w-3" strokeWidth={1.75} />
              </span>
            )}
          </div>
          <div className="flex items-center justify-between gap-1">
            <div className="flex min-w-0 items-center gap-1">
              <span className="tabular-nums truncate text-[10.5px] text-studio-muted">
                {countLabel}
              </span>
              {directoryName && directoryWritable && (
                <span
                  title={t('web.folder_writable_tooltip')}
                  className="tabular-nums hidden shrink-0 text-[9.5px] text-studio-tertiary sm:inline"
                >
                  · .s
                </span>
              )}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              <button
                type="button"
                onClick={onToggleSort}
                title={t('browser.sort_toggle_tooltip', { mode: sortModeLabel })}
                className="tabular-nums rounded-segment px-1 py-[1px] text-[9.5px] text-studio-muted transition-colors hover:text-studio-fg cursor-pointer"
              >
                {sortModeLabel}
              </button>
              <button
                type="button"
                onClick={onToggleDedupRawJpg}
                aria-pressed={dedupRawJpg}
                title={dedupRawJpg ? t('browser.dedup_raw_jpg_on') : t('browser.dedup_raw_jpg_off')}
                className={`tabular-nums rounded-segment px-1 py-[1px] text-[9px] transition-colors cursor-pointer ${
                  dedupRawJpg
                    ? 'bg-studio-fill font-semibold text-studio-fg'
                    : 'text-studio-tertiary hover:text-studio-fg'
                }`}
              >
                {t('browser.dedup_badge')}
              </button>
            </div>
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
            <span className="truncate">{t('browser.open_folder_short')}</span>
          </StudioButton>
          <StudioButton
            onClick={onAddPhotosClick}
            title={t('browser.add_photos')}
            aria-label={t('browser.add_photos')}
            className="h-[24px] px-1.5"
          >
            <Plus className="h-3.5 w-3.5" strokeWidth={1.75} />
          </StudioButton>
          {rawEntryCount > 0 && (
            <StudioButton
              onClick={onClearEntries}
              title={t('browser.clear_queue')}
              aria-label={t('browser.clear_queue')}
              className="h-[24px] px-1.5"
            >
              <Trash2 className="h-3 w-3" strokeWidth={1.75} />
            </StudioButton>
          )}
        </div>
      </div>

      <Divider vertical className="h-full" />

      {/* 右侧横向照片条 */}
      {entries.length === 0 ? (
        <div className="flex min-w-0 flex-1 items-center gap-3 px-4">
          <span className="truncate text-xs text-studio-muted">{t('browser.filmstrip_empty')}</span>
        </div>
      ) : (
        <div
          ref={stripRef}
          className="studio-scroll flex h-full min-w-0 flex-1 items-center gap-1.5 overflow-x-auto px-2 py-1.5"
        >
          {entries.map((entry) => {
            const active = entry.key === activeKey;
            const tag = fileFormatTag(entry.file.name);
            return (
              <button
                key={entry.key}
                ref={(node) => {
                  if (node) {
                    itemRefs.current.set(entry.key, node);
                  } else {
                    itemRefs.current.delete(entry.key);
                  }
                }}
                type="button"
                title={
                  entry.hasSidecar
                    ? `${entry.file.name} · ${t('web.has_sidecar_tooltip')}`
                    : entry.file.name
                }
                onClick={() => onSelectEntry(entry)}
                className="relative flex h-[78px] w-[84px] shrink-0 flex-col items-center gap-[5px] rounded-segment p-[3px] cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-line-strong"
              >
                <div className={`relative h-[52px] w-full overflow-hidden rounded-segment bg-studio-stage ${
                    active ? 'thumb-selected' : ''
                  }`}>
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
                  <span className="tabular-nums pointer-events-none absolute bottom-0.5 left-0.5 rounded-segment bg-studio-hud-bg px-1 text-[7.5px] font-medium leading-[1.2] text-studio-hud-fg">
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
                  className={`w-full truncate text-center text-[9.5px] leading-tight ${
                    active ? 'font-semibold text-studio-fg' : 'text-studio-tertiary'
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
