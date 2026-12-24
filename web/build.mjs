// Bundles the app and service worker into dist/ next to the static files.
import { build } from "esbuild";
import { cp, readFile, rm, writeFile } from "node:fs/promises";
import { stamp } from "./stamp.mjs";

await rm("dist", { recursive: true, force: true });
await cp("public", "dist", { recursive: true });
const version = Date.now().toString(36);
await writeFile("dist/index.html", stamp(await readFile("dist/index.html", "utf8"), version));
const id = JSON.stringify(version);
const common = { bundle: true, minify: true, target: "es2022", logLevel: "info", define: { BUILD_ID: id } };
await build({ ...common, entryPoints: ["src/main.ts"], outfile: "dist/app.js", format: "iife" });
await build({ ...common, entryPoints: ["sw/sw.ts"], outfile: "dist/sw.js", format: "iife" });
