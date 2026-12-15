// Model output, read as a small, safe Markdown (SA-41). It becomes a tree of
// plain values first and DOM nodes second, and every bit of text goes in as
// text: raw HTML shows as the characters it is, images are never fetched (only
// their alt words show), and links are only http, https or mailto, opened with
// rel=noopener. No imports here, so the rules can be tested on their own.

export type Inline =
  | { t: "text"; s: string }
  | { t: "strong"; c: Inline[] }
  | { t: "em"; c: Inline[] }
  | { t: "code"; s: string }
  | { t: "link"; href: string; c: Inline[] }
  | { t: "br" };

export type Block =
  | { t: "p"; c: Inline[] }
  | { t: "h"; c: Inline[] }
  | { t: "ul"; items: Inline[][] }
  | { t: "ol"; start: number; items: Inline[][] }
  | { t: "quote"; c: Inline[] }
  | { t: "pre"; s: string }
  | { t: "hr" };

/** A link we'll follow: http(s) or mailto, no user:password@, else null. */
export function safeHref(raw: string): string | null {
  let url: URL;
  try {
    url = new URL(raw.trim());
  } catch {
    return null;
  }
  if (!["http:", "https:", "mailto:"].includes(url.protocol) || url.username || url.password) return null;
  return url.href;
}

/** `[text](href)` starting at `at` (the "["), or null. */
function linkAt(s: string, at: number): { text: string; href: string; end: number } | null {
  let depth = 0;
  for (let i = at; i < s.length; i++) {
    if (s[i] === "\\") {
      i++;
      continue;
    }
    if (s[i] === "[") depth++;
    else if (s[i] === "]" && --depth === 0) {
      if (s[i + 1] !== "(") return null;
      // The href may hold balanced brackets of its own: "(a(b))".
      let close = -1;
      for (let j = i + 2, open = 1; j < s.length; j++) {
        if (s[j] === "(") open++;
        else if (s[j] === ")" && --open === 0) {
          close = j;
          break;
        }
      }
      if (close < 0) return null;
      const href = s.slice(i + 2, close).trim().split(/\s+/)[0] ?? "";
      return { text: s.slice(at + 1, i), href, end: close + 1 };
    }
  }
  return null;
}

const ESCAPABLE = "\\`*_[]()!#>-+.{}|~<";
const word = (c: string | undefined): boolean => !!c && /[\p{L}\p{N}]/u.test(c);

export function inline(s: string, depth = 0): Inline[] {
  const out: Inline[] = [];
  let buf = "";
  const flush = (): void => {
    if (buf) out.push({ t: "text", s: buf });
    buf = "";
  };
  for (let i = 0; i < s.length; ) {
    const c = s[i]!;
    if (c === "\\" && i + 1 < s.length && ESCAPABLE.includes(s[i + 1]!)) {
      buf += s[i + 1];
      i += 2;
      continue;
    }
    if (c === "`") {
      const end = s.indexOf("`", i + 1);
      if (end > i) {
        flush();
        out.push({ t: "code", s: s.slice(i + 1, end) });
        i = end + 1;
        continue;
      }
    }
    if (depth < 4 && (s.startsWith("**", i) || s.startsWith("__", i))) {
      const mark = s.slice(i, i + 2);
      const end = s.indexOf(mark, i + 2);
      if (end > i + 2) {
        flush();
        out.push({ t: "strong", c: inline(s.slice(i + 2, end), depth + 1) });
        i = end + 2;
        continue;
      }
    }
    if (depth < 4 && (c === "*" || (c === "_" && !word(s[i - 1]))) && s[i + 1] !== " ") {
      let end = s.indexOf(c, i + 1);
      while (end > 0 && c === "_" && word(s[end + 1])) end = s.indexOf(c, end + 1);
      if (end > i + 1) {
        flush();
        out.push({ t: "em", c: inline(s.slice(i + 1, end), depth + 1) });
        i = end + 1;
        continue;
      }
    }
    if (c === "!" && s[i + 1] === "[") {
      // An image: its words only. Nothing is ever fetched.
      const m = linkAt(s, i + 1);
      if (m) {
        buf += m.text;
        i = m.end;
        continue;
      }
    }
    if (c === "[") {
      const m = linkAt(s, i);
      if (m) {
        const href = safeHref(m.href);
        flush();
        if (href && depth < 4) out.push({ t: "link", href, c: inline(m.text, depth + 1) });
        else out.push(...inline(m.text, depth + 1));
        i = m.end;
        continue;
      }
    }
    buf += c;
    i++;
  }
  flush();
  return out;
}

