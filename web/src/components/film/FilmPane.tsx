import { memo, useState } from 'react';
import { Film, Layers, Loader2, Lock } from 'lucide-react';
import type { EditState, StockGallery, StockTile } from '../../engine/types';
import { useI18n } from '../../i18n';
import { getActiveFilmKind, tileAspect, tileFitsPhoto } from '../../utils/format';
import { GlassBadge, InstrumentDivider, PaneHeader, PanelSection } from '../ui/Glass';

type StockFilter = 'all' | 'negative' | 'reversal' | 'bw' | 'paper';

function StockTileCard({
  tile,
  selected,
  disabled,
  building,
  thumbSrc,
  hasPhoto,
  photoFitsFrame,
  aspectRatio,
  onSelect,
}: {
  tile: StockTile;
  selected: boolean;
  disabled: boolean;
  building: boolean;
  thumbSrc: string | undefined;
  hasPhoto: boolean;
  photoFitsFrame: boolean;
  aspectRatio: number;
  onSelect: (tile: StockTile) => void;
}) {
  const { t } = useI18n();

  const shortName =
    tile.direct_scan === 'standard'
      ? t('inspector.direct_neg_scan_standard_short')
      : tile.direct_scan === 'soft'
        ? t('inspector.direct_neg_scan_soft_short')
        : tile.short_name;

  const tooltip =
    tile.direct_scan === 'standard'
      ? t('inspector.direct_neg_scan_standard_tooltip')
      : tile.direct_scan === 'soft'
        ? t('inspector.direct_neg_scan_soft_tooltip')
        : tile.is_cinema
          ? t('inspector.cinema_tooltip', { name: tile.name })
          : tile.name;

  const isCameraFilm =
    tile.kind === 'negative' || tile.kind === 'reversal' || tile.kind === 'bw_negative';
  const showMat = hasPhoto && (!thumbSrc || !photoFitsFrame);

  return (
    <button
      type="button"
      disabled={disabled}
      title={tooltip}
      onClick={() => {
        if (!disabled) onSelect(tile);
      }}
      className={`group relative flex w-full min-w-0 flex-col items-center gap-1 overflow-hidden p-[3.5px] text-center focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-studio-ring ${
        selected
          ? 'instrument-keycap-active !rounded-control'
          : 'instrument-keycap !rounded-control'
      } ${disabled ? 'opacity-55 cursor-default' : 'cursor-pointer'}`}
    >
      {/* 选中态左侧 2.5 px 正红细竖标 */}
      {selected && (
        <span
          aria-hidden="true"
          className="pointer-events-none absolute bottom-[3px] left-0 top-[3px] z-10 w-[2.5px] rounded-r-[1.5px] bg-studio-accent-red"
        />
      )}

      {/* 选中态右上角 4.5 px 正红圆点 */}
      {selected && (
        <span
          aria-hidden="true"
          className="pointer-events-none absolute right-[4.5px] top-[4.5px] z-10 h-[4.5px] w-[4.5px] rounded-full bg-studio-accent-red"
        />
      )}

      <div
        className={`relative w-full overflow-hidden rounded-segment border border-studio-border ${
          showMat ? 'bg-studio-stage' : !hasPhoto ? 'bg-studio-recessed' : ''
        }`}
        style={{ aspectRatio: String(aspectRatio) }}
      >
        {thumbSrc && hasPhoto ? (
          <img
            src={thumbSrc}
            alt={tile.name}
            draggable={false}
            className={`block h-full w-full select-none ${
              photoFitsFrame ? 'object-cover' : 'object-contain'
            }`}
          />
        ) : hasPhoto ? (
          <div className="flex h-full w-full items-center justify-center">
            <Loader2 className="h-3.5 w-3.5 animate-spin text-studio-muted opacity-70" />
          </div>
        ) : (
          <div className="flex h-full w-full items-center justify-center">
            {isCameraFilm ? (
              <Film className="h-3.5 w-3.5 text-studio-tertiary" strokeWidth={1.6} />
            ) : (
              <Layers className="h-3.5 w-3.5 text-studio-tertiary" strokeWidth={1.6} />
            )}
          </div>
        )}

        {/* 电影微铭牌（CINE） */}
        {tile.is_cinema && (
          <span className="font-mono-nums pointer-events-none absolute left-0.5 top-0.5 rounded-[2.5px] bg-studio-hud-bg px-1 text-[7.5px] font-semibold leading-[1.25] text-studio-hud-fg">
            {t('inspector.cinema_tag')}
          </span>
        )}

        {/* 单线程冷建 LUT 微加载态 */}
        {building && (
          <div className="pointer-events-none absolute inset-0 flex items-center justify-center bg-studio-hud-bg">
            <Loader2 className="h-3.5 w-3.5 animate-spin text-studio-hud-fg" />
          </div>
        )}
      </div>

      {/* 单行胶片简称，超出截断，悬停看全名 */}
      <span
        className={`w-full min-w-0 truncate text-[10px] leading-[1.2] ${
          selected ? 'font-semibold text-studio-fg' : 'font-medium text-studio-muted'
        }`}
      >
        {shortName}
      </span>
    </button>
  );
}

