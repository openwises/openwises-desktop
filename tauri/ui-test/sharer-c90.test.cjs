'use strict';
// c90 Desktop sharer completion: % allowance input (never USD), plan delete
// (with optional end_seats confirm on plan_in_use), clean-ended seats,
// Rust allowlist parity, and 9-language strings.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');

const ROOT = path.join(__dirname, '..');
const appJS = fs.readFileSync(path.join(ROOT, 'ui', 'app.js'), 'utf8');
const nodeHostRS = fs.readFileSync(path.join(ROOT, 'app', 'src', 'node_host.rs'), 'utf8');
const fakeCentrePY = fs.readFileSync(path.join(ROOT, 'e2e', 'fake_centre.py'), 'utf8');
const I = require(path.join(ROOT, 'ui', 'i18n.js'));

test('assignPanel collects optional percent allowance and sends limits_pct.all', () => {
  assert.ok(appJS.includes("const pct = inp('pct', 'number')"), 'pct input present');
  assert.ok(appJS.includes('body.limits_pct = { all: pctNum }'), 'sends limits_pct.all');
  assert.ok(appJS.includes("path: 'sharer/nodes/' + inst + '/seats/clean-ended'"), 'clean-ended endpoint wired');
  assert.ok(appJS.includes("path: 'sharer/nodes/' + inst + '/plans/' + encodeURIComponent(ref) + '/delete'"), 'plan delete endpoint wired');
  assert.ok(appJS.includes('endSeats ? { end_seats: true } : {}'), 'plan delete end_seats confirm wired');
});

test('Rust sharer_path_ok allowlists all c90 sharer endpoints', () => {
  for (const suffix of ['/hide', '/seats/clean-ended', '/delete', '/plans/']) {
    assert.ok(nodeHostRS.includes(suffix), 'node_host.rs allowlists ' + suffix);
  }
  assert.ok(fakeCentrePY.includes('/seats/clean-ended') && fakeCentrePY.includes('/plans/([A-Za-z0-9_-]+)/delete'), 'fake_centre supports c90 endpoints');
});

test('all 9 languages carry the c90 sharer keys', () => {
  const keys = ['assign.pct', 'assign.pctAuto', 'assign.cleanEnded', 'assign.cleaned', 'plan.delete', 'plan.deleted', 'plan.deleteEndSeats'];
  for (const lang of ['zh', 'en', 'vi', 'fr', 'de', 'es', 'id', 'th', 'lo']) {
    const cat = lang === 'zh' || lang === 'en' ? I.STRINGS[lang] : require(path.join(ROOT, 'ui', 'lang', lang + '.js')).main;
    for (const k of keys) {
      assert.ok(typeof cat[k] === 'string' && cat[k].trim().length > 0, lang + ' missing ' + k);
    }
  }
});

test('sharer assign panel uses aligned grid, custom-styled selects (macOS safe), and action bar', () => {
  const css = fs.readFileSync(path.join(ROOT, 'ui', 'style.css'), 'utf8');
  assert.ok(css.includes('.sharer-assign{display:grid;'), 'assign card uses card grid frame');
  assert.ok(appJS.includes("className: 'plan-row assign-grid'"), 'assign form uses balanced grid');
  assert.ok(appJS.includes("className: 'assign-actions'"), 'assign buttons share action bar');
  assert.ok(!appJS.includes("link small assign-clean-ended"), 'clean-ended is a styled button, not raw link');
  assert.ok(css.includes('-webkit-appearance:none;appearance:none'), 'select strips native macOS Aqua height/chrome');
  assert.ok(css.includes('.plan-wiz .plan-row input,.plan-wiz .plan-row select'), 'inputs and selects share exact height');
});
