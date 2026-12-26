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
  timer: '<circle cx="12" cy="13.500" r="7.500"/><path d="M12 9.500v4M9.500 3h5M18.500 6l1.500 1.500"/>',
  home: '<path d="M4 11l8-7 8 7v9H4zM10 20v-6h4v6"/>',
  lamp: '<path d="M8 4h8l3 8H5zM12 12v7M8 20h8"/>',
  bulb: '<path d="M9 18h6M10 21h4M8.5 14.5A6 6 0 1 1 15.5 14.5V16h-7z"/>',
  shelf: '<path d="M4 4v16M20 4v16M4 12h16M4 19h16M8 12V7M11 12V6M15 19v-4"/>',
  tv: '<path d="M3 5h18v12H3zM8 21h8"/>',
  speaker: '<path d="M6 4h12v16H6z"/><circle cx="12" cy="14" r="3"/><path d="M12 8h.01"/>',
  plug: '<path d="M9 3v5M15 3v5M6 8h12v4a6 6 0 0 1-12 0zM12 18v3"/>',
  fan: '<circle cx="12" cy="12" r="1.5"/><path d="M12 10.5C10 8 10 4 13 3.500c3 0 2 5-1 7M13.500 12c2.500-2 6.500-2 7 1 0 3-5 2-7-1M12 13.500c2 2.500 2 6.500-1 7-3 0-2-5 1-7M10.500 12c-2.500 2-6.500 2-7-1 0-3 5-2 7 1"/>',
  plus: '<path d="M12 5v14M5 12h14" stroke-width="2.250"/>',
  mic: '<path d="M9 3.500h6v10H9zM5.500 11v2a6.500 6.500 0 0 0 13 0v-2M12 19.500V22M8.500 22h7"/>',
  play: '<path d="M8 5l11 7-11 7z" fill="currentColor"/>',
  pause: '<path d="M8 5v14M16 5v14" stroke-width="3"/>',
  warn: '<path d="M12 4l9 16H3zM12 10v5M12 17.500h.01"/>',
  more: '<path d="M5 12h.01M12 12h.01M19 12h.01" stroke-width="3"/>',
  next: '<path d="M9 5.5l6.5 6.5L9 18.5"/>',
  back: '<path d="M15 5l-7 7 7 7"/>',
  down: '<path d="M12 5v13.5M6 13l6 6 6-6"/>',
  copy: '<path d="M9 9h11v11H9z"/><path d="M15 6V4H4v11h2"/>',
  out: '<path d="M8 6h10v10M18 6L6.5 17.5"/>',
};

export type IconName = keyof typeof ICONS;

export function icon(name: IconName): HTMLSpanElement {
  return el("span", { className: "icon", innerHTML: `<svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[name]}</svg>` });
}

/** The part of the page that scrolls: between the header and the box at the bottom, so those never move. */
export const toTop = (): void => document.getElementById?.("view")?.scrollTo(0, 0);

/** At the end of a row that opens something. */
export const chevron = (): HTMLElement => {
  const i = icon("next");
  i.classList.add("chev");
  return i;
};
