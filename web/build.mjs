// Bundles the app and service worker into dist/ next to the static files.
import { build } from "esbuild";
import { cp, rm } from "node:fs/promises";

await rm("dist", { recursive: true, force: true });
await cp("public", "dist", { recursive: true });
const common = { bundle: true, minify: true, target: "es2022", logLevel: "info" };
await build({ ...common, entryPoints: ["src/main.ts"], outfile: "dist/app.js", format: "iife" });
await build({
  ...common,
  entryPoints: ["sw/sw.ts"],
  outfile: "dist/sw.js",
  format: "iife",
  define: { BUILD_ID: JSON.stringify(Date.now().toString(36)) },
});
