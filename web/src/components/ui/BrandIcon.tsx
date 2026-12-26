/**
 * Komo 官方应用图标，用在 48 px 及以上的位置（由 build-catalog.mjs 原样复制自仓库 assets/logo/icon.svg -> /favicon.svg，
 * 零手改、零外链、SSG 76 页共用单份根绝对路径零重复内联）。
 */
export function BrandIcon({
  size = 18,
  className = '',
}: {
  size?: number;
  className?: string;
}) {
  return (
    <img
      src="/favicon.svg"
      alt="Komo"
      width={size}
      height={size}
      draggable={false}
      className={`shrink-0 select-none ${className}`}
      style={{ width: size, height: size }}
    />
  );
}
