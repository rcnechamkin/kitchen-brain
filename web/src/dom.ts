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
  list: '<path d="M6 3h12v17.5l-2-1.5-2 1.5-2-1.5-2 1.5-2-1.5-2 1.5z"/><path d="M9 8h6M9 11.5h6M9 15h3"/>',
  pantry: '<path d="M3 10h18M3 21h18"/><path d="M6 4.5h4V10H6zM12.5 6h3.5v4h-3.5zM6 15h3v6H6zM11.5 16h6v5h-6z"/>',
  kitchen: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
  settings: '<path d="M4 7h9M18 7h2M4 17h3M11 17h9"/><circle cx="15.5" cy="7" r="2.25"/><circle cx="9" cy="17" r="2.25"/>',
  tonight: '<path d="M4 10.5h16V14a6 6 0 0 1-6 6h-4a6 6 0 0 1-6-6z"/><path d="M2 10.5h2M20 10.5h2M9.5 7V4.5M14.5 7V4.5"/>',
  // Gemmy: a speech bubble cut like a stone (its corners, and the facets along the top).
  kern: '<path d="M8 3.5h8l4.5 4.5v5L16 17.5h-5L7 21.5v-4.4L3.5 13V8z"/><path d="M3.5 8h17M8 3.5L10 8h4l2-4.5"/>',
  chats: '<path d="M4 6.5h16M4 12h16M4 17.5h10"/>',
  newchat: '<path d="M12.5 4.5h-8v15h15v-8"/><path d="M10 14v-3l7.5-7.5 3 3L13 14z"/>',
  up: '<path d="M12 19V5.5M6 11l6-6 6 6"/>',
  down: '<path d="M12 5v13.5M6 13l6 6 6-6"/>',
  stop: '<path d="M7 7h10v10H7z" fill="currentColor"/>',
  copy: '<path d="M9 9h11v11H9z"/><path d="M15 6V4H4v11h2"/>',
  done: '<path d="M5 12.5l5 5L19.5 7"/>',
  again: '<path d="M19 12a7 7 0 1 1-2.2-5.1L19.5 9"/><path d="M19.5 4.5V9H15"/>',
  out: '<path d="M8 6h10v10M18 6L6.5 17.5"/>',
};

export function icon(name: keyof typeof ICONS): HTMLSpanElement {
  return el("span", { className: "icon", innerHTML: `<svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[name]}</svg>` });
}
