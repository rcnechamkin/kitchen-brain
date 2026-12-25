// Just enough browser for the phone app's modules to load and run under node --test:
// localStorage (a Map), document/window stubs, and a fetch that a FakeServer answers.
// Import this FIRST in a test file: state.ts reads localStorage when it is loaded.
const store = new Map<string, string>();
const g = globalThis as Record<string, unknown>;
g.localStorage = {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => void store.set(k, String(v)),
  removeItem: (k: string) => void store.delete(k),
  clear: () => store.clear(),
};
g.document = { addEventListener: () => {}, visibilityState: "visible" };
g.window = globalThis;
g.matchMedia = () => ({ matches: false, addEventListener: () => {} }); // menu.ts and render.ts read it when loaded

/** What is saved on the "phone" (localStorage), as the next app start would read it. */
export const saved = (key: string): unknown => {
  const raw = store.get("k2:" + key);
  return raw === undefined ? undefined : JSON.parse(raw);
};
export const wipeStorage = (): void => store.clear();
