/**
 * 底部照片条异步轻缩略图提取器：
 * - JPEG / PNG / WebP：直接 `createImageBitmap`（自动遵循 EXIF 方向）缩放到 ≤ 160 px；
 * - DNG / RAW / TIFF：纯 JS 轻量扫描前 4 MiB 文件字节定位最大内嵌 JPEG 片段（SOI 0xFFD8 .. EOI 0xFFD9），
 *   零唤醒 RAW Worker、零抢占 Render Worker，毫秒级出图；无法提取时返回 null 优雅退回图标。
 */

const MAX_THUMB_SIDE = 160;
const RAW_SCAN_LIMIT = 4 * 1024 * 1024;

function extractLargestEmbeddedJpeg(bytes: Uint8Array): Uint8Array | null {
  let bestStart = -1;
  let bestEnd = -1;
  let bestLen = 0;

  const len = bytes.length;
  let i = 0;
  while (i < len - 3) {
    // 查找 JPEG SOI 标记 (FF D8 FF)
    if (bytes[i] === 0xff && bytes[i + 1] === 0xd8 && bytes[i + 2] === 0xff) {
      const start = i;
      // 跳过明显的超小非标准段头，向后扫描对应的 EOI (FF D9)
      let j = start + 3;
      let foundEnd = -1;
      while (j < len - 1) {
        if (bytes[j] === 0xff && bytes[j + 1] === 0xd9) {
          foundEnd = j + 2;
          // 跳过极小的缩略图碎片（< 2 KiB），但先记录候选
          if (foundEnd - start >= 2048) break;
        }
        j++;
      }
      if (foundEnd > start) {
        const segLen = foundEnd - start;
        if (segLen > bestLen && segLen >= 1024) {
          bestLen = segLen;
          bestStart = start;
          bestEnd = foundEnd;
        }
        i = foundEnd;
        continue;
      }
    }
    i++;
  }

  if (bestStart >= 0 && bestEnd > bestStart) {
    return bytes.subarray(bestStart, bestEnd);
  }
  return null;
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

    // RAW / DNG / TIFF：先快速提取文件头内嵌 JPEG 预览
    const slice = file.slice(0, Math.min(file.size, RAW_SCAN_LIMIT));
    const buf = await slice.arrayBuffer();
    const jpeg = extractLargestEmbeddedJpeg(new Uint8Array(buf));
    if (!jpeg) return null;
    const blob = new Blob([new Uint8Array(jpeg)], { type: 'image/jpeg' });
    const bmp = await createImageBitmap(blob);
    return await bitmapToDataUrl(bmp);
  } catch {
    return null;
  }
}
