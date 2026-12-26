// "Sign in with Avrana" (kern repo docs/kern-signin.md): this phone keeps a random verifier, Avrana shows the person an Allow
// button and sends the browser back here with a one-time code, and kern-core trades the two for this phone's token.
// The code alone is worth nothing, and one that comes back without the matching `state` is thrown away.

const KEY = "k2:kernSignin";
/** Long enough to sign in to Avrana on the way. */
const WAIT_MS = 15 * 60_000;

const b64url = (bytes: Uint8Array): string => btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const random = (n: number): string => b64url(crypto.getRandomValues(new Uint8Array(n)));

/** Where Avrana's page is, or null when this Gemmy can't be signed in to that way. */
export async function signInPage(origin: string): Promise<string | null> {
  try {
    const res = await fetch(origin + "/api/v1/signin", { cache: "no-store" });
    const { url } = res.ok ? ((await res.json()) as { url?: unknown }) : { url: null };
    return typeof url === "string" && new URL(url).protocol === "https:" ? url : null;
  } catch {
    return null;
  }
}

/** Remember the verifier on this phone and return the address to open. */
export async function startSignIn(page: string): Promise<string> {
  const verifier = random(32);
  const state = random(16);
  const challenge = b64url(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier))));
  localStorage.setItem(KEY, JSON.stringify({ verifier, state, at: Date.now() }));
  const url = new URL(page);
  url.search = new URLSearchParams({ challenge, state }).toString();
  return url.href;
}

interface Kept {
  verifier?: string;
  state?: string;
  at?: number;
}

export type Back = { code: string; verifier: string } | { said: string };

/** Back from Avrana: what the address carried, matched with what this phone kept. null = not a return at all. Used once. */
export function readReturn(hash: string): Back | null {
  if (!hash.startsWith("#avrana-code=")) return null;
  const q = new URLSearchParams(hash.slice(1));
  let kept: Kept | null = null;
  try {
    kept = JSON.parse(localStorage.getItem(KEY) ?? "null") as Kept | null;
  } catch {
    // unreadable: the same as nothing kept
  }
  // A return that isn't ours leaves a sign-in under way alone.
  if (!kept?.verifier || !kept.state || kept.state !== q.get("state")) return { said: "That sign-in started somewhere else. Sign in from here." };
  localStorage.removeItem(KEY);
  const age = Date.now() - (kept.at ?? 0);
  if (age < 0 || age > WAIT_MS) return { said: "That took too long. Sign in again." };
  return { code: q.get("avrana-code") ?? "", verifier: kept.verifier };
}

/** Trade the code. `replaces` is the token this phone held: the server retires it. */
export async function finishSignIn(origin: string, back: { code: string; verifier: string }, replaces: string): Promise<{ token: string; member: string } | { said: string }> {
  let res: Response;
  try {
    res = await fetch(origin + "/api/v1/signin", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ ...back, ...(replaces ? { replaces } : {}) }),
      cache: "no-store",
    });
  } catch {
    return { said: "Couldn't reach Gemmy. Turn on Tailscale and try again." };
  }
  if (res.status === 401) return { said: "That sign-in expired. Try again." };
  if (res.status === 429) return { said: "Too many tries. Wait a minute." };
  const body = (await res.json().catch(() => null)) as { token?: unknown; member?: unknown; detail?: unknown } | null;
  if (res.status === 201 && typeof body?.token === "string" && body.token.startsWith("kdt_") && typeof body.member === "string") return { token: body.token, member: body.member };
  // 403 and 422 carry a sentence written for the person.
  return { said: [403, 422].includes(res.status) && typeof body?.detail === "string" ? body.detail : "Couldn't sign you in. Try again." };
}
