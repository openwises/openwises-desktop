#!/bin/sh
# Language switch : closed it shows the 2-letter code 「EN ▾」; the list shows
# code + own name in this order: EN English / ZH 中文 / VI Tiếng Việt / FR Français /
# DE Deutsch / ES Español / ID Bahasa Indonesia / TH ไทย. Lao stays hidden until confirmed.
cd "$(dirname "$0")/../.."
menu=$(node -e 'const I=require("./tauri/ui/i18n.js");process.stdout.write(I.MENU.map(l=>l.code.toUpperCase()+" "+l.label).join("/"))' 2>/dev/null)
want="EN English/ZH 中文/VI Tiếng Việt/FR Français/DE Deutsch/ES Español/ID Bahasa Indonesia/TH ไทย"
if [ "$menu" != "$want" ]; then echo "FAIL language menu: $menu"; exit 1; fi
[ "$(grep -c 'data-lang-pick' tauri/ui/index.html)" -ge 2 ] || { echo "FAIL language switch must be in the sidebar and in Settings"; exit 1; }
if grep -q 'lang/lo.js' tauri/ui/index.html; then echo "FAIL Lao must stay hidden"; exit 1; fi
echo "PASS language menu: $menu"
