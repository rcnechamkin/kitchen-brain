// This member's own Kern privacy calls (kern-core /api/v1/me/*; docs/kern-tab.md). No DOM here, so it can be tested.
// Every call carries this phone's device token, and kern-core takes the member from the token alone: nothing
// here names a person, so a phone can only ever read or change its own member's settings.

export interface KernMe {
  member: string;
  cloudOptIn: boolean;
  cloudOptInSource: "member" | "config" | "default";
}

export interface Remembered {
  id: string;
  content: string;
  scope: string;
  kind: string;
}

export interface Conn {
  origin: string | null;
  token: string;
}

export function meApi(conn: Conn) {
  async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
    if (!conn.origin || !conn.token) throw new Error("not paired");
    const res = await fetch(conn.origin + path, {
      method,
      headers: { Authorization: "Bearer " + conn.token, "X-Kern-Channel": "app", ...(body !== undefined ? { "Content-Type": "application/json" } : {}) },
      body: body === undefined ? undefined : JSON.stringify(body),
      cache: "no-store",
    });
    if (!res.ok) throw new Error(String(res.status));
    return (await res.json()) as T;
  }
  return {
    get: (): Promise<KernMe> => call<KernMe>("GET", "/api/v1/me/settings"),
    setCloud: (cloudOptIn: boolean): Promise<KernMe> => call<KernMe>("PUT", "/api/v1/me/settings", { cloudOptIn }),
    remembered: (): Promise<{ memoryItems: number; conversationTurns: number; pendingProposals: number }> => call("GET", "/api/v1/me/remembered"),
    /** What Kern has kept that is this member's own, or the household's: never another member's shared items. */
    async memory(member: string): Promise<Remembered[]> {
      const { items } = await call<{ items: Remembered[] }>("GET", "/api/v1/memory?limit=100");
      return items.filter((i) => i.scope === "household" || i.scope === "personal:" + member);
    },
    forget: (id: string): Promise<unknown> => call("DELETE", "/api/v1/memory/" + encodeURIComponent(id)),
    async forgetConversations(): Promise<number> {
      return (await call<{ scrubbed: number }>("DELETE", "/api/v1/me/conversations")).scrubbed;
    },
  };
}
