"use strict";
// Builds ui-dist/ (what the app embeds) from ui/: JS and CSS minified with esbuild (local
// identifiers mangled, globals and strings kept), everything else copied. Source maps go to
// ui-maps/ next to it and are never bundled (kept on the build machine for crash reading).
// Also writes ui-dist/.ow-ui-hash: SHA-256 over the embedded JS/CSS (paths + bytes), which
// build.rs compiles into the binary for the start-up self-check (0.3.20).
const fs = require("node:fs"), path = require("node:path"), crypto = require("node:crypto");
const root = path.join(__dirname, ".."), src = path.join(root, "ui"), out = path.join(root, "ui-dist"), maps = path.join(root, "ui-maps");
const minify = !process.argv.includes("--no-minify");
const esbuild = minify ? require("esbuild") : null;
fs.rmSync(out, { recursive: true, force: true }); fs.rmSync(maps, { recursive: true, force: true });
const files = [];
(function walk(dir) { for (const e of fs.readdirSync(dir, { withFileTypes: true })) { const p = path.join(dir, e.name); if (e.isDirectory()) walk(p); else files.push(path.relative(src, p)); } })(src);
files.sort();
const hash = crypto.createHash("sha256");
for (const rel of files) {
  const from = path.join(src, rel), to = path.join(out, rel);
  fs.mkdirSync(path.dirname(to), { recursive: true });
  const ext = path.extname(rel), vendor = rel.split(path.sep)[0] === "vendor";
  let body = fs.readFileSync(from);
  if (minify && !vendor && (ext === ".js" || ext === ".css")) {
    const r = esbuild.transformSync(body.toString("utf8"), { loader: ext.slice(1), minify: true, charset: "utf8", legalComments: "none", target: "es2020", sourcemap: "external", sourcefile: rel.split(path.sep).join("/") });
    body = Buffer.from(r.code, "utf8");
    const m = path.join(maps, rel + ".map"); fs.mkdirSync(path.dirname(m), { recursive: true }); fs.writeFileSync(m, r.map);
  }
  fs.writeFileSync(to, body);
  if (ext === ".js" || ext === ".css") { hash.update(rel.split(path.sep).join("/") + "\0"); hash.update(body); hash.update("\0"); }
}
fs.writeFileSync(path.join(out, ".ow-ui-hash"), hash.digest("hex"));
console.log("ui-dist: " + files.length + " files" + (minify ? " (minified)" : ""));
