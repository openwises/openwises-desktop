# Browser extension for 本机操作 (design note, 0.3.39 — not built)

Goal: when Claude drives a browser, act on the DOM instead of pixels, and make it obvious
which tabs Claude is using.

## Tab-group badge
- Every tab Claude opens or adopts joins one Chrome tab group titled 「Claude」 with the
  product accent colour (Edge: same API; Firefox: no groups, so a coloured favicon dot + title prefix).
- The group collapses back to a normal tab when the action burst ends (same 1.5 s rule as exec_end).
- The user dragging a tab out of the group = take-control for that tab (Claude is told, like
  the window bar 「你已接管」).

## DOM-level control
- Extension (MV3) talks only to Desktop via native messaging (`com.openwises.desktop`);
  no network, no centre calls. Desktop's desk MCP gains `browser.*` tools:
  navigate, read (accessibility tree, trimmed text), click(selector|ref), type, scroll, screenshot(tab).
- Element refs are per-snapshot ids; a stale ref fails cleanly so Claude re-reads.
- The same policy layer as desk (policy.rs): blocked sites (banking/payments/password managers)
  refuse before the extension acts; password fields are never read or typed.
- Agent cursor + label bubble are drawn in-page by a content script (shadow DOM, pointer-events: none)
  so they track scrolling exactly; the window bar/outline stays Desktop's.
- Esc in the page = stop (content script forwards to Desktop).

## Install / consent
- Offered from Desktop 本机操作 settings with one primary button; off by default; per-profile.
- Strings in languages.json like every surface.

## Open questions (to decide)
- Chrome Web Store listing vs. enterprise-style sideload.
- Whether Safari is in scope.