/** Lines joined inside one paragraph keep their breaks. */
function lines(parts: string[]): Inline[] {
  return parts.flatMap((p, i) => (i ? [{ t: "br" } as Inline, ...inline(p)] : inline(p)));
}

export function parse(md: string): Block[] {
  const src = md.replace(/\r\n?/g, "\n").split("\n");
  const out: Block[] = [];
  let para: string[] = [];
  const endPara = (): void => {
    if (para.length) out.push({ t: "p", c: lines(para) });
    para = [];
  };
  for (let i = 0; i < src.length; i++) {
    const line = src[i]!;
    const trimmed = line.trim();
    if (/^(```|~~~)/.test(trimmed)) {
      endPara();
      const fence = trimmed.slice(0, 3);
      const body: string[] = [];
      for (i++; i < src.length && !src[i]!.trim().startsWith(fence); i++) body.push(src[i]!);
      out.push({ t: "pre", s: body.join("\n") });
      continue;
    }
    if (!trimmed) {
      endPara();
      continue;
    }
    if (/^([-*_])(\s*\1){2,}$/.test(trimmed)) {
      endPara();
      out.push({ t: "hr" });
      continue;
    }
    const heading = /^#{1,6}\s+(.*)$/.exec(trimmed);
    if (heading) {
      endPara();
      out.push({ t: "h", c: inline(heading[1]!.replace(/\s#+$/, "")) });
      continue;
    }
    if (trimmed.startsWith(">")) {
      endPara();
      const quoted: string[] = [];
      for (; i < src.length && src[i]!.trim().startsWith(">"); i++) quoted.push(src[i]!.trim().replace(/^>\s?/, ""));
      i--;
      out.push({ t: "quote", c: lines(quoted) });
      continue;
    }
    const bullet = /^[-*+]\s+(.*)$/;
    const number = /^(\d{1,9})[.)]\s+(.*)$/;
    if (bullet.test(trimmed) || number.test(trimmed)) {
      endPara();
      const ordered = number.exec(trimmed);
      const items: Inline[][] = [];
      for (; i < src.length; i++) {
        const t = src[i]!.trim();
        const m = ordered ? number.exec(t) : bullet.exec(t);
        if (!m) break;
        items.push(inline(ordered ? m[2]! : m[1]!));
      }
      i--;
      out.push(ordered ? { t: "ol", start: Number(ordered[1]), items } : { t: "ul", items });
      continue;
    }
    para.push(trimmed);
  }
  endPara();
  return out;
}

/** Plain words of a reply (for "Remember this" and copying). */
export function plain(md: string): string {
  const text = (c: Inline[]): string => c.map((n) => (n.t === "text" || n.t === "code" ? n.s : n.t === "br" ? "\n" : "c" in n ? text(n.c) : "")).join("");
  return parse(md)
    .map((b) => (b.t === "pre" ? b.s : b.t === "hr" ? "" : "items" in b ? b.items.map(text).join("\n") : text(b.c)))
    .filter(Boolean)
    .join("\n");
}

/** The DOM for a reply. Only elements this file makes, only text inside them. */
export function render(md: string, doc: Document = document): DocumentFragment {
  const frag = doc.createDocumentFragment();
  const kids = (parent: Node, c: Inline[]): void => {
    for (const n of c) {
      if (n.t === "text") parent.appendChild(doc.createTextNode(n.s));
      else if (n.t === "br") parent.appendChild(doc.createElement("br"));
      else if (n.t === "code") parent.appendChild(Object.assign(doc.createElement("code"), { textContent: n.s }));
      else if (n.t === "link") {
        const a = doc.createElement("a");
        a.href = n.href;
        a.rel = "noopener noreferrer nofollow";
        a.target = "_blank";
        a.referrerPolicy = "no-referrer";
        kids(a, n.c);
        parent.appendChild(a);
      } else kids(parent.appendChild(doc.createElement(n.t)), n.c);
    }
  };
  for (const b of parse(md)) {
    if (b.t === "pre") frag.appendChild(doc.createElement("pre")).appendChild(Object.assign(doc.createElement("code"), { textContent: b.s }));
    else if (b.t === "hr") frag.appendChild(doc.createElement("hr"));
    else if (b.t === "ul" || b.t === "ol") {
      const list = frag.appendChild(doc.createElement(b.t));
      if (b.t === "ol" && b.start !== 1) (list as HTMLOListElement).start = b.start;
      for (const item of b.items) kids(list.appendChild(doc.createElement("li")), item);
    } else kids(frag.appendChild(doc.createElement(b.t === "h" ? "h5" : b.t === "quote" ? "blockquote" : "p")), b.c);
  }
  return frag;
}
