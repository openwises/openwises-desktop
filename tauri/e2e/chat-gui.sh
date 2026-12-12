#!/bin/sh
# Chat GUI end-to-end run + screenshots (zh/en, light/dark) of a debug build under Xvfb.
# Runs inside the build container as root (throwaway users, keys, sshd, centre, gateway).
#   sh e2e/chat-gui.sh <app binary> <output dir>
# Real paths: sign-in (fake centre), pinned-key SSH to a throwaway workspace,
# history sealed and stored in the workspace over SSH, the model call through
# an SSH forward from the workspace to a test gateway that only listens on the
# "node" loopback, the new-device key handoff between two app instances.
set -eu
APP=$1; OUT=$2
E=/tmp/ow-chat-e2e; rm -rf "$E"; mkdir -p "$E" "$OUT"
HERE=$(cd "$(dirname "$0")" && pwd)
CENTRE_PORT=18766; SSHD_PORT=2298; GW_PORT=18799; U=owchat; SEAT_KEY=sk-e2e-$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')

id $U >/dev/null 2>&1 || useradd -m -s /bin/bash $U; usermod -p '*' $U
WS=/home/$U/workspace; mkdir -p $WS /home/$U/.openwises
cat >> /home/$U/.profile <<P

# --- gateway platform: access config (managed, do not edit) ---
export ANTHROPIC_BASE_URL='http://127.0.0.1:$GW_PORT'
export ANTHROPIC_API_KEY='$SEAT_KEY'
export OPENAI_BASE_URL='http://127.0.0.1:$GW_PORT/v1'
export OPENAI_API_KEY='$SEAT_KEY'
# --- end gateway platform ---
P
chown -R $U:$U /home/$U; chmod 600 /home/$U/.profile

H=$E/home; mkdir -p $H/.ssh; chmod 700 $H/.ssh
ssh-keygen -q -t ed25519 -N '' -C e2e -f $H/.ssh/id_openwises
mkdir -p /home/$U/.ssh; cp $H/.ssh/id_openwises.pub /home/$U/.ssh/authorized_keys; chown -R $U:$U /home/$U/.ssh; chmod 700 /home/$U/.ssh; chmod 600 /home/$U/.ssh/authorized_keys

mkdir -p /run/sshd $E/sshd
ssh-keygen -q -t ed25519 -N '' -f $E/sshd/host
cat > $E/sshd/config <<C
Port $SSHD_PORT
ListenAddress 127.0.0.1
HostKey $E/sshd/host
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
AllowUsers $U
AllowTcpForwarding local
PidFile $E/sshd/pid
LogLevel ERROR
C
/usr/sbin/sshd -f $E/sshd/config

python3 "$HERE/fake_centre.py" $CENTRE_PORT $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre.log 2>&1 &
CENTRE_PID=$!
python3 "$HERE/fake_gateway.py" $GW_PORT "$SEAT_KEY" $E/gateway.log > $E/gateway.out 2>&1 &
GW_PID=$!
cat > /usr/local/bin/xdg-open <<'X'
#!/bin/sh
case "$1" in http://127.0.0.1:*/oauth/authorize*) (curl -s -o /dev/null -L --max-redirs 2 "$1" &) ;; esac
exit 0
X
chmod 755 /usr/local/bin/xdg-open

Xvfb :97 -screen 0 1240x820x24 -nolisten tcp >/dev/null 2>&1 & X1=$!
Xvfb :96 -screen 0 1240x820x24 -nolisten tcp >/dev/null 2>&1 & X2=$!
sleep 1

start() { # device display script
  D=$1; DISP=$2; SCRIPT=$3
  mkdir -p $E/data-$D
  env -i PATH=/usr/local/bin:/usr/bin:/bin HOME=$H USER=root LANG=C.UTF-8 DISPLAY=$DISP XDG_DATA_HOME=$E/data-$D XDG_CONFIG_HOME=$E/data-$D/cfg \
    WEBKIT_DISABLE_COMPOSITING_MODE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 \
    OPENWISES_CENTRE=http://127.0.0.1:$CENTRE_PORT OPENWISES_UI_SCRIPT="$SCRIPT" \
    dbus-run-session -- "$APP" >> $E/app-$D.log 2>&1 &
  echo $!
}
shot() { import -display "$1" -window root "$OUT/$2.png"; echo "shot $2"; }
stop_all() { pkill -xf "$APP" 2>/dev/null || true; sleep 1; }

