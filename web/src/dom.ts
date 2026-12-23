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
  // Gemmy: a heading with lines under it, like the thread it opens.
  kern: '<path d="M4 4h16v4H4z" fill="currentColor"/><path d="M4 13h16M4 18.5h11"/>',
  down: '<path d="M12 5v13.5M6 13l6 6 6-6"/>',
  copy: '<path d="M9 9h11v11H9z"/><path d="M15 6V4H4v11h2"/>',
  out: '<path d="M8 6h10v10M18 6L6.5 17.5"/>',
};

export function icon(name: keyof typeof ICONS): HTMLSpanElement {
  return el("span", { className: "icon", innerHTML: `<svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[name]}</svg>` });
}
