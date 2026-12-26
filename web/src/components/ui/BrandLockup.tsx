/**
 * KOMO 横排字标，用在顶栏、页脚和设置页（由 build-catalog.mjs 原样复制自仓库
 * assets/logo/lockup-{light,dark}.svg）。静态页没有运行期主题，深浅两张都放进 HTML，
 * 由 `data-theme` 决定显示哪一张。`height` 是字高。
 */
const RATIO = 431.5 / 102;

export function BrandLockup({ height = 12, className = '' }: { height?: number; className?: string }) {
  const size = { height, width: height * RATIO, maxWidth: 'none' };
  return (
    <span role="img" aria-label="Komo" className={`inline-flex shrink-0 select-none ${className}`}>
      <img
        src="/lockup-dark.svg"
        alt=""
        draggable={false}
        style={size}
        className="block [[data-theme=light]_&]:hidden"
      />
      <img
        src="/lockup-light.svg"
        alt=""
        draggable={false}
        style={size}
        className="hidden [[data-theme=light]_&]:block"
      />
    </span>
  );
}