# Device A: first chat (creates the account key), markdown + code, memory suggestion.
start A :97 "lang=zh;theme=light;signin;connect;chat=open;wait=2;chat=send:请帮我写一个 Python 问候函数，并记住我喜欢简洁的中文回答" >/dev/null
sleep 22; shot :97 zh-light-chat; stop_all
# 0.3.45: rename in the 对话 list is inline (window.prompt hung the webview): menu, Enter, double-click, Esc.
start A :97 "lang=zh;theme=light;signin;connect;chat=open;wait=3;chat=first;wait=1;chat=rename-check" >/dev/null
sleep 16; shot :97 zh-light-chat-rename; stop_all
for L in en vi; do start A :97 "lang=$L;theme=light;signin;connect;chat=open;wait=2;chat=rename-check:open" >/dev/null; sleep 12; shot :97 $L-light-chat-rename-open; stop_all; done

# 0.3.58 local-first: chats, memory and caches stay on this computer; 「同步对话到云端」 is opt-in.
# A 0.3.57 user (chats in the cloud) opens 0.3.58: the cloud history is copied here once, the cloud copy is left
# exactly as it was, and new chats stay local.
R=/home/$U/.openwises; DM=$E/data-M/com.openwises.desktop
start M :97 "lang=zh;theme=light;signin;connect;chatcloud=1;chat=open;wait=2;chat=send:旧版的云端对话 migrate-me" >/dev/null
sleep 24; stop_all
N0=$(find $R/chats -name '*.msg.owc' 2>/dev/null | wc -l)
S0=$(find $R -type f -name '*.owc' 2>/dev/null | sort | xargs -r sha256sum | sha256sum)
python3 - "$DM/chat-device.json" <<'P'
import json, sys
p = sys.argv[1]; d = json.load(open(p)); d['cloud_sync'] = False; d['migrated'] = []; json.dump(d, open(p, 'w'))
P
rm -rf $DM/chat
start M :97 "lang=zh;theme=light;signin;connect;chat=open;wait=4;chat=new;wait=1;chat=send:本机的新对话 local-only" >/dev/null
sleep 26; shot :97 zh-light-chat-localfirst; stop_all
S1=$(find $R -type f -name '*.owc' 2>/dev/null | sort | xargs -r sha256sum | sha256sum)
NL=$(find $DM/chat -name '*.msg.owc' 2>/dev/null | wc -l)
[ "$N0" -ge 2 ] && [ "$S0" = "$S1" ] && echo "PASS local-first chat: the cloud copy ($N0 messages) is untouched and nothing new went to the cloud" || echo "FAIL local-first chat: cloud changed or empty (n=$N0)"
[ "$NL" -ge $((N0 + 2)) ] && grep -aq "cloud history copied to this computer once" $DM/desktop.log && echo "PASS local-first chat: old chats copied here once ($N0), the new chat stored on this computer ($NL messages)" || echo "FAIL local-first chat: local $NL messages (cloud $N0); $(grep -a 'chat sco' $DM/desktop.log | tail -2 | tr '\n' ' ')"
if grep -rlq -e "migrate-me" -e "local-only" $DM/chat; then echo "FAIL plaintext in the local chat copy"; else echo "PASS local chat copy holds no plaintext"; fi
python3 -c "import json,sys; d=json.load(open(sys.argv[1])); sys.exit(0 if d.get('cloud_sync') is False and d.get('migrated') else 1)" $DM/chat-device.json && echo "PASS 「同步对话到云端」 stays off after the copy" || echo "FAIL chat device flags"
if [ -n "${CHAT_RENAME_ONLY:-}" ]; then
  grep -aq "ui: CHECK chat-rename PASS" $E/app-A.log && echo "PASS chat rename inline (menu, Enter, double-click, Esc; stored; no window.prompt)" || echo "FAIL chat rename: $(grep -a 'chat-rename' $E/app-A.log | tail -2 | tr '\n' ' ')"
  kill $CENTRE_PID $GW_PID $X1 $X2 2>/dev/null || true; kill "$(cat $E/sshd/pid)" 2>/dev/null || true
  mkdir -p "$OUT/logs"; cp $E/app-*.log "$OUT/logs/" 2>/dev/null || true; exit 0
