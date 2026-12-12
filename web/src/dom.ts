// Small helpers for building the page without a framework.
type Child = Node | string;

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> = {},
  ...kids: Child[]
): HTMLElementTagNameMap[K] {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...kids);
  return node;
}

export function button(className: string, onclick: () => void, kid: Child, ariaLabel?: string): HTMLButtonElement {
  return el("button", { type: "button", className, onclick, ...(ariaLabel ? { ariaLabel } : {}) }, kid);
}

const ICONS = {
  list: '<path d="M10 6h10M10 12h10M10 18h10"/><path d="M4 6l1 1 2-2M4 12l1 1 2-2M4 18l1 1 2-2"/>',
  pantry: '<rect x="4" y="3" width="16" height="18" rx="2"/><path d="M4 9h16M4 15h16"/>',
  trends: '<path d="M4 20h16"/><path d="M5 15l4-5 4 3 6-8"/>',
  more: '<path stroke-width="2.6" d="M5 12h.01M12 12h.01M19 12h.01"/>',
};

export function icon(name: keyof typeof ICONS): HTMLSpanElement {
  return el("span", { className: "icon", innerHTML: `<svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[name]}</svg>` });
}
