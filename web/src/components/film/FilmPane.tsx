import { memo } from 'react';
import { Film, Layers, Loader2 } from 'lucide-react';
import type { EditState, StockGallery, StockTile } from '../../engine/types';
import { useI18n } from '../../i18n';
import { getActiveFilmKind, tileAspect, tileFitsPhoto } from '../../utils/format';
import { GlassBadge, PaneHeader, PanelSection } from '../ui/Glass';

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
      className={`group flex w-full min-w-0 flex-col items-center gap-1.5 text-center focus-visible:outline-none ${
        disabled ? 'opacity-55 cursor-default' : 'cursor-pointer'
      }`}
    >
      <div
        className={`relative w-full rounded-badge ${
          showMat ? 'bg-studio-stage' : !hasPhoto ? 'bg-studio-control' : ''
        }`}
        style={{ aspectRatio: String(aspectRatio) }}
      >
        <div className="h-full w-full overflow-hidden rounded-badge">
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
                <Film className="h-3.5 w-3.5 text-studio-muted opacity-45" strokeWidth={1.6} />
              ) : (
                <Layers className="h-3.5 w-3.5 text-studio-muted opacity-45" strokeWidth={1.6} />
              )}
            </div>
          )}
        </div>

        {/* 电影微徽标（电影负片与 VISION 2383） */}
        {tile.is_cinema && (
          <span className="pointer-events-none absolute left-1 top-1 rounded-[3px] bg-studio-cine-bg px-1 text-[8px] font-semibold leading-[1.25] text-studio-cine-fg">
            {t('inspector.cinema_tag')}
          </span>
        )}

        {/* 单线程冷建 LUT 微加载态（不阻塞界面响应） */}
        {building && (
          <div className="pointer-events-none absolute inset-0 flex items-center justify-center rounded-badge bg-studio-cine-bg">
            <Loader2 className="h-3.5 w-3.5 animate-spin text-studio-photo-badge-fg" />
          </div>
        )}

        {/* 选中 / 悬停外扩 2 px 框（留 1 px 缝，不占布局、不挤压照片） */}
        <div
          className={`pointer-events-none absolute -inset-[3px] rounded-thumb-ring border-2 transition-colors duration-100 ${
            selected
              ? 'border-studio-fg'
              : disabled
                ? 'border-transparent'
                : 'border-transparent group-hover:border-studio-muted/60 group-focus-visible:border-studio-ring'
          }`}
        />
      </div>

      {/* 单行胶片简称，超出截断，悬停看全名 */}
      <span
        className={`w-full min-w-0 truncate text-[10.5px] leading-[1.2] ${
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
  photoWidth,
  photoHeight,
  thumbs,
  buildingStockId,
  onSelectStock,
}: {
  gallery: StockGallery | null;
  state: EditState | null;
  hasPhoto: boolean;
  photoWidth?: number;
  photoHeight?: number;
  thumbs: ReadonlyMap<number, string>;
  buildingStockId: string | null;
  onSelectStock: (tile: StockTile) => void;
}) {
  const { t } = useI18n();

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
      <div key={brand} className={`flex flex-col gap-2 ${idx > 0 ? 'mt-1' : ''}`}>
        <span className="text-[10px] font-semibold tracking-[0.04em] text-studio-muted">
          {brand}
        </span>
        <div className="grid grid-cols-3 items-start gap-x-1.5 gap-y-2.5">
          {tiles.map((tile) => renderTile(tile, activeFilm === tile.id, disabled))}
        </div>
      </div>
    ));

  const printDisabled = disabled || isReversal;

  return (
    <aside className="glass-pane relative z-0 flex w-film-pane shrink-0 flex-col overflow-hidden">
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

      <div className="studio-scroll flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-3 pb-3 pt-1">
        {gallery ? (
          <>
            {/* 彩色负片 */}
            <PanelSection title={t('inspector.color_negative')}>
              {renderBrandGroups(gallery.negative_groups)}
            </PanelSection>

            {/* 彩色正片（反转片） */}
            {gallery.reversal_groups.length > 0 && (
              <PanelSection title={t('inspector.color_reversal')} divided>
                {renderBrandGroups(gallery.reversal_groups)}
              </PanelSection>
            )}

            {/* 黑白负片 */}
            {gallery.bw_negative_groups.length > 0 && (
              <PanelSection title={t('inspector.bw_negative')} divided>
                {renderBrandGroups(gallery.bw_negative_groups)}
              </PanelSection>
            )}

            {/* 相纸区：彩负显示底片直扫 + 暗房相纸与电影正片；黑白切为黑白相纸；反转片按 D-39 方案 A 灰显标注正片直扫 */}
            <PanelSection
              title={isBw ? t('inspector.bw_paper') : t('inspector.print_medium')}
              divided
              trailing={
                isReversal ? (
                  <GlassBadge className="text-[9.5px]">
                    {t('inspector.direct_scan_badge')}
                  </GlassBadge>
                ) : undefined
              }
            >
              {isBw ? (
                <div className="grid grid-cols-3 items-start gap-x-1.5 gap-y-2.5">
                  {gallery.bw_paper_tiles.map((tile) =>
                    renderTile(tile, activeBwPaper === tile.id, disabled),
                  )}
                </div>
              ) : (
                <>
                  {gallery.direct_scan_tiles.length > 0 && (
                    <div className={`flex flex-col gap-2 ${isReversal ? 'opacity-65' : ''}`}>
                      <span className="text-[10px] font-semibold text-studio-muted">
                        {t('inspector.direct_neg_scan')}
                      </span>
                      <div className="grid grid-cols-3 items-start gap-x-1.5 gap-y-2.5">
                        {gallery.direct_scan_tiles.map((tile) =>
                          renderTile(tile, !isReversal && activePaper === tile.id, printDisabled),
                        )}
                      </div>
                    </div>
                  )}

                  <div className={`mt-1 flex flex-col gap-2 ${isReversal ? 'opacity-65' : ''}`}>
                    <span className="text-[10px] font-semibold text-studio-muted">
                      {t('inspector.darkroom_media')}
                    </span>
                    <div className="grid grid-cols-3 items-start gap-x-1.5 gap-y-2.5">
                      {gallery.print_tiles.map((tile) =>
                        renderTile(tile, !isReversal && activePaper === tile.id, printDisabled),
                      )}
                    </div>
                  </div>
                </>
              )}
            </PanelSection>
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
