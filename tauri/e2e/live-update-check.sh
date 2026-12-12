#!/bin/sh
# After promoting: an installed 0.1.1 AppImage reads the LIVE feed
# (https://openwises.com/downloads/desktop/latest.json), offers 0.2.0, downloads
# it (signature + checksums checked by 0.1.1) and, after "Restart to update",
# is replaced by the published 0.2.0 AppImage. Runs on a Linux build host (host: Xvfb, node).
#   sh e2e/live-update-check.sh <0.1.1 AppImage>
set -eu
OLD=$(readlink -f "$1"); CDP=${CDP:-19353}; DNUM=${DNUM:-79}
W=$(mktemp -d /tmp/ow-live-update.XXXXXX); echo "work dir $W"
mkdir -p "$W/app" "$W/home"
cp "$OLD" "$W/app/OpenWises.AppImage"; chmod 755 "$W/app/OpenWises.AppImage"
Xvfb ":$DNUM" -screen 0 1280x900x24 >"$W/xvfb.log" 2>&1 & XVFB=$!
cleanup() { kill $XVFB 2>/dev/null || true; pkill -f "$W/app/OpenWises.AppImage" 2>/dev/null || true; pkill -f "openwises-desktop --no-sandbox" 2>/dev/null || true; }
trap cleanup EXIT
sleep 1
DISPLAY=":$DNUM" HOME="$W/home" APPIMAGE_EXTRACT_AND_RUN=1 "$W/app/OpenWises.AppImage" --no-sandbox --remote-debugging-port=$CDP >"$W/app.log" 2>&1 &
node -e '
const port=process.argv[1];const sleep=ms=>new Promise(r=>setTimeout(r,ms));
(async()=>{
 let page;for(let i=0;i<60&&!page;i++){try{page=(await (await fetch("http://127.0.0.1:"+port+"/json")).json()).find(t=>t.type==="page");}catch{}if(!page)await sleep(1000);}
 if(!page)throw Error("0.1.1 window never opened");
 const ws=new WebSocket(page.webSocketDebuggerUrl);await new Promise(r=>ws.onopen=r);let id=0;const wait=new Map();
 ws.onmessage=e=>{const m=JSON.parse(e.data);if(wait.has(m.id)){wait.get(m.id)(m.result);wait.delete(m.id);}};
 const ev=expr=>new Promise(r=>{const n=++id;wait.set(n,r);ws.send(JSON.stringify({id:n,method:"Runtime.evaluate",params:{expression:expr,returnByValue:true}}));}).then(r=>r.result.value);
 console.log("running:",await ev("document.getElementById(\"app-version\").textContent"));
 let line="";for(let i=0;i<300;i++){line=await ev("document.getElementById(\"update\").hidden?\"\":document.getElementById(\"update-text\").textContent");if(line)break;await sleep(1000);}
 if(!line)throw Error("no update offered from the live feed");
 console.log("update line:",line);
 await ev("document.getElementById(\"update-install\").click(),true");console.log("pressed restart");ws.close();
})().catch(e=>{console.error(e);process.exit(1);});
' "$CDP"
NEW_SHA=$(curl -fsSL https://openwises.com/downloads/desktop/0.2.0/OpenWises-Desktop-0.2.0-linux-x86_64.AppImage | sha256sum | cut -d" " -f1)
for i in $(seq 1 90); do [ "$(sha256sum < "$W/app/OpenWises.AppImage" | cut -d" " -f1)" = "$NEW_SHA" ] && break; sleep 1; done
[ "$(sha256sum < "$W/app/OpenWises.AppImage" | cut -d" " -f1)" = "$NEW_SHA" ] || { echo "FAIL: not replaced by the published 0.2.0"; tail -20 "$W/app.log"; exit 1; }
sleep 8
# The old (Electron) process tree is gone and a Tauri process runs: no zygote helpers, one openwises-desktop.
pgrep -f -- "appimage_extracted.*--type=zygote" >/dev/null && { echo "FAIL: the 0.1.1 app is still running"; exit 1; }
pgrep -f "(^|/)openwises-desktop( |$)" >/dev/null || { echo "FAIL: 0.2.0 did not start"; exit 1; }
echo "PASS live feed: 0.1.1 updated itself to the published 0.2.0 and the new app started"