export const FilmPane = memo(function FilmPane({
  gallery,
  state,
  hasPhoto,
  paperLocked,
  photoWidth,
  photoHeight,
  thumbs,
  buildingStockId,
  onSelectStock,
  onUnlockPaper,
}: {
  gallery: StockGallery | null;
  state: EditState | null;
  hasPhoto: boolean;
  paperLocked: boolean;
  photoWidth?: number;
  photoHeight?: number;
  thumbs: ReadonlyMap<number, string>;
  buildingStockId: string | null;
  onSelectStock: (tile: StockTile) => void;
  onUnlockPaper: () => void;
}) {
  const { t } = useI18n();
  const [filter, setFilter] = useState<StockFilter>('all');

  const disabled = !hasPhoto || !state;
  const activeFilm = state?.film.stock ?? null;
  const activePaper = state?.print.paper ?? null;
  const activeBwPaper = state?.print.bw_paper ?? null;

  const filmKind = activeFilm ? getActiveFilmKind(gallery, activeFilm) : 'negative';
  const isReversal = filmKind === 'reversal';
  const isBw = filmKind === 'bw_negative';

  const ratio = tileAspect(photoWidth, photoHeight);
  const fitsFrame = tileFitsPhoto(photoWidth, photoHeight);
  const totalCount = gallery?.total_tiles ?? 0;

  const renderTile = (tile: StockTile, selected: boolean, tileDisabled: boolean) => (
    <StockTileCard
      key={tile.id}
      tile={tile}
      selected={selected}
      disabled={tileDisabled}
      building={buildingStockId === tile.id}
      thumbSrc={thumbs.get(tile.index)}
      hasPhoto={hasPhoto}
      photoFitsFrame={fitsFrame}
      aspectRatio={ratio}
      onSelect={onSelectStock}
    />
  );

  const renderBrandGroups = (groups: [string, StockTile[]][]) =>
    groups.map(([brand, tiles], idx) => (
      <div key={brand} className={`flex flex-col gap-1.5 ${idx > 0 ? 'mt-1' : ''}`}>
        <span className="font-mono-nums text-[9.5px] font-semibold tracking-[0.04em] text-studio-tertiary">
          {brand}
        </span>
        <div className="grid grid-cols-3 items-start gap-x-1.5 gap-y-2">
          {tiles.map((tile) => renderTile(tile, activeFilm === tile.id, disabled))}
        </div>
      </div>
    ));

  const printDisabled = disabled || isReversal;
  const showPaperLock = !disabled && !isReversal && !isBw && paperLocked;

  const filterTabs: Array<{ id: StockFilter; label: string }> = [
    { id: 'all', label: t('inspector.stock_filter_all') },
    { id: 'negative', label: t('inspector.stock_filter_negative') },
    { id: 'reversal', label: t('inspector.stock_filter_reversal') },
    { id: 'bw', label: t('inspector.stock_filter_bw') },
    { id: 'paper', label: t('inspector.stock_filter_paper') },
  ];

  const showNeg = filter === 'all' || filter === 'negative';
  const showRev = filter === 'all' || filter === 'reversal';
  const showBw = filter === 'all' || filter === 'bw';
  const showPaper = filter === 'all' || filter === 'paper';

  return (
    <aside className="instrument-panel relative z-0 flex w-film-pane shrink-0 flex-col overflow-hidden">
      <PaneHeader
        title={t('inspector.tab_stocks')}
        trailing={
          <GlassBadge
            className="font-mono-nums text-[10px]"
            title={t('web.film_count_tooltip', { count: totalCount })}
          >
            {totalCount}
          </GlassBadge>
        }
      />

      {/* 标尺分类筛选栏（遵循 design-system.md §5.4：底沿 CNC 刻槽 + 激活项下方 2 px 正红短标尺杠） */}
      <div className="flex w-full shrink-0 flex-col">
        <div role="tablist" className="flex h-[28px] w-full items-stretch px-2">
          {filterTabs.map((tab) => {
            const active = filter === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => setFilter(tab.id)}
                className={`relative flex min-w-0 flex-1 items-center justify-center text-[10.5px] transition-colors cursor-pointer ${
                  active
                    ? 'font-semibold text-studio-fg'
                    : 'font-medium text-studio-muted hover:text-studio-fg'
                }`}
              >
                <span className="truncate">{tab.label}</span>
                {active && (
                  <span
                    aria-hidden="true"
                    className="pointer-events-none absolute bottom-0 left-2 right-2 h-[2px] rounded-t-[1px] bg-studio-accent-red"
                  />
                )}
              </button>
            );
          })}
        </div>
        <InstrumentDivider />
      </div>

      <div className="studio-scroll flex min-h-0 flex-1 flex-col gap-3.5 overflow-y-auto px-3 pb-3 pt-2">
        {gallery ? (
          <>
            {showNeg && (
              <PanelSection
                title={t('inspector.color_negative')}
                trailing={<GlassBadge className="font-mono-nums text-[9px] font-semibold">C-41</GlassBadge>}
              >
                {renderBrandGroups(gallery.negative_groups)}
              </PanelSection>
            )}

            {showRev && gallery.reversal_groups.length > 0 && (
              <PanelSection
                title={t('inspector.color_reversal')}
                divided={filter === 'all'}
                trailing={<GlassBadge className="font-mono-nums text-[9px] font-semibold">E-6</GlassBadge>}
              >
                {renderBrandGroups(gallery.reversal_groups)}
              </PanelSection>
            )}

            {showBw && gallery.bw_negative_groups.length > 0 && (
              <PanelSection
                title={t('inspector.bw_negative')}
                divided={filter === 'all'}
                trailing={<GlassBadge className="font-mono-nums text-[9px] font-semibold">B&amp;W</GlassBadge>}
              >
                {renderBrandGroups(gallery.bw_negative_groups)}
              </PanelSection>
            )}

            {showPaper && (
              <PanelSection
                title={isBw ? t('inspector.bw_paper') : t('inspector.print_medium')}
                divided={filter === 'all'}
                trailing={
                  <div className="flex items-center gap-1">
                    {showPaperLock && (
                      <button
                        type="button"
                        onClick={onUnlockPaper}
                        title={t('inspector.paper_locked_tooltip')}
                        aria-label={t('inspector.paper_locked_tooltip')}
                        className="instrument-keycap inline-flex items-center gap-1 !rounded-badge px-1.5 py-[1.5px] text-studio-fg cursor-pointer"
                      >
                        <span className="h-[4.5px] w-[4.5px] rounded-full bg-studio-accent-red" />
                        <Lock className="h-[10px] w-[10px]" strokeWidth={2} />
                      </button>
                    )}
                    <GlassBadge className="font-mono-nums text-[9px] font-semibold">
                      {isReversal ? 'SCAN' : isBw ? 'B&W' : 'RA-4'}
                    </GlassBadge>
                  </div>
                }
              >
                {isBw ? (
                  <div className="grid grid-cols-3 items-start gap-x-1.5 gap-y-2">
                    {gallery.bw_paper_tiles.map((tile) =>
                      renderTile(tile, activeBwPaper === tile.id, disabled),
                    )}
                  </div>
                ) : (
                  <>
                    {gallery.direct_scan_tiles.length > 0 && (
                      <div className={`flex flex-col gap-1.5 ${isReversal ? 'opacity-65' : ''}`}>
                        <div className="flex items-center justify-between">
                          <span className="text-[10px] font-semibold text-studio-tertiary">
                            {t('inspector.direct_neg_scan')}
                          </span>
                          <GlassBadge className="font-mono-nums text-[9px] font-semibold">
                            SCAN
                          </GlassBadge>
                        </div>
                        <div className="grid grid-cols-3 items-start gap-x-1.5 gap-y-2">
                          {gallery.direct_scan_tiles.map((tile) =>
                            renderTile(tile, !isReversal && activePaper === tile.id, printDisabled),
                          )}
                        </div>
                      </div>
                    )}

                    <div className={`mt-1 flex flex-col gap-1.5 ${isReversal ? 'opacity-65' : ''}`}>
                      <span className="text-[10px] font-semibold text-studio-tertiary">
                        {t('inspector.darkroom_media')}
                      </span>
                      <div className="grid grid-cols-3 items-start gap-x-1.5 gap-y-2">
                        {gallery.print_tiles.map((tile) =>
                          renderTile(tile, !isReversal && activePaper === tile.id, printDisabled),
                        )}
                      </div>
                    </div>
                  </>
                )}
              </PanelSection>
            )}
          </>
        ) : (
          <div className="flex flex-1 items-center justify-center py-8">
            <Loader2 className="h-4 w-4 animate-spin text-studio-muted" />
          </div>
        )}
      </div>
    </aside>
  );
});
