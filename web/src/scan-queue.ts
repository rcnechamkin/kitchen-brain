// Photos waiting to go to the server. A photo is saved here the moment it is taken (IndexedDB), with an id
// the phone makes, and stays until the server has answered 2xx. The same id is sent on every retry, so a
// lost answer never makes a second scan.
import { uploadScan, type UploadResult } from "./scan-upload";

export interface Queued {
  id: string;
  blob: Blob;
  at: number;
}

/** Where the photos are kept. IndexedDB in the app; a Map in tests. */
export interface QueueStore {
  put(item: Queued): Promise<void>;
  all(): Promise<Queued[]>;
  remove(id: string): Promise<void>;
}

export function memoryStore(): QueueStore {
  const m = new Map<string, Queued>();
  return {
    put: async (i) => void m.set(i.id, i),
    all: async () => [...m.values()],
    remove: async (id) => void m.delete(id),
  };
}

export function idbStore(): QueueStore {
  const open = (): Promise<IDBDatabase> =>
    new Promise((resolve, reject) => {
      const r = indexedDB.open("kitchen-scans", 1);
      r.onupgradeneeded = () => r.result.createObjectStore("photos", { keyPath: "id" });
      r.onsuccess = () => resolve(r.result);
      r.onerror = () => reject(r.error);
    });
  const run = async <T>(mode: IDBTransactionMode, f: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> => {
    const db = await open();
    return new Promise<T>((resolve, reject) => {
      const req = f(db.transaction("photos", mode).objectStore("photos"));
      req.onsuccess = () => (db.close(), resolve(req.result));
      req.onerror = () => (db.close(), reject(req.error));
    });
  };
  return {
    put: async (i) => void (await run("readwrite", (s) => s.put(i))),
    all: async () => ((await run("readonly", (s) => s.getAll())) as Queued[]).sort((a, b) => a.at - b.at),
    remove: async (id) => void (await run("readwrite", (s) => s.delete(id))),
  };
}

export type Uploader = (id: string, blob: Blob, onProgress: (f: number) => void) => Promise<UploadResult>;

export interface ScanQueue {
  /** Save a photo and return its id; the caller then flushes. */
  add(blob: Blob): Promise<string>;
  /** Try every waiting photo, oldest first. One at a time; a second call while running does nothing. */
  flush(): Promise<void>;
  waiting(): Promise<Queued[]>;
  /** 0..1 for the photo going now, by id. */
  progress: Map<string, number>;
  /** Ids the server accepted, ready to be followed. */
  onSent: (id: string) => void;
  /** A photo the server will never take. */
  onDropped: (id: string, message: string) => void;
  onChange: () => void;
}

export function newId(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID(); // secure contexts only
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6]! & 0x0f) | 0x40;
  b[8] = (b[8]! & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

export function createQueue(store: QueueStore, upload: Uploader = uploadScan, makeId: () => string = newId): ScanQueue {
  let running = false;
  const q: ScanQueue = {
    progress: new Map(),
    onSent: () => {},
    onDropped: () => {},
    onChange: () => {},
    async add(blob) {
      const id = makeId();
      await store.put({ id, blob, at: Date.now() });
      q.onChange();
      return id;
    },
    waiting: () => store.all(),
    async flush() {
      if (running) return;
      running = true;
      try {
        for (const item of await store.all()) {
          q.progress.set(item.id, 0);
          q.onChange();
          const r = await upload(item.id, item.blob, (f) => (q.progress.set(item.id, f), q.onChange()));
          if (r.kind === "retry") {
            q.progress.delete(item.id);
            q.onChange();
            break; // no connection or a sick server: the rest would fail the same way
          }
          await store.remove(item.id);
          q.progress.delete(item.id);
          if (r.kind === "ok") q.onSent(item.id);
          else q.onDropped(item.id, r.message);
          q.onChange();
        }
      } finally {
        running = false;
      }
    },
  };
  return q;
}
