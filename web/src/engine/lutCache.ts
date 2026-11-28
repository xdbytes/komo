/**
 * 浏览器本地持久化 LUT 二进制缓存（OPFS 优先 + IndexedDB 降级，PRV-01 / D-42）：
 * - 运行于 Dedicated Render Worker 或主线程回退上下文，零第三方依赖；
 * - 键名内嵌 `MODEL_CACHE_FORMAT_VERSION` 与各胶片包 `data_version`，数据升级自动失效；
 * - 首次冷建后将紧凑二进制 LUT 落盘，二次打开页面毫秒级注入 `FilmLibrary::ModelCache`。
 */

const OPFS_DIR_NAME = 'spektrum-lut-cache-v1';
const IDB_NAME = 'spektrum-lut-cache-v1';
const IDB_STORE = 'blobs';

// 同一会话内已知本地未命中的键，避免反复做无意义的磁盘查询
const knownMisses = new Set<string>();
// 正在写入的键去重
const inFlightWrites = new Set<string>();

interface SyncAccessHandleLike {
  read(buffer: ArrayBufferView, options?: { at?: number }): number;
  write(buffer: ArrayBufferView, options?: { at?: number }): number;
  truncate(newSize: number): void;
  getSize(): number;
  flush(): void;
  close(): void;
}

interface OpfsFileHandleLike {
  getFile(): Promise<File>;
  createWritable?: () => Promise<{
    write(data: BufferSource): Promise<void>;
    close(): Promise<void>;
    abort?: () => Promise<void>;
  }>;
  createSyncAccessHandle?: () => Promise<SyncAccessHandleLike>;
}

interface OpfsDirHandleLike {
  getDirectoryHandle(name: string, opts?: { create?: boolean }): Promise<OpfsDirHandleLike>;
  getFileHandle(name: string, opts?: { create?: boolean }): Promise<OpfsFileHandleLike>;
}

function keyToFileName(key: string): string {
  return `${key.replace(/[^a-zA-Z0-9._-]/g, '_')}.bin`;
}

let opfsDirPromise: Promise<OpfsDirHandleLike | null> | null = null;

function getOpfsDir(): Promise<OpfsDirHandleLike | null> {
  if (opfsDirPromise) return opfsDirPromise;
  opfsDirPromise = (async () => {
    try {
      const storage = (globalThis.navigator as Navigator & {
        storage?: { getDirectory?: () => Promise<OpfsDirHandleLike> };
      })?.storage;
      if (!storage || typeof storage.getDirectory !== 'function') {
        return null;
      }
      const root = await storage.getDirectory();
      return await root.getDirectoryHandle(OPFS_DIR_NAME, { create: true });
    } catch {
      return null;
    }
  })();
  return opfsDirPromise;
}

let idbPromise: Promise<IDBDatabase | null> | null = null;

function getIdb(): Promise<IDBDatabase | null> {
  if (idbPromise) return idbPromise;
  idbPromise = new Promise((resolve) => {
    try {
      if (typeof indexedDB === 'undefined') {
        resolve(null);
        return;
      }
      const req = indexedDB.open(IDB_NAME, 1);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(IDB_STORE)) {
          db.createObjectStore(IDB_STORE);
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
    } catch {
      resolve(null);
    }
  });
  return idbPromise;
}

async function opfsRead(dir: OpfsDirHandleLike, key: string): Promise<Uint8Array | null> {
  try {
    const fh = await dir.getFileHandle(keyToFileName(key), { create: false });
    const file = await fh.getFile();
    if (file.size === 0) return null;
    return new Uint8Array(await file.arrayBuffer());
  } catch {
    return null;
  }
}

