#!/bin/sh
# End-to-end: an installed 0.1.1 (Electron) AppImage updates itself into this 0.2.0 (Tauri)
# AppImage from a local feed signed by `ow-release` with the real release key.
# Nothing is published. Runs on a Linux build host (host: Xvfb, node, python3).
#   sh e2e/update-from-011.sh <0.1.1 AppImage> <0.2.0 AppImage> <ow-release binary>
set -eu
OLD=$(readlink -f "$1"); NEW=$(readlink -f "$2"); REL=$(readlink -f "$3")
KEY=${UPDATE_KEY:?set UPDATE_KEY to the test signing key (PEM)}
V=0.2.0; PORT=${PORT:-18775}; CDP=${CDP:-19343}; DNUM=${DNUM:-78}
W=$(mktemp -d /tmp/ow-011-to-020.XXXXXX); echo "work dir $W"
mkdir -p "$W/feed/$V" "$W/app" "$W/home"
cp "$NEW" "$W/feed/$V/OpenWises-Desktop-$V-linux-x86_64.AppImage"
"$REL" sign --key "$KEY" --version $V --dir "$W/feed/$V" >/dev/null
mv "$W/feed/$V/latest.json" "$W/feed/latest.json"   # as `promote` would place it
cp "$OLD" "$W/app/OpenWises.AppImage"; chmod 755 "$W/app/OpenWises.AppImage"
(cd "$W/feed" && exec python3 -m http.server "$PORT" --bind 127.0.0.1 >"$W/http.log" 2>&1) & HTTP=$!
Xvfb ":$DNUM" -screen 0 1280x900x24 >"$W/xvfb.log" 2>&1 & XVFB=$!
cleanup() { kill $HTTP $XVFB 2>/dev/null || true; pkill -f "$W/app/OpenWises.AppImage" 2>/dev/null || true; pkill -f "$W/home" 2>/dev/null || true; }
trap cleanup EXIT
sleep 1
DISPLAY=":$DNUM" HOME="$W/home" APPIMAGE_EXTRACT_AND_RUN=1 OPENWISES_UPDATE_FEED="http://127.0.0.1:$PORT/latest.json" \
  WEBKIT_DISABLE_COMPOSITING_MODE=1 "$W/app/OpenWises.AppImage" --no-sandbox --remote-debugging-port=$CDP >"$W/app.log" 2>&1 &
node -e '
const port=process.argv[1];const sleep=ms=>new Promise(r=>setTimeout(r,ms));
(async()=>{
 let page;for(let i=0;i<60&&!page;i++){try{page=(await (await fetch("http://127.0.0.1:"+port+"/json")).json()).find(t=>t.type==="page");}catch{}if(!page)await sleep(1000);}
 if(!page)throw Error("0.1.1 window never opened");
 const ws=new WebSocket(page.webSocketDebuggerUrl);await new Promise(r=>ws.onopen=r);let id=0;const wait=new Map();
 ws.onmessage=e=>{const m=JSON.parse(e.data);if(wait.has(m.id)){wait.get(m.id)(m.result);wait.delete(m.id);}};
 const ev=expr=>new Promise(r=>{const n=++id;wait.set(n,r);ws.send(JSON.stringify({id:n,method:"Runtime.evaluate",params:{expression:expr,returnByValue:true}}));}).then(r=>r.result.value);
 console.log("running:",await ev("document.getElementById(\"app-version\").textContent"));
 let line="";for(let i=0;i<120;i++){line=await ev("document.getElementById(\"update\").hidden?\"\":document.getElementById(\"update-text\").textContent");if(line)break;await sleep(1000);}
 if(!line)throw Error("no update offered");
 console.log("update line:",line);
 await ev("document.getElementById(\"update-install\").click(),true");console.log("pressed restart");ws.close();
})().catch(e=>{console.error(e);process.exit(1);});
' "$CDP"
for i in $(seq 1 60); do
  [ "$(sha256sum < "$W/app/OpenWises.AppImage")" = "$(sha256sum < "$NEW")" ] && break; sleep 1
done
[ "$(sha256sum < "$W/app/OpenWises.AppImage")" = "$(sha256sum < "$NEW")" ] || { echo "FAIL: AppImage not replaced"; tail -20 "$W/app.log"; exit 1; }
sleep 8
pgrep -af "openwises-desktop|$W/app/OpenWises.AppImage" | head -3
# The old (Electron) process tree is gone and a Tauri process runs: no zygote helpers, one openwises-desktop.
pgrep -f -- "appimage_extracted.*--type=zygote" >/dev/null && { echo "FAIL: the 0.1.1 app is still running"; exit 1; }
pgrep -f "(^|/)openwises-desktop( |$)" >/dev/null || { echo "FAIL: 0.2.0 did not start"; exit 1; }
import -display ":$DNUM" -window root "$W/after-update.png" 2>/dev/null && echo "screenshot $W/after-update.png"
grep -q "GET /$V/" "$W/http.log" || { echo "FAIL: download not seen"; exit 1; }
echo "PASS 0.1.1 updated itself to 0.2.0 (Tauri) from the signed feed and the new app started"
