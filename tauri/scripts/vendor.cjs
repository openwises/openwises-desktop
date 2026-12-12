'use strict';
// Copies xterm.js (MIT) into ui/vendor so the window loads it locally (no CDN).
const fs = require('node:fs'), path = require('node:path');
const root = path.join(__dirname, '..'), out = path.join(root, 'ui', 'vendor');
fs.mkdirSync(out, { recursive: true });
const files = [
  ['@xterm/xterm/lib/xterm.js', 'xterm.js'],
  ['@xterm/xterm/css/xterm.css', 'xterm.css'],
  ['@xterm/xterm/LICENSE', 'xterm.LICENSE'],
  ['@xterm/addon-fit/lib/addon-fit.js', 'addon-fit.js'],
  ['@xterm/addon-fit/LICENSE', 'addon-fit.LICENSE'],
  // 0.3.39: index.html has loaded this since 0.3.38, but it was never copied (wide-char widths fell back to Unicode 6).
  ['@xterm/addon-unicode11/lib/addon-unicode11.js', 'addon-unicode11.js'],
  ['@xterm/addon-unicode11/LICENSE', 'addon-unicode11.LICENSE']
];
for (const [from, to] of files) fs.copyFileSync(path.join(root, 'node_modules', from), path.join(out, to));
console.log('vendor: copied', files.length, 'files to ui/vendor');