async function opfsWrite(dir: OpfsDirHandleLike, key: string, bytes: Uint8Array): Promise<boolean> {
  try {
    const fh = await dir.getFileHandle(keyToFileName(key), { create: true });
    // Dedicated Worker 下优先使用 SyncAccessHandle（Safari / Chrome / Firefox 性能最高且兼容性好）
    if (typeof fh.createSyncAccessHandle === 'function') {
      const access = await fh.createSyncAccessHandle();
      try {
        access.truncate(0);
        access.write(bytes, { at: 0 });
        access.flush();
        return true;
      } finally {
        access.close();
      }
    }
    if (typeof fh.createWritable === 'function') {
      const writable = await fh.createWritable();
      try {
        const copy = new Uint8Array(bytes.byteLength);
        copy.set(bytes);
        await writable.write(copy);
        await writable.close();
        return true;
      } catch {
        try {
          await writable.abort?.();
        } catch {
          // ignore
        }
        return false;
      }
    }
    return false;
  } catch {
    return false;
  }
}

async function idbRead(key: string): Promise<Uint8Array | null> {
  const db = await getIdb();
  if (!db) return null;
  return new Promise((resolve) => {
    try {
      const tx = db.transaction(IDB_STORE, 'readonly');
      const req = tx.objectStore(IDB_STORE).get(key);
      req.onsuccess = () => {
        const val = req.result;
        if (val instanceof Uint8Array) resolve(val);
        else if (val instanceof ArrayBuffer) resolve(new Uint8Array(val));
        else resolve(null);
      };
      req.onerror = () => resolve(null);
    } catch {
      resolve(null);
    }
  });
}

async function idbWrite(key: string, bytes: Uint8Array): Promise<void> {
  const db = await getIdb();
  if (!db) return;
  return new Promise((resolve) => {
    try {
      const tx = db.transaction(IDB_STORE, 'readwrite');
      const copy = new Uint8Array(bytes.byteLength);
      copy.set(bytes);
      tx.objectStore(IDB_STORE).put(copy.buffer, key);
      tx.oncomplete = () => resolve();
      tx.onerror = () => resolve();
      tx.onabort = () => resolve();
    } catch {
      resolve();
    }
  });
}

export async function lutCacheGet(key: string): Promise<Uint8Array | null> {
  if (knownMisses.has(key)) return null;
  const dir = await getOpfsDir();
  const data = dir ? await opfsRead(dir, key) : await idbRead(key);
  if (!data) {
    knownMisses.add(key);
    return null;
  }
  return data;
}

export async function lutCachePut(key: string, bytes: Uint8Array): Promise<void> {
  if (inFlightWrites.has(key) || bytes.byteLength === 0) return;
  inFlightWrites.add(key);
  try {
    const dir = await getOpfsDir();
    if (dir) {
      const ok = await opfsWrite(dir, key, bytes);
      if (ok) {
        knownMisses.delete(key);
        return;
      }
    }
    await idbWrite(key, bytes);
    knownMisses.delete(key);
  } catch {
    // 配额不足或无痕模式静默忽略
  } finally {
    inFlightWrites.delete(key);
  }
}

export interface CacheBridgeEngine {
  import_cache_entry(key: string, bytes: Uint8Array): boolean;
  export_cache_entry(key: string): Uint8Array | undefined;
}

/**
 * 并发从本地 OPFS/IDB 读取指定缓存键，并按依赖顺序注入引擎 `ModelCache`。
 * 返回仍未命中（需由引擎冷建并随后写回持久化缓存）的键列表。
 */
export async function hydrateKeysFromCache(
  engine: CacheBridgeEngine,
  keys: readonly string[],
): Promise<string[]> {
  if (keys.length === 0) return [];
  const blobs = await Promise.all(keys.map((k) => lutCacheGet(k)));
  const stillMissing: string[] = [];
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i];
    const blob = blobs[i];
    if (!blob || !engine.import_cache_entry(key, blob)) {
      stillMissing.push(key);
    }
  }
  return stillMissing;
}

/**
 * 将引擎刚冷建完成的查找表导出并异步落盘至 OPFS/IDB（不阻塞渲染热路径）。
 */
export function persistBuiltKeys(engine: CacheBridgeEngine, keys: readonly string[]): void {
  for (const key of keys) {
    if (inFlightWrites.has(key)) continue;
    const blob = engine.export_cache_entry(key);
    if (blob && blob.byteLength > 0) {
      void lutCachePut(key, blob);
    }
  }
}
