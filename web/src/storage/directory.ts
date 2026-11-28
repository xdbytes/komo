/**
 * 本地目录照片工作流与 `.spektrum` 参数附属文件读写层（D-18 / UX-07 / WEB-03）：
 * - Chrome / Edge 优先用 File System Access API `showDirectoryPicker({ mode: 'readwrite' })`；
 *   若用户拒绝写权限或处于只读目录，优雅降级只读模式并自动退回 IndexedDB 按轻量指纹存取参数；
 * - Safari / Firefox 降级 `<input webkitdirectory multiple>` 与拖拽文件夹 `webkitGetAsEntry()` 递归展开；
 * - 严格遵守 D-18：同目录旁写文件名为 `<完整文件名>.spektrum`（如 `IMG_0001.CR3.spektrum`）。
 */

export const SUPPORTED_PHOTO_EXTENSIONS = new Set([
  'jpg',
  'jpeg',
  'png',
  'tif',
  'tiff',
  'dng',
  'cr2',
  'cr3',
  'nef',
  'nrw',
  'arw',
  'rw2',
  'orf',
  'ori',
  'pef',
  'raf',
]);

export function isSupportedPhotoFileName(fileName: string): boolean {
  if (fileName.startsWith('.')) return false;
  const dot = fileName.lastIndexOf('.');
  if (dot < 0 || dot === fileName.length - 1) return false;
  return SUPPORTED_PHOTO_EXTENSIONS.has(fileName.slice(dot + 1).toLowerCase());
}

export function sidecarFileNameFor(photoFileName: string): string {
  return `${photoFileName}.spektrum`;
}

// ── File System Access API 最小类型声明（不引入额外 @types 包，保持零新依赖） ──

export interface FsWritableStream {
  write(data: Blob | BufferSource | string): Promise<void>;
  close(): Promise<void>;
  abort?(reason?: unknown): Promise<void>;
}

export interface FsFileHandle {
  readonly kind: 'file';
  readonly name: string;
  getFile(): Promise<File>;
  createWritable(): Promise<FsWritableStream>;
}

export interface FsDirectoryHandle {
  readonly kind: 'directory';
  readonly name: string;
  entries(): AsyncIterableIterator<[string, FsFileHandle | FsDirectoryHandle]>;
  getFileHandle(name: string, options?: { create?: boolean }): Promise<FsFileHandle>;
  queryPermission?(desc?: { mode?: 'read' | 'readwrite' }): Promise<'granted' | 'denied' | 'prompt'>;
  requestPermission?(desc?: { mode?: 'read' | 'readwrite' }): Promise<'granted' | 'denied' | 'prompt'>;
}

interface WindowWithFsAccess extends Window {
  showDirectoryPicker?: (opts?: { mode?: 'read' | 'readwrite' }) => Promise<FsDirectoryHandle>;
  showSaveFilePicker?: (opts?: {
    suggestedName?: string;
    types?: Array<{ description?: string; accept: Record<string, string[]> }>;
  }) => Promise<FsFileHandle>;
}

export function supportsDirectoryPicker(): boolean {
  return typeof window !== 'undefined' && typeof (window as WindowWithFsAccess).showDirectoryPicker === 'function';
}

export function supportsSaveFilePicker(): boolean {
  return typeof window !== 'undefined' && typeof (window as WindowWithFsAccess).showSaveFilePicker === 'function';
}

/**
 * 在同步用户手势内弹出原生保存对话框获取可写句柄（Chrome / Edge）。
 * 若用户主动取消返回 `null`；若当前浏览器不支持此 API 返回 `'unsupported'`。
 */
export async function pickExportFileHandle(
  suggestedName: string,
  format: 'jpeg8' | 'tiff16',
): Promise<FsFileHandle | null | 'unsupported'> {
  const picker = (window as WindowWithFsAccess).showSaveFilePicker;
  if (typeof picker !== 'function') return 'unsupported';
  try {
    return await picker({
      suggestedName,
      types:
        format === 'jpeg8'
          ? [{ description: 'JPEG Image', accept: { 'image/jpeg': ['.jpg', '.jpeg'] } }]
          : [{ description: '16-bit TIFF Image', accept: { 'image/tiff': ['.tif', '.tiff'] } }],
    });
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') {
      return null;
    }
    throw err;
  }
}

export interface DirectoryPhotoItem {
  file: File;
  hasSidecar: boolean;
  /** File System Access API 打开时保留目录句柄，用于读写同目录 `.spektrum`。 */
  dirHandle?: FsDirectoryHandle;
}

