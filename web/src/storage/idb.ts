/**
 * 零第三方依赖的轻量浏览器本地 IndexedDB 持久化层（PRV-01 / 底线 4 Web 版）：
 * - `presets` 表：以标准第 8 版 `.spektrum` TOML 保存用户预设；
 * - `sidecars` 表：非目录模式或只读目录时，按照片轻量指纹保存/恢复 `.spektrum` TOML 参数。
 */

const DB_NAME = 'spektrum-web-studio-v1';
const DB_VERSION = 1;

export const STORE_PRESETS = 'presets';
export const STORE_SIDECARS = 'sidecars';

export interface PresetRecord {
  name: string;
  toml: string;
  updatedAt: number;
}

export interface SidecarRecord {
  fingerprint: string;
  fileName: string;
  toml: string;
  updatedAt: number;
}

let dbPromise: Promise<IDBDatabase> | null = null;

function openDb(): Promise<IDBDatabase> {
  if (dbPromise) return dbPromise;
  dbPromise = new Promise<IDBDatabase>((resolve, reject) => {
    if (typeof indexedDB === 'undefined') {
      reject(new Error('当前浏览器不支持 IndexedDB'));
      return;
    }
    const req = indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(STORE_PRESETS)) {
        db.createObjectStore(STORE_PRESETS, { keyPath: 'name' });
      }
      if (!db.objectStoreNames.contains(STORE_SIDECARS)) {
        db.createObjectStore(STORE_SIDECARS, { keyPath: 'fingerprint' });
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => {
      dbPromise = null;
      reject(req.error ?? new Error('打开本地数据库失败'));
    };
  });
  return dbPromise;
}

function reqToPromise<T>(req: IDBRequest<T>): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error('IndexedDB 操作失败'));
  });
}

function txDone(tx: IDBTransaction): Promise<void> {
  return new Promise<void>((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error('IndexedDB 事务失败'));
    tx.onabort = () => reject(tx.error ?? new Error('IndexedDB 事务已中止'));
  });
}

export async function idbListPresets(): Promise<PresetRecord[]> {
  try {
    const db = await openDb();
    const tx = db.transaction(STORE_PRESETS, 'readonly');
    const all = await reqToPromise(tx.objectStore(STORE_PRESETS).getAll() as IDBRequest<PresetRecord[]>);
    return all.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }));
  } catch {
    return [];
  }
}

export async function idbPutPreset(record: PresetRecord): Promise<void> {
  const db = await openDb();
  const tx = db.transaction(STORE_PRESETS, 'readwrite');
  tx.objectStore(STORE_PRESETS).put(record);
  await txDone(tx);
}

export async function idbDeletePreset(name: string): Promise<void> {
  const db = await openDb();
  const tx = db.transaction(STORE_PRESETS, 'readwrite');
  tx.objectStore(STORE_PRESETS).delete(name);
  await txDone(tx);
}

export async function idbGetSidecar(fingerprint: string): Promise<SidecarRecord | null> {
  try {
    const db = await openDb();
    const tx = db.transaction(STORE_SIDECARS, 'readonly');
    const res = await reqToPromise(
      tx.objectStore(STORE_SIDECARS).get(fingerprint) as IDBRequest<SidecarRecord | undefined>,
    );
    return res ?? null;
  } catch {
    return null;
  }
}

export async function idbPutSidecar(record: SidecarRecord): Promise<void> {
  try {
    const db = await openDb();
    const tx = db.transaction(STORE_SIDECARS, 'readwrite');
    tx.objectStore(STORE_SIDECARS).put(record);
    await txDone(tx);
  } catch {
    // 隐私模式或配额不足时静默降级，不影响当前编辑
  }
}

export async function idbHasSidecar(fingerprint: string): Promise<boolean> {
  const rec = await idbGetSidecar(fingerprint);
  return rec !== null;
}
