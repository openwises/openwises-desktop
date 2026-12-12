"use strict";
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { makeWindow, walk } = require("./helpers/window.cjs");

function makeApp() {
  const w = makeWindow(), { ctx } = w;
  let kind = "claude";
  ctx.ow = { invoke: async () => null, listen() {}, message: e => String(e.message || e) };
  ctx.terminals = { show() {}, relabel() {}, closeFor() {}, activeKind: () => kind, init() {}, retheme() {} };
  ctx.syncView = { show() {}, render() {}, init() {} };
  ctx.filesView = { show() {}, render() {}, init() {} };
  ctx.projectView = { show() {}, render() {}, init() {}, ready: () => true, projectId: () => "p1", label: () => "proj" };
  w.load("app.js");
  const s = ctx.owApp.state;
  Object.assign(s, {
    signedIn: true,
    me: { id: "u1", email: "u@example.com", features: { simple_chat: false } },
    subs: [{ id: "sco_1", node: { name: "Hanoi", host: "n.example" }, plan: { name: "Pro" }, status: "active", usable: true }],
    subsLang: "en",
    selected: "sco_1",
    conn: { sco_1: { state: "ready" } },
  });
  return { ...w, s, setKind(v) { kind = v; } };
}

test("Part A: terminal model picker lists and groups all backend gateway models cleanly", () => {
  const w = makeApp();
  w.s.models = {
    sco_1: {
      gateway: true,
      codex_model: true,
      codex_any_model: false,
      models: [
        { id: "claude-sonnet-4-6" },
        { id: "claude-opus-4-6" },
        { id: "codex/gpt-5.3-codex" },
        { id: "gemini/gemini-2.5-pro" },
        { id: "deepseek/deepseek-chat" },
        { id: "deepseek/deepseek-r1", note: "chat_only" },
        { id: "qwen/qwen3-coder:free" },
        { id: "glm/glm-4.5" },
        { id: "kimi/kimi-k2" },
        { id: "xai/grok-4" },
      ],
    },
  };
  w.setKind("claude");
  w.ctx.owApp.renderAll();
  const sel = w.doc.getElementById("term-model");
  const groups = sel.children.filter(c => c.tagName === "optgroup");
  assert.deepEqual(groups.map(g => g.label), ["Claude", "Gemini", "DeepSeek", "Qwen", "GLM", "Kimi", "xAI"]);
  const vals = sel.options.map(o => o.value);
  assert.ok(vals.includes("claude-sonnet-4-6"));
  assert.ok(vals.includes("gemini/gemini-2.5-pro"));
  assert.ok(vals.includes("deepseek/deepseek-chat"));
  assert.ok(vals.includes("qwen/qwen3-coder:free"));
  assert.ok(vals.includes("glm/glm-4.5"));
  assert.ok(vals.includes("kimi/kimi-k2"));
  assert.ok(vals.includes("xai/grok-4"));
  assert.ok(!vals.includes("codex/gpt-5.3-codex"), "codex model stays under Codex");
  assert.equal(w.ctx.owPrettyModel("claude-sonnet-4-6"), "Sonnet 4.6");
  assert.equal(w.ctx.owPrettyModel("deepseek/deepseek-chat"), "deepseek-chat");
  assert.equal(w.ctx.owPrettyModel("xai/grok-4"), "xAI · grok-4");
});

test("0.3.64 (Kris): no 对话 nav item; the sidebar keeps 全球节点列表 and 论坛", () => {
  const html = require("node:fs").readFileSync(require("node:path").join(__dirname, "..", "ui", "index.html"), "utf8");
  const nav = html.slice(html.indexOf("<nav"), html.indexOf("</nav>"));
  assert.ok(!/data-conv-nav|data-view="chat"|nav\.chat|>对话</.test(nav), "no 对话 item in the sidebar nav");
  assert.ok(nav.includes('data-view="browse"') && nav.includes('id="nav-forum"'), "全球节点列表 and 论坛 stay");
});

test("Part B: owGroupModels groups multi-provider Chat models in deterministic order", () => {
  const w = makeApp();
  const grouped = w.ctx.owGroupModels([
    { id: "kimi/kimi-k2", name: "Kimi K2", provider: "kimi" },
    { id: "deepseek/deepseek-chat", name: "DeepSeek Chat", provider: "deepseek" },
    { id: "codex/gpt-5.3-codex", name: "GPT-5.3 Codex", provider: "codex" },
    { id: "claude-sonnet-4-6", name: "Claude Sonnet 4.6", provider: "anthropic" },
    { id: "gemini/gemini-2.5-pro", name: "Gemini 2.5 Pro", provider: "google" },
  ]);
  assert.deepEqual(Array.from(grouped, g => g.label), ["Claude", "Codex", "Gemini", "DeepSeek", "Kimi"]);
});

test("Sharer UI and Rust allowlists support dynamic providers beyond claude/codex", () => {
  const w = makeApp();
  assert.equal(w.ctx.owProviderLabel("deepseek"), "DeepSeek");
  assert.equal(w.ctx.owProviderLabel("gemini"), "Gemini");
  assert.equal(w.ctx.owProviderLabel("qwen"), "Qwen");
  assert.equal(w.ctx.owProviderLabel("glm"), "GLM");
  assert.equal(w.ctx.owProviderLabel("kimi"), "Kimi");
  assert.equal(w.ctx.owProviderLabel("xai"), "xAI");
  const root = path.join(__dirname, "..");
  const nodeHost = fs.readFileSync(path.join(root, "app/src/node_host.rs"), "utf8");
  const owner = fs.readFileSync(path.join(root, "app/src/owner.rs"), "utf8");
  assert.ok(nodeHost.includes("fam_ok"), "node_host.rs uses dynamic family validation");
  assert.ok(!owner.includes("family != \"claude\" && family != \"codex\""), "owner.rs allows dynamic family slugs");
});