export interface OpenedDirectoryResult {
  directoryName: string;
  writable: boolean;
  dirHandle?: FsDirectoryHandle;
  items: DirectoryPhotoItem[];
}

function sortNaturally(a: string, b: string): number {
  return a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' });
}

/**
 * 通过 `window.showDirectoryPicker` 打开本地文件夹：
 * 优先请求 `readwrite` 以便旁写 `.spektrum`；若被拒或不支持写权限，优雅降级只读模式。
 */
export async function openDirectoryWithFsAccess(): Promise<OpenedDirectoryResult | null> {
  const picker = (window as WindowWithFsAccess).showDirectoryPicker;
  if (typeof picker !== 'function') return null;

  let dirHandle: FsDirectoryHandle;
  let writable = false;

  try {
    dirHandle = await picker({ mode: 'readwrite' });
    if (typeof dirHandle.queryPermission === 'function') {
      const state = await dirHandle.queryPermission({ mode: 'readwrite' });
      if (state === 'granted') {
        writable = true;
      } else if (state === 'prompt' && typeof dirHandle.requestPermission === 'function') {
        try {
          writable = (await dirHandle.requestPermission({ mode: 'readwrite' })) === 'granted';
        } catch {
          writable = false;
        }
      }
    } else {
      writable = true;
    }
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') {
      return null;
    }
    // 某些环境拒绝 readwrite 时回退只读模式再试一次
    try {
      dirHandle = await picker({ mode: 'read' });
      writable = false;
    } catch (readErr) {
      if (readErr instanceof DOMException && readErr.name === 'AbortError') {
        return null;
      }
      throw readErr;
    }
  }

  const sidecarNames = new Set<string>();
  const photoHandles: Array<{ name: string; handle: FsFileHandle }> = [];

  for await (const [name, handle] of dirHandle.entries()) {
    if (handle.kind !== 'file') continue;
    if (name.endsWith('.spektrum')) {
      sidecarNames.add(name);
    } else if (isSupportedPhotoFileName(name)) {
      photoHandles.push({ name, handle });
    }
  }

  photoHandles.sort((a, b) => sortNaturally(a.name, b.name));
  const items: DirectoryPhotoItem[] = [];
  for (const { name, handle } of photoHandles) {
    try {
      const file = await handle.getFile();
      items.push({
        file,
        hasSidecar: sidecarNames.has(sidecarFileNameFor(name)),
        dirHandle,
      });
    } catch {
      // 跳过单个无权限文件
    }
  }

  return {
    directoryName: dirHandle.name,
    writable,
    dirHandle,
    items,
  };
}

/** 从 `<input webkitdirectory multiple>` 返回的文件列表整理顶层目录与受支持照片。 */
export function collectWebkitDirectoryFiles(files: File[]): OpenedDirectoryResult | null {
  if (files.length === 0) return null;
  const sidecarPaths = new Set<string>();
  const photos: File[] = [];
  let rootName = '';

  for (const f of files) {
    const rel = (f as File & { webkitRelativePath?: string }).webkitRelativePath || f.name;
    if (!rootName && rel.includes('/')) {
      rootName = rel.split('/')[0] ?? '';
    }
    if (f.name.endsWith('.spektrum')) {
      sidecarPaths.add(rel);
    } else if (isSupportedPhotoFileName(f.name)) {
      photos.push(f);
    }
  }

  photos.sort((a, b) => sortNaturally(a.name, b.name));
  const items: DirectoryPhotoItem[] = photos.map((file) => {
    const rel = (file as File & { webkitRelativePath?: string }).webkitRelativePath || file.name;
    return {
      file,
      hasSidecar: sidecarPaths.has(`${rel}.spektrum`),
    };
  });

  return {
    directoryName: rootName || 'Folder',
    writable: false,
    items,
  };
}

// ── 拖入文件/文件夹递归展开（支持单图、多图与拖入文件夹） ──────────────────

interface WebkitEntry {
  readonly isFile: boolean;
  readonly isDirectory: boolean;
  readonly name: string;
  file?: (success: (f: File) => void, error?: (err: unknown) => void) => void;
  createReader?: () => {
    readEntries: (success: (entries: WebkitEntry[]) => void, error?: (err: unknown) => void) => void;
  };
}

