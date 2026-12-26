// This member's own Gemmy settings (kern-core /api/v1/me/*, memory and documents; docs/kern-tab.md). No DOM here, so it can be tested.
// Every call carries this phone's device token, and kern-core takes the member from the token alone: nothing
// here names a person, so a phone can only ever read or change its own member's settings.

export interface KernMe {
  member: string;
  cloudOptIn: boolean;
  cloudOptInSource: "member" | "config" | "default";
  /** Only there when this member has an assistant account of their own set up. */
  personalProvider?: boolean;
}

export interface Connector {
  id: string;
  kind: "calendar" | "mcp" | "builtin";
  name: string;
  description?: string;
  state: "on" | "off" | "needs_setup" | "error";
  detail?: string;
  tools?: { name: string; description?: string; access: "read" | "write" }[];
  removable: boolean;
  /** A calendar the speaker and the other phones may read too. */
  household?: boolean;
}

export interface MediaLink {
  linked: boolean;
  configured?: boolean;
  /** Whether the room speaker may use this link; absent on a server that can't. */
  voice?: boolean;
  /** Whether the person's own Claude Code may use this link; absent on a server that can't. */
  claude?: boolean;
}

export interface Doc {
  id: string;
  title: string;
  scope: string;
  ingestedAt?: string;
}

/** A refusal, with the server's own sentence when it wrote one. */
export class Refused extends Error {
  constructor(
    readonly status: number,
    readonly detail: string,
  ) {
    super(String(status));
  }
}

/** What to tell the person: the server's reason when it's about what they sent, else that it didn't work. */
export function trouble(e: unknown): string {
  if (!(e instanceof Refused)) return "Couldn't reach Gemmy. Try again.";
  if (e.status === 401) return "This phone isn't signed in to Gemmy anymore.";
  if (e.status === 413) return "That's too big.";
  if (e.status === 429) return "Too many tries. Wait a minute.";
  if (e.detail && [400, 403, 409, 422].includes(e.status)) return e.detail.charAt(0).toUpperCase() + e.detail.slice(1).replace(/[.\s]*$/, "") + ".";
  return "That didn't work. Try again.";
}

/** For a part of Gemmy this phone can't have: null, and nothing is shown. An older kern-core answers a route it doesn't know
 *  with 404, or with 403 (its catch-all for paths behind sign-in). */
export async function ifThere<T>(asked: Promise<T>): Promise<T | null> {
  try {
    return await asked;
  } catch (e) {
    if (e instanceof Refused && [403, 404, 405].includes(e.status)) return null;
    throw e;
  }
}

/** An address a person pasted, as https (calendar apps hand out webcal://), or null when it isn't one. */
export function httpsAddress(raw: string): string | null {
  try {
    const url = new URL(raw.trim().replace(/^webcals?:/i, "https:"));
    return url.protocol === "https:" && !url.username && !url.password ? url.href : null;
  } catch {
    return null;
  }
}

/** The biggest file the server reads (kern-core MAX_UPLOAD_BYTES). */
export const MAX_FILE = 25 * 1024 * 1024;

export interface Remembered {
  id: string;
  content: string;
  scope: string;
  kind: string;
  createdAt?: string;
}

export interface Conn {
  origin: string | null;
  token: string;
}

