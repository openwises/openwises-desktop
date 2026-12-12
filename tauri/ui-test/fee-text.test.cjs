// Fee text guard. Desktop never states a fee rate: buyers pay the seat price + the
// platform service fee + 支付手续费（仅限 Stripe）, the rate is one setting on openwises.com, and
// sharers pay nothing. A number copied into the app goes stale when the setting changes (the old
// 10% did), so any percentage within 60 characters of a fee word in the app's text fails: UI and
// language files, help, Rust sources and docs. Desktop has no allowed fee constant. Allowed
// non-fee percentages: 100% (a sharer keeps 100% of the seat price), CSS sizes (width:100%), and
// percentages with no fee word nearby (usage bars, progress).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.resolve(__dirname, '..', '..');
const SP = '[ \\u00a0\\u202f]?';
const PERCENT = new RegExp('(?:^|(?<=[^0-9.,]))\\d+(?:[.,]\\d+)?' + SP + '[%％]|十' + SP + '[%％]|百分之[一二三四五六七八九十百]+', 'g');
const FEE = /服务费|手续费|平台费|通道费|费率|零费用|fee|frais|gebühr|tarifa|comisión|biaya|phí|surcharge|commission|ค่าบริการ|ค่าธรรมเนียม/i;
const NON_FEE = [new RegExp('(?:^|(?<=[^0-9.,]))100' + SP + '[%％]', 'g')];
const EXT = new Set(['.js', '.cjs', '.mjs', '.html', '.css', '.json', '.rs', '.md', '.txt', '.toml']);
const SKIP = new Set(['.git', 'node_modules', 'target', 'dist', 'vendor', 'fonts', 'icons', 'ui-test', 'e2e']);

function hits(text) {
  for (const rx of NON_FEE) text = text.replace(rx, (m) => ' '.repeat(m.length));
  const out = [];
  for (const m of text.matchAll(PERCENT)) {
    const lo = Math.max(m.index - 60, 0);
    const hi = Math.min(m.index + m[0].length + 60, text.length);
    if (FEE.test(text.slice(lo, hi))) out.push(text.slice(lo, hi).replace(/\s+/g, ' ').trim());
  }
  return out;
}

function* files(dir) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    if (e.isDirectory()) {
      if (!SKIP.has(e.name)) yield* files(path.join(dir, e.name));
    } else if (EXT.has(path.extname(e.name)) && !/\.lock$|package-lock\.json$/.test(e.name)) {
      yield path.join(dir, e.name);
    }
  }
}

test('the guard flags fee rates and allows non-fee percentages', () => {
  for (const bad of ['席位价 + 10% 平台服务费 + 支付手续费', 'a 12% service fee', 'frais de service de 12 %', 'Servicegebühr 12 %', 'ค่าบริการ 10%', '服务费十%']) {
    assert.ok(hits(bad).length > 0, bad);
  }
  for (const ok of ['分享者零费用：收入 100% 归分享者', 'Free for sharers', '.bar{width:100%}', 'usage 45% of the 5-hour window', '席位价 + 平台服务费 + 支付手续费（仅限 Stripe）']) {
    assert.deepEqual(hits(ok), [], ok);
  }
});

test('no hard-coded fee percentage in Desktop text', () => {
  const problems = [];
  let scanned = 0;
  for (const f of files(ROOT)) {
    const st = fs.statSync(f);
    if (st.size > 4 << 20) continue;
    scanned++;
    for (const h of hits(fs.readFileSync(f, 'utf8'))) problems.push(path.relative(ROOT, f) + ': …' + h + '…');
  }
  assert.ok(scanned > 100, 'scanned only ' + scanned + ' files');
  assert.deepEqual(problems, [], 'state no fee rate in the app; link to the fee page on openwises.com instead');
});
