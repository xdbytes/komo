/**
 * 底部照片条异步轻缩略图提取器：
 * - JPEG / PNG / WebP：直接 `createImageBitmap`（自动遵循 EXIF 方向）缩放到 ≤ 160 px；
 * - DNG / RAW / TIFF：交给独立的 RAW Worker（`RawThumbnailer`，spektrum-web-raw.wasm），和桌面同一份 Rust：
 *   按文件结构取内嵌预览并按文件方向转正（预览在文件末尾也能取到），没有内嵌预览的 RAW 从原始数据出小图、TIFF 整张解码出小图；
 *   不占 Render Worker，也不占打开照片用的解码 Worker；取不到时返回 null 优雅退回图标。
 */

import { RawThumbnailer } from '../engine/rawManager';

const MAX_THUMB_SIDE = 160;

let thumbnailer: RawThumbnailer | null = null;

function rawThumbnailer(): RawThumbnailer {
  if (!thumbnailer) {
    // 和引擎加载 wasm 用同一个根绝对基址（见 transport.ts）
    const base = (import.meta.env.BASE_URL || '/').startsWith('/') ? import.meta.env.BASE_URL || '/' : '/';
    thumbnailer = new RawThumbnailer(new URL(base, window.location.origin).href);
  }
  return thumbnailer;
}

async function bitmapToDataUrl(bitmap: ImageBitmap): Promise<string | null> {
  try {
    const bw = bitmap.width;
    const bh = bitmap.height;
    if (bw <= 0 || bh <= 0) return null;
    const scale = Math.min(1, MAX_THUMB_SIDE / Math.max(bw, bh));
    const tw = Math.max(1, Math.round(bw * scale));
    const th = Math.max(1, Math.round(bh * scale));

    const canvas = document.createElement('canvas');
    canvas.width = tw;
    canvas.height = th;
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    ctx.drawImage(bitmap, 0, 0, tw, th);
    return canvas.toDataURL('image/jpeg', 0.82);
  } finally {
    bitmap.close();
  }
}

export async function extractFilmstripThumbnail(file: File): Promise<string | null> {
  const lower = file.name.toLowerCase();
  const isNativeBrowserImg =
    lower.endsWith('.jpg') ||
    lower.endsWith('.jpeg') ||
    lower.endsWith('.png') ||
    lower.endsWith('.webp');

  try {
    if (isNativeBrowserImg) {
      const bmp = await createImageBitmap(file);
      return await bitmapToDataUrl(bmp);
    }

    const thumb = await rawThumbnailer().thumbnail(file, MAX_THUMB_SIDE);
    if (!thumb) return null;
    const data = new ImageData(new Uint8ClampedArray(thumb.rgba), thumb.width, thumb.height);
    const bmp = await createImageBitmap(data);
    return await bitmapToDataUrl(bmp);
  } catch {
    return null;
  }
}
