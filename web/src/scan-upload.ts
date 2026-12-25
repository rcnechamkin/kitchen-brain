// One photo upload with real progress (fetch cannot report upload progress, XMLHttpRequest can).
import { authHeaders } from "./api";

export type UploadResult =
  | { kind: "ok" }
  /** The server will never take this photo (too big, not a picture): drop it and say why. */
  | { kind: "drop"; message: string }
  /** No connection, a timeout or a server problem: try again later with the same id. */
  | { kind: "retry" };

export interface XhrLike {
  open(method: string, url: string): void;
  setRequestHeader(name: string, value: string): void;
  send(body: Blob): void;
  abort(): void;
  upload: { onprogress: ((e: { lengthComputable: boolean; loaded: number; total: number }) => void) | null };
  onload: (() => void) | null;
  onerror: (() => void) | null;
  ontimeout: (() => void) | null;
  onabort: (() => void) | null;
  status: number;
  timeout: number;
}

export const uploadLimits = { timeoutMs: 120_000 };

/** What a status means for the photo waiting to go. */
export function classify(status: number): UploadResult {
  if (status >= 200 && status < 300) return { kind: "ok" };
  if (status === 413) return { kind: "drop", message: "That photo is too big." };
  if (status === 415) return { kind: "drop", message: "That isn't a photo we can read." };
  if (status === 503) return { kind: "retry" };
  if (status === 401 || status === 403) return { kind: "retry" }; // needs the key: keep the photo
  if (status >= 400 && status < 500) return { kind: "drop", message: "That photo didn't go through. Try another." };
  return { kind: "retry" };
}

export function uploadScan(
  id: string,
  blob: Blob,
  onProgress: (fraction: number) => void = () => {},
  make: () => XhrLike = () => new XMLHttpRequest() as unknown as XhrLike,
): Promise<UploadResult> {
  return new Promise((resolve) => {
    const x = make();
    x.open("PUT", `/api/v1/receipts/scans/${id}`);
    for (const [k, v] of Object.entries(authHeaders())) x.setRequestHeader(k, v);
    x.setRequestHeader("Content-Type", blob.type || "image/jpeg");
    x.timeout = uploadLimits.timeoutMs;
    x.upload.onprogress = (e) => e.lengthComputable && e.total > 0 && onProgress(Math.min(1, e.loaded / e.total));
    x.onload = () => resolve(classify(x.status));
    x.onerror = x.ontimeout = x.onabort = () => resolve({ kind: "retry" });
    x.send(blob);
  });
}
