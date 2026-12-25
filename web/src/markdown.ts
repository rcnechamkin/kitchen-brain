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
  | { t: "ul"; items: Inline[][]; under?: Under }
  | { t: "ol"; start: number; items: Inline[][]; under?: Under }
  | { t: "table"; head: Inline[][]; align: Align[]; rows: Inline[][][] }
  | { t: "quote"; c: Inline[] }
  | { t: "pre"; s: string }
  | { t: "hr" };

/** What sits indented under a list item, by the item's place: nested lists, more paragraphs. */
type Under = Record<number, Block[]>;
type Align = "left" | "center" | "right";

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

/** A bare address in the text. Its last full stop, comma or unmatched bracket belongs to the sentence. */
function bareLink(s: string, at: number): string | null {
  if (at && !/[\s(*_:]/.test(s[at - 1]!)) return null;
  let url = /^https?:\/\/[^\s<>"`|]+/.exec(s.slice(at, at + 2000))?.[0] ?? "";
  for (;;) {
    const end = url.at(-1) ?? "";
    if (/[.,;:!?'*_\]]/.test(end) || (end === ")" && url.split(")").length > url.split("(").length)) url = url.slice(0, -1);
    else break;
  }
  return url && safeHref(url) ? url : null;
}

export function inline(s: string, depth = 0, linked = false): Inline[] {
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
        out.push({ t: "strong", c: inline(s.slice(i + 2, end), depth + 1, linked) });
        i = end + 2;
        continue;
      }
    }
    if (depth < 4 && (c === "*" || (c === "_" && !word(s[i - 1]))) && s[i + 1] !== " ") {
      let end = s.indexOf(c, i + 1);
      while (end > 0 && c === "_" && word(s[end + 1])) end = s.indexOf(c, end + 1);
      if (end > i + 1) {
        flush();
        out.push({ t: "em", c: inline(s.slice(i + 1, end), depth + 1, linked) });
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
        if (href && depth < 4) out.push({ t: "link", href, c: inline(m.text, depth + 1, true) });
        else out.push(...inline(m.text, depth + 1, linked));
        i = m.end;
        continue;
      }
    }
    if (c === "h" && !linked) {
      const url = bareLink(s, i);
      if (url) {
        flush();
        out.push({ t: "link", href: safeHref(url)!, c: [{ t: "text", s: url }] });
        i += url.length;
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

/** A table row's cells: split on "|", but not an escaped one or one inside code. */
function cells(line: string): string[] {
  const out: string[] = [];
  let cell = "";
  let code = false;
  const t = line.trim().replace(/^\|/, "");
  for (let i = 0; i < t.length; i++) {
    const c = t[i]!;
    if (c === "\\" && t[i + 1] === "|") cell += t[++i];
    else if (c === "|" && !code) {
      out.push(cell.trim());
      cell = "";
    } else {
      if (c === "`") code = !code;
      cell += c;
    }
  }
  if (cell.trim()) out.push(cell.trim());
  return out;
}

const RULE_ROW = /^\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?$/;
const BULLET = /^[-*+]\s+(.*)$/;
const NUMBER = /^(\d{1,9})[.)]\s+(.*)$/;
const indent = (line: string): number => /^\s*/.exec(line.replace(/\t/g, "    "))![0].length;

/** A list from line `i`: its items, and what's indented under each. Returns the line after it. */
function listAt(src: string[], from: number, depth: number): { block: Block; end: number } {
  const first = NUMBER.exec(src[from]!.trim());
  const marker = first ? NUMBER : BULLET;
  const base = indent(src[from]!);
  const items: Inline[][] = [];
  const under: string[][] = [];
  let i = from;
  for (; i < src.length; i++) {
    const line = src[i]!;
    const deeper = items.length > 0 && indent(line) >= base + 2;
    if (!line.trim()) {
      // A gap ends the list unless the list goes on after it.
      let next = i + 1;
      while (next < src.length && !src[next]!.trim()) next++;
      const after = src[next];
      if (after === undefined || !(indent(after) >= base + 2 || marker.test(after.trim()))) break;
      under.at(-1)?.push("");
      continue;
    }
    const m = deeper ? null : marker.exec(line.trim());
    if (deeper) under.at(-1)!.push(line.replace(/\t/g, "    ").slice(base + 2));
    else if (m) {
      items.push(inline(first ? m[2]! : m[1]!));
      under.push([]);
    } else break;
  }
  const nested: Under = {};
  under.forEach((lines, n) => {
    if (lines.some((l) => l.trim())) nested[n] = parse(lines.join("\n"), depth + 1);
  });
  const more = Object.keys(nested).length ? { under: nested } : {};
  return { block: first ? { t: "ol", start: Number(first[1]), items, ...more } : { t: "ul", items, ...more }, end: i };
}

export function parse(md: string, depth = 0): Block[] {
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
    if (BULLET.test(trimmed) || NUMBER.test(trimmed)) {
      endPara();
      // Six levels in, a list is drawn flat: nobody nests that far on purpose.
      const { block, end } = listAt(depth < 6 ? src : src.map((l) => l.trim()), i, depth);
      out.push(block);
      i = end - 1;
      continue;
    }
    if (trimmed.includes("|") && src[i + 1]?.includes("|") && RULE_ROW.test(src[i + 1]!.trim())) {
      endPara();
      const head = cells(trimmed);
      const align = cells(src[i + 1]!).map((c): Align => (/^:.*:$/.test(c) ? "center" : c.endsWith(":") ? "right" : "left"));
      const rows: Inline[][][] = [];
      for (i += 2; i < src.length && src[i]!.trim() && src[i]!.includes("|"); i++) {
        const row = cells(src[i]!);
        rows.push(head.map((_, n) => inline(row[n] ?? "")));
      }
      i--;
      out.push({ t: "table", head: head.map((c) => inline(c)), align: head.map((_, n) => align[n] ?? "left"), rows });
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
  const words = (blocks: Block[]): string =>
    blocks
      .map((b) => {
        if (b.t === "pre") return b.s;
        if (b.t === "hr") return "";
        if (b.t === "table") return [b.head, ...b.rows].map((r) => r.map(text).join("\t")).join("\n");
        if (b.t !== "ul" && b.t !== "ol") return text(b.c);
        return b.items
          .map((item, n) => {
            const more = b.under?.[n] ? "\n" + words(b.under[n]).replace(/^/gm, "  ") : "";
            return (b.t === "ol" ? `${b.start + n}. ` : "- ") + text(item) + more;
          })
          .join("\n");
      })
      .filter(Boolean)
      .join("\n");
  return words(parse(md));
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
  const draw = (into: Node, blocks: Block[]): void => {
    for (const b of blocks) {
      if (b.t === "pre") into.appendChild(doc.createElement("pre")).appendChild(Object.assign(doc.createElement("code"), { textContent: b.s }));
      else if (b.t === "hr") into.appendChild(doc.createElement("hr"));
      else if (b.t === "table") {
        // Wider than the screen: the table slides in its own box, never the page.
        const box = into.appendChild(Object.assign(doc.createElement("div"), { className: "tablebox", tabIndex: 0 }));
        const table = box.appendChild(doc.createElement("table"));
        const row = (parent: Node, tag: "th" | "td", line: Inline[][]): void => {
          const tr = parent.appendChild(doc.createElement("tr"));
          line.forEach((c, n) => {
            const cell = tr.appendChild(doc.createElement(tag));
            if (b.align[n] !== "left") cell.className = b.align[n]!;
            kids(cell, c);
          });
        };
        row(table.appendChild(doc.createElement("thead")), "th", b.head);
        const body = table.appendChild(doc.createElement("tbody"));
        for (const line of b.rows) row(body, "td", line);
      } else if (b.t === "ul" || b.t === "ol") {
        const list = into.appendChild(doc.createElement(b.t));
        if (b.t === "ol" && b.start !== 1) (list as HTMLOListElement).start = b.start;
        b.items.forEach((item, n) => {
          const li = list.appendChild(doc.createElement("li"));
          kids(li, item);
          if (b.under?.[n]) draw(li, b.under[n]);
        });
      } else kids(into.appendChild(doc.createElement(b.t === "h" ? "h5" : b.t === "quote" ? "blockquote" : "p")), b.c);
    }
  };
  draw(frag, parse(md));
  return frag;
}
