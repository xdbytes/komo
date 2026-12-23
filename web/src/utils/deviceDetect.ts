/**
 * 终端类型与 WebGPU 能力探测（D-42 1A / WEB-01）：
 * - 精准识别手机与平板（含伪装为 MacIntel 的 iPadOS），避免误伤桌面端普通窄窗口；
 * - 探测 `navigator.gpu` 与可用 Adapter（在桌面无 WebGPU 时切换至本地对比画廊）；
 * - 支持查询参数 `?preview-mobile=1` / `?preview-no-webgpu=1` 用于本地验收预览。
 */

/** iPhone / iPad（含 iPadOS 13+ 默认上报的 Macintosh + 多点触控；桌面 Mac 触控点数为 0）。 */
export function isIosDevice(): boolean {
  if (typeof navigator === 'undefined') return false;
  const ua = navigator.userAgent || '';
  if (/iPhone|iPad|iPod/i.test(ua)) return true;
  return (
    /Macintosh/i.test(ua) &&
    navigator.platform === 'MacIntel' &&
    typeof navigator.maxTouchPoints === 'number' &&
    navigator.maxTouchPoints > 1
  );
}

export function isMobileOrTabletDevice(): boolean {
  if (typeof window === 'undefined' || typeof navigator === 'undefined') return false;

  const params = new URLSearchParams(window.location.search);
  if (params.get('preview-mobile') === '1') return true;
  if (params.get('preview-mobile') === '0') return false;

  const nav = navigator as Navigator & {
    userAgentData?: { mobile?: boolean; platform?: string };
  };

  if (nav.userAgentData?.mobile === true) return true;

  const ua = navigator.userAgent || '';
  // 常见手机与平板 UA（含 Android / iPhone / iPad / HarmonyOS / OpenHarmony）
  if (/iPhone|iPod|iPad|Android|Mobile|Tablet|HarmonyOS|OpenHarmony|PlayBook|Silk/i.test(ua)) {
    return true;
  }

  // 伪装成桌面 Mac 的 iPadOS
  if (isIosDevice()) return true;

  // 兜底：无悬停主指针且粗触控（典型纯触屏平板/手机，绝不误判带鼠标/触控板的桌面窄窗口）
  const coarsePointer = window.matchMedia?.('(pointer: coarse)').matches ?? false;
  const noHover = window.matchMedia?.('(hover: none)').matches ?? false;
  if (coarsePointer && noHover && (navigator.maxTouchPoints ?? 0) > 0) {
    return true;
  }

  return false;
}

export function isPreviewNoWebGpuForced(): boolean {
  if (typeof window === 'undefined') return false;
  return new URLSearchParams(window.location.search).get('preview-no-webgpu') === '1';
}

export function hasNavigatorGpu(): boolean {
  if (isPreviewNoWebGpuForced()) return false;
  return typeof navigator !== 'undefined' && 'gpu' in navigator && Boolean((navigator as Navigator & { gpu?: unknown }).gpu);
}

/** 检测 WebGPU 初始化错误是否属于浏览器/硬件不支持 WebGPU（需展示优雅降级对比画廊）。 */
export function isWebGpuUnavailableError(err: unknown): boolean {
  if (isPreviewNoWebGpuForced()) return true;
  if (!hasNavigatorGpu()) return true;
  const msg = (err instanceof Error ? err.message : String(err ?? '')).toLowerCase();
  return (
    msg.includes('webgpu') ||
    msg.includes('adapter') ||
    msg.includes('适配器') ||
    msg.includes('navigator.gpu')
  );
}