fi

start A :97 "lang=en;theme=dark;signin;connect;chat=open;chat=new;wait=1;chat=send:Show me a Rust hello world;chat=long:Please review this long design note about caching and sync" >/dev/null
sleep 30; shot :97 en-dark-chat; stop_all
start A :97 "lang=zh;theme=dark;signin;connect;chat=open;chat=search:Python;chat=first;wait=1;chat=remember;wait=1;chat=send:谢谢，再简单解释一下表格;chat=settings;wait=1" >/dev/null
sleep 26; shot :97 zh-dark-settings; stop_all
start A :97 "lang=en;theme=light;signin;connect;chat=open;chat=first;chat=system;wait=1" >/dev/null
sleep 16; shot :97 en-light-system; stop_all

# Device B (new computer, no key) asks; device A approves after comparing the code.
start B :96 "lang=zh;theme=light;signin;connect;chat=open;wait=1;chat=requestkey" >/dev/null
sleep 14; shot :96 zh-light-newdevice
start A :97 "lang=en;theme=light;signin;connect;chat=open;wait=1;chat=settings;wait=9;chat=approve" >/dev/null
sleep 11; shot :97 en-light-approve
sleep 14; shot :96 zh-light-newdevice-opened
stop_all

FAIL=0
pass() { echo "PASS $1"; }
fail() { echo "FAIL $1"; FAIL=1; }
R=/home/$U/.openwises
[ -f $R/chats/keycheck.owc ] && pass "key check stored in the workspace" || fail "key check"
N=$(find $R/chats -name '*.msg.owc' | wc -l); [ "$N" -ge 4 ] && pass "$N messages stored in the workspace" || fail "messages in workspace ($N)"
[ -n "$(find $R/memory -name '*.mem.owc' 2>/dev/null)" ] && pass "memory note stored in the workspace" || fail "memory in workspace"
if grep -rlq -e "Python" -e "greet" -e "Rust hello" -e "简洁" $R; then fail "plaintext found in the workspace"; else pass "workspace holds no plaintext (sealed objects only)"; fi
[ "$(stat -c %a $R)" = 700 ] && [ -z "$(find $R -type f ! -perm 600)" ] && pass "workspace chat folder 0700, files 0600" || fail "workspace modes"
L=$E/data-A/com.openwises.desktop/chat
[ -n "$(find $L -name '*.msg.owc' 2>/dev/null)" ] && pass "local sealed copy present (sync to this computer on by default)" || fail "local copy"
if grep -rlq -e "Python" -e "greet" -e "简洁" $L; then fail "plaintext in local copy"; else pass "local copy holds no plaintext"; fi
K=$E/data-A/com.openwises.desktop/chat-key-acc_1
[ -f $K ] && [ "$(stat -c %a $K)" = 600 ] && pass "data key in owner-only fallback (no keychain service in the container)" || fail "key storage"
grep -q '"path": "/v1/messages"' $E/gateway.log && pass "model calls reached the node-loopback gateway through the workspace forward" || fail "gateway calls"
grep -q '"cache_control": true' $E/gateway.log && pass "long conversation sent with cache_control breakpoints" || fail "cache_control"
grep -q '"memory_in_system": true' $E/gateway.log && pass "confirmed memory included in later requests" || fail "memory in system"
grep -aq "ui: CHECK chat-rename PASS" $E/app-A.log && pass "chat rename inline (menu, Enter, double-click, Esc; stored; no window.prompt)" || fail "chat rename: $(grep -a 'chat-rename' $E/app-A.log | tail -2 | tr '\n' ' ')"
grep -q "$SEAT_KEY" $E/app-*.log && fail "seat key leaked to app log" || pass "seat key not in app logs"
KB=$E/data-B/com.openwises.desktop/chat-key-acc_1
[ -f $KB ] && cmp -s $K $KB && pass "device B received the same key through the approved handoff" || fail "key handoff"
kill $CENTRE_PID $GW_PID $X1 $X2 2>/dev/null || true; kill "$(cat $E/sshd/pid)" 2>/dev/null || true
mkdir -p "$OUT/logs"; cp $E/gateway.log $E/app-*.log $E/centre.log "$OUT/logs/" 2>/dev/null || true
ls -la "$OUT"
exit $FAIL
