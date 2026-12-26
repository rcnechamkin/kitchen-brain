// Pairing this phone with Kern (docs/kern-tab.md). `kern-admin pair` prints a one-time code (`kpc_…`, 10 minutes) inside a
// `kern-pair:` string; the phone trades it at kern-core `POST /api/v1/pair` for its device token, which is given out once.

/** What was pasted or scanned: a one-time code to trade in, or a device token as it is. */
export type Pairing = { code: string } | { token: string };

const PRINTABLE = /^[\x21-\x7e]{16,512}$/;
const CODE = "kpc_";
const TOKEN = "kdt_";
/** One of the two things a phone can be paired with. Anything else would look paired and be refused on every call. */
const ours = (text: string, prefix: string): boolean => PRINTABLE.test(text) && text.startsWith(prefix);

/** Reads `kern-pair:` + base64url JSON {"code"} or {"token"}, a link to the app ending in one, or the bare code or token. */
export function readPairing(raw: string): Pairing | null {
  let text = raw.trim();
  const link = text.indexOf("#kern-pair=");
  if (link >= 0) text = text.slice(link + "#kern-pair=".length);
  if (/^kern-pair%3a/i.test(text)) text = "kern-pair:" + text.slice("kern-pair%3a".length);
  if (!text.startsWith("kern-pair:")) {
    return ours(text, CODE) ? { code: text } : ours(text, TOKEN) ? { token: text } : null;
  }
  try {
    const b64 = text.slice("kern-pair:".length).replace(/-/g, "+").replace(/_/g, "/");
    const json = JSON.parse(atob(b64.padEnd(Math.ceil(b64.length / 4) * 4, "="))) as { code?: unknown; token?: unknown };
    if (typeof json.code === "string" && ours(json.code, CODE)) return { code: json.code };
    return typeof json.token === "string" && ours(json.token, TOKEN) ? { token: json.token } : null;
  } catch {
    return null;
  }
}

/** Trade a pairing for this phone's token, or say in plain words why not. The code goes to Kern only, in the body. */
export async function redeem(origin: string, pairing: Pairing): Promise<{ token: string; member?: string } | { said: string }> {
  if ("token" in pairing) return pairing;
  let res: Response;
  try {
    res = await fetch(origin + "/api/v1/pair", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ code: pairing.code }),
      cache: "no-store",
    });
  } catch {
    return { said: "Couldn't reach Gemmy. Turn on Tailscale and try again." };
  }
  if (res.status === 401) return { said: "That code's been used or expired. Make a new one." };
  if (res.status === 429) return { said: "Too many tries. Wait a minute." };
  const body = (await res.json().catch(() => null)) as { token?: unknown; member?: unknown } | null;
  if (!res.ok || typeof body?.token !== "string" || !PRINTABLE.test(body.token)) return { said: "Couldn't pair this phone. Try again." };
  return { token: body.token, ...(typeof body.member === "string" ? { member: body.member } : {}) };
}