function readAllDirectoryEntries(entry: WebkitEntry): Promise<WebkitEntry[]> {
  return new Promise((resolve) => {
    const reader = entry.createReader?.();
    if (!reader) {
      resolve([]);
      return;
    }
    const acc: WebkitEntry[] = [];
    const readBatch = () => {
      reader.readEntries(
        (batch) => {
          if (batch.length === 0) {
            resolve(acc);
          } else {
            acc.push(...batch);
            readBatch();
          }
        },
        () => resolve(acc),
      );
    };
    readBatch();
  });
}

function entryToFile(entry: WebkitEntry): Promise<File | null> {
  return new Promise((resolve) => {
    entry.file?.(
      (f) => resolve(f),
      () => resolve(null),
    );
  });
}

async function walkEntry(entry: WebkitEntry, out: File[], depth: number): Promise<void> {
  if (depth > 4) return;
  if (entry.isFile) {
    if (isSupportedPhotoFileName(entry.name)) {
      const f = await entryToFile(entry);
      if (f) out.push(f);
    }
    return;
  }
  if (entry.isDirectory) {
    const children = await readAllDirectoryEntries(entry);
    for (const child of children) {
      await walkEntry(child, out, depth + 1);
    }
  }
}

export async function collectDroppedPhotos(
  dataTransfer: DataTransfer,
): Promise<{ files: File[]; directoryName: string | null }> {
  const items = Array.from(dataTransfer.items ?? []);
  const entries: WebkitEntry[] = [];
  for (const item of items) {
    const getEntry = (item as DataTransferItem & { webkitGetAsEntry?: () => WebkitEntry | null })
      .webkitGetAsEntry;
    if (typeof getEntry === 'function') {
      const ent = getEntry.call(item);
      if (ent) entries.push(ent);
    }
  }

  if (entries.length > 0 && entries.some((e) => e.isDirectory)) {
    const files: File[] = [];
    for (const ent of entries) {
      await walkEntry(ent, files, 0);
    }
    files.sort((a, b) => sortNaturally(a.name, b.name));
    const singleDir = entries.length === 1 && entries[0].isDirectory ? entries[0].name : null;
    return { files, directoryName: singleDir };
  }

  const rawFiles = Array.from(dataTransfer.files ?? []).filter((f) =>
    isSupportedPhotoFileName(f.name),
  );
  rawFiles.sort((a, b) => sortNaturally(a.name, b.name));
  return { files: rawFiles, directoryName: null };
}

// ── 目录旁写/读取 `.spektrum` 参数附属文件 ────────────────────────────────────

export async function readDirectorySidecar(
  dirHandle: FsDirectoryHandle,
  photoFileName: string,
): Promise<string | null> {
  try {
    const fh = await dirHandle.getFileHandle(sidecarFileNameFor(photoFileName), { create: false });
    const file = await fh.getFile();
    return await file.text();
  } catch (err) {
    if (err instanceof DOMException && err.name === 'NotFoundError') {
      return null;
    }
    throw err;
  }
}

export async function writeDirectorySidecar(
  dirHandle: FsDirectoryHandle,
  photoFileName: string,
  toml: string,
): Promise<void> {
  const fh = await dirHandle.getFileHandle(sidecarFileNameFor(photoFileName), { create: true });
  const writable = await fh.createWritable();
  try {
    await writable.write(toml);
    await writable.close();
  } catch (err) {
    try {
      await writable.abort?.();
    } catch {
      // ignore abort failure
    }
    throw err;
  }
}

/**
 * 计算照片的轻量本地指纹（用于非目录或只读目录在 IndexedDB 保存/恢复 `.spektrum` 参数）：
 * 混合文件名、文件字节数、最后修改时间与前 16 KiB 文件头 FNV-1a 64-bit 散列，毫秒级完成且不读整张 45 MP RAW。
 */
export async function computePhotoFingerprint(file: File): Promise<string> {
  const headLen = Math.min(file.size, 16_384);
  const bytes = new Uint8Array(await file.slice(0, headLen).arrayBuffer());
  // 两个独立 32 位 FNV-1a 组合 64 位摘要（避免 BigInt 在旧工具链中的开销）
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b9;
  for (let i = 0; i < bytes.length; i++) {
    const b = bytes[i];
    h1 ^= b;
    h1 = Math.imul(h1, 0x01000193) >>> 0;
    h2 ^= b ^ (i & 0xff);
    h2 = Math.imul(h2, 0x85ebca6b) >>> 0;
  }
  const hex = `${h1.toString(16).padStart(8, '0')}${h2.toString(16).padStart(8, '0')}`;
  return `${file.name}|${file.size}|${file.lastModified}|${hex}`;
}