export function meApi(conn: Conn) {
  async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
    if (!conn.origin || !conn.token) throw new Error("not paired");
    const file = body instanceof Blob;
    const type = file ? body.type || "application/octet-stream" : "application/json";
    const res = await fetch(conn.origin + path, {
      method,
      headers: { Authorization: "Bearer " + conn.token, "X-Kern-Channel": "app", ...(body !== undefined ? { "Content-Type": type } : {}) },
      body: body === undefined ? undefined : file ? body : JSON.stringify(body),
      cache: "no-store",
    });
    const said = (await res.json().catch(() => null)) as (T & { detail?: unknown }) | null;
    if (!res.ok) throw new Refused(res.status, typeof said?.detail === "string" ? said.detail : "");
    return said as T;
  }
  return {
    get: (): Promise<KernMe> => call<KernMe>("GET", "/api/v1/me/settings"),
    setCloud: (cloudOptIn: boolean): Promise<KernMe> => call<KernMe>("PUT", "/api/v1/me/settings", { cloudOptIn }),
    setPersonal: (personalProvider: boolean): Promise<KernMe> => call<KernMe>("PUT", "/api/v1/me/settings", { personalProvider }),
    remembered: (): Promise<{ memoryItems: number; conversationTurns: number; pendingProposals: number }> => call("GET", "/api/v1/me/remembered"),
    /** What Gemmy has kept that is this member's own, or the household's: never another member's shared items. */
    async memory(member: string): Promise<Remembered[]> {
      const { items } = await call<{ items: Remembered[] }>("GET", "/api/v1/memory?limit=100");
      return items.filter((i) => i.scope === "household" || i.scope === "personal:" + member);
    },
    about: (): Promise<{ text: string; max: number; withheld?: boolean }> => call("GET", "/api/v1/me/about"),
    setAbout: (text: string): Promise<{ text: string }> => call("PUT", "/api/v1/me/about", { text }),
    /** Memories nobody has looked at in months. */
    old: async (): Promise<{ id: string; text: string; since: string }[]> => (await call<{ items: { id: string; text: string; since: string }[] }>("GET", "/api/v1/me/old")).items ?? [],
    stillTrue: (id: string): Promise<unknown> => call("POST", "/api/v1/me/old/" + encodeURIComponent(id)),
    forget: (id: string): Promise<unknown> => call("DELETE", "/api/v1/memory/" + encodeURIComponent(id)),
    async forgetConversations(): Promise<number> {
      return (await call<{ scrubbed: number }>("DELETE", "/api/v1/me/conversations")).scrubbed;
    },

    connectors: async (): Promise<Connector[]> => (await call<{ connectors: Connector[] }>("GET", "/api/v1/me/connectors")).connectors ?? [],
    /** The server tries the address before it keeps it. The address and token go up once and are never sent back. */
    addConnector: (it: { kind: "calendar" | "mcp"; name: string; url: string; token?: string; household?: boolean }): Promise<Connector> => call("POST", "/api/v1/me/connectors", it),
    setConnector: (id: string, enabled: boolean): Promise<unknown> => call("PUT", "/api/v1/me/connectors/" + encodeURIComponent(id), { enabled }),
    shareConnector: (id: string, household: boolean): Promise<unknown> => call("PUT", "/api/v1/me/connectors/" + encodeURIComponent(id), { household }),
    removeConnector: (id: string): Promise<unknown> => call("DELETE", "/api/v1/me/connectors/" + encodeURIComponent(id)),

    mediaLink: (): Promise<MediaLink> => call("GET", "/api/v1/me/media-link"),
    linkMedia: (token: string): Promise<unknown> => call("PUT", "/api/v1/me/media-link", { token }),
    unlinkMedia: (): Promise<unknown> => call("DELETE", "/api/v1/me/media-link"),
    setMediaClaude: (enabled: boolean): Promise<unknown> => call("PUT", "/api/v1/me/media-link/claude", { enabled }),
    setMediaVoice: (enabled: boolean): Promise<unknown> => call("PUT", "/api/v1/me/media-link/voice", { enabled }),

    documents: async (): Promise<Doc[]> => (await call<{ sources: Doc[] }>("GET", "/api/v1/knowledge")).sources ?? [],
    addDocument: (file: File, scope: "personal" | "household"): Promise<unknown> =>
      call("POST", "/api/v1/knowledge/upload?" + new URLSearchParams({ filename: file.name, title: file.name.replace(/\.[a-z0-9]{1,5}$/i, "") || file.name, scope }).toString(), file),
    removeDocument: (id: string): Promise<unknown> => call("DELETE", "/api/v1/knowledge/" + encodeURIComponent(id)),
  };
}
