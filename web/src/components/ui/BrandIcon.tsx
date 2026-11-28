import brandIconUrl from '@repo-assets/logo/icon.svg';

/**
 * Spektrum 官方矢量光谱徽标（直接复用仓库 assets/logo/icon.svg 原稿，零手改、零外链）。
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
      src={brandIconUrl}
      alt="Spektrum"
      width={size}
      height={size}
      draggable={false}
      className={`shrink-0 select-none ${className}`}
      style={{ width: size, height: size }}
    />
  );
}
