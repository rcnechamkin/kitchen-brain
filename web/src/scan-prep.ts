// Getting a photo ready to send: at most 2000 px on the long side, JPEG about 0.85, upright.
export const MAX_SIDE = 2000;
export const QUALITY = 0.85;

/** The size to draw at: the same shape, the long side at most `max`; never scaled up. */
export function fitSize(width: number, height: number, max = MAX_SIDE): { width: number; height: number } {
  const long = Math.max(width, height);
  if (!(long > 0) || long <= max) return { width: Math.round(width), height: Math.round(height) };
  const k = max / long;
  return { width: Math.max(1, Math.round(width * k)), height: Math.max(1, Math.round(height * k)) };
}

/** A picked photo as a small upright JPEG. Falls back to the file itself when the browser cannot decode it. */
export async function prepare(file: Blob): Promise<Blob> {
  try {
    let bitmap: ImageBitmap;
    try {
      bitmap = await createImageBitmap(file, { imageOrientation: "from-image" });
    } catch {
      bitmap = await createImageBitmap(file); // modern browsers apply EXIF by default
    }
    const { width, height } = fitSize(bitmap.width, bitmap.height);
    const canvas = el_canvas(width, height);
    const ctx = canvas.getContext("2d");
    if (!ctx) return file;
    ctx.drawImage(bitmap, 0, 0, width, height);
    bitmap.close?.();
    const out = await new Promise<Blob | null>((done) => canvas.toBlob(done, "image/jpeg", QUALITY));
    return out && out.size > 0 ? out : file;
  } catch {
    return file;
  }
}

function el_canvas(width: number, height: number): HTMLCanvasElement {
  const c = document.createElement("canvas");
  c.width = width;
  c.height = height;
  return c;
}
