#!/bin/sh
# 0.3.43: release-profile compile check. The e2e and live gates run debug builds, so code that
# only exists (or only breaks) without debug_assertions slipped through to the tag once.
# Run from tauri/ before any release is tagged; exit 1 = do not tag.
# 0.3.61 (repeated): the old chat page was removed for good; never ship it again.
if grep -qE 'chat/chat\.js|id="view-chat"|id="open-simple-chat"|data-view="chat"' ui/index.html; then echo "RELEASE-CHECK FAIL: the old chat page is back in ui/index.html (removed for good)"; exit 1; fi
cargo check --release -p openwises-desktop --locked > /tmp/release-check.log 2>&1 && { echo "RELEASE-CHECK OK"; exit 0; }
echo "RELEASE-CHECK FAIL"; grep -E '^error' -A6 /tmp/release-check.log | head -30; exit 1
