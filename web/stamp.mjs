// The built page asks for app.js and style.css by build id, so an older copy a browser still holds is never paired
// with a newer page (or the other way round).
export function stamp(page, id) {
  for (const file of ["/app.js", "/style.css"]) {
    if (!page.includes(`"${file}"`)) throw new Error(`index.html no longer asks for ${file}`);
    page = page.replace(`"${file}"`, `"${file}?v=${id}"`);
  }
  return page;
}
