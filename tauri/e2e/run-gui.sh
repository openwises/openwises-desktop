#!/bin/sh
# GUI end-to-end run + screenshots (zh/en, light/dark) of a debug build under Xvfb.
# Runs inside the build container as root (throwaway users, keys and sshd).
#   sh e2e/run-gui.sh <app binary> <output dir>
# Uses: a fake centre (e2e/fake_centre.py), a throwaway sshd on 127.0.0.1 with a
# pinned host key, a test user whose `claude`/`codex` are stubs that print a banner.
set -eu
APP=$1; OUT=$2
E=/tmp/ow-e2e; rm -rf "$E"; mkdir -p "$E" "$OUT"
HERE=$(cd "$(dirname "$0")" && pwd)
CENTRE_PORT=${E2E_CENTRE_PORT:-18765}; SSHD_PORT=${E2E_SSHD_PORT:-2299}; U=owtest; XD=${E2E_DISPLAY:-87}

# --- test user + workspace (stub CLIs clearly marked as stubs)
id $U >/dev/null 2>&1 || useradd -m -s /bin/bash $U; usermod -p '*' $U  # unlocked, no password (sshd refuses locked accounts)
WS=/home/$U/workspace; mkdir -p $WS/website $WS/api /home/$U/.openwises
cat > /usr/local/bin/claude <<'EOF'
#!/bin/sh
printf '%s\n' "$*" >> /home/owtest/claude-args.txt
pwd -P >> /home/owtest/claude-cwd.txt
echo $$ >> /home/owtest/claude-pids.txt
# 0.3.41 holder e2e: like the real CLI, a session file (Desktop finds the conversation id and resumes by it).
case "$*" in *--resume*) ;; *) [ -e /home/owtest/claude-sid-on ] && { d=$HOME/.claude/projects/$(pwd -P | sed 's/[^A-Za-z0-9]/-/g'); mkdir -p "$d"; : > "$d/359ad7ef-1c2d-4e5f-8a9b-0c1d2e3f4a5b.jsonl"; };; esac
ARGS="$*"
printf '\033[1;33m* Claude Code\033[0m  (e2e test stub, not the real CLI)\n'
printf '  cwd: %s\n  gateway: %s\n  model: %s\n\n' "$(pwd)" "${ANTHROPIC_BASE_URL:-node gateway (configured in workspace)}" "${ANTHROPIC_MODEL:-node default}"
while printf '\033[36m> \033[0m' && IFS= read -r line; do [ "$line" = "/exit" ] && exit 0
  # /lines: 500 numbered lines, then ESC[3J (erase scrollback) like a full-screen redraw.
  # /tick: a status line redrawn in place for 2 s (like Claude Code's spinner).
  # /suggest: an answer with a reply option, then a prompt with a dim ghost suggestion.
  # /desk, /desktype: the 本机操作 round trip (stub MCP client -> node relay -> Desktop).
  [ "$line" = "/desk" ] && { python3 /usr/local/bin/ow-desk-client.py "$ARGS" shot; continue; }
  [ "$line" = "/desktype" ] && { python3 /usr/local/bin/ow-desk-client.py "$ARGS" type; continue; }
  case "$line" in "/deskcall "*) python3 /usr/local/bin/ow-desk-client.py "$ARGS" call "${line#/deskcall }"; continue;; esac
  [ "$line" = "/suggest" ] && { printf '● 改好了。要改内网吗？回「改内网」继续\n\n\033[36m> \033[0m\033\067\033[2m运行测试\033[0m\033\070'; IFS= read -r line; printf 'stub received: %s\n' "$line"; continue; }
  # /stream: a ~60 s answer like the real CLI - answer lines, a spinner + footer redrawn in place
  # several times a second, reply hints and a numbered list mid-stream (chips must stay frozen).
  [ "$line" = "/stream" ] && { i=0; n=$(( ${E2E_STREAM_SECS:-60} * 5 )); while [ $i -lt $n ]; do
      [ $((i % 5)) -eq 0 ] && { printf '\r\033[2K\033[1A\r\033[2K'; [ $((i % 50)) -eq 25 ] && printf '  要改内网吗？回「改内网」继续\n' || { [ $((i % 50)) -eq 45 ] && printf '  1. 先测\n  2. 再改\n' || printf '● 第 %d 行输出\n' $((i / 5)); }; printf '\n'; }
      printf '\r\033[2K\033[1A\r\033[2K\033[33m✻ Working… (%ds · esc to interrupt)\033[0m\n\r\033[2K  ⏵⏵ accept edits on · %d tokens' $((i / 5)) $((i * 37)); sleep 0.2; i=$((i+1)); done
    printf '\r\033[2K\033[1A\r\033[2K● 完成。回「继续」或「停止」\n\n'; continue; }
  # 0.3.46: /add-dir <path> like the real CLI (adds a working directory to the running session); /cat <file>.
  case "$line" in "/add-dir "*) printf 'Add directory to workspace?\n \342\235\257 1. Yes, for this session\n   2. No\n'; IFS= read -r ans; [ -z "$ans" ] || { echo cancelled; continue; }; printf '%s\n' "${line#/add-dir }" >> /home/owtest/claude-adddir.txt; printf 'Added %s as a working directory.\n' "${line#/add-dir }"; continue;; "/cat "*) cat "${line#/cat }"; continue;; esac
  [ "$line" = "/size" ] && { printf 'PTY %s\n' "$(stty size)"; continue; }
  [ "$line" = "/tick" ] && { i=0; while [ $i -lt 10 ]; do printf '\r\033[2K  working %d' $i; sleep 0.2; i=$((i+1)); done; printf '\n'; continue; }
  [ "$line" = "/lines" ] && { i=1; while [ $i -le 500 ]; do printf 'line %04d\n' $i; i=$((i+1)); done; printf '\033[3J'; continue; }
  # Shift+Enter sends ESC+CR: a line ending in ESC continues the prompt (multi-line input).
  buf=''; while :; do case "$line" in *"$(printf '\033')") buf="$buf${line%?} ⏎ "; printf '\033[36m. \033[0m'; IFS= read -r line || break;; *) break;; esac; done
  printf 'stub received: %s\n' "$buf$line"; done
EOF
cat > /usr/local/bin/codex <<'STUB'
#!/bin/sh
[ "${1:-}" = "--help" ] && { echo 'OpenWises launcher accepts: --model'; exit 0; }
printf '%s\n' "$*" >> /home/owtest/codex-args.txt
# Like the real CLI: a session file with this folder as cwd (Desktop reads its id).
d=$HOME/.codex/sessions/2026/11/20; mkdir -p "$d"
case "$(pwd -P)" in */my-project) sid=0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a;; *) sid=0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5f;; esac
[ -e "$d/rollout-e2e-$sid.jsonl" ] || printf '{"type":"session_meta","payload":{"id":"%s","cwd":"%s"}}\n' "$sid" "$(pwd -P)" > "$d/rollout-e2e-$sid.jsonl"
printf '\033[1;33m* Codex\033[0m  (e2e test stub, not the real CLI)\n  cwd: %s\n' "$(pwd)"
[ -n "${CODEX_HOME:-}" ] && { printf '  per-tab config (%s):\n' "$CODEX_HOME"; sed 's/^/    /' "$CODEX_HOME/config.toml"; }
printf '\n'
while printf '\033[36m> \033[0m' && IFS= read -r line; do printf 'stub received: %s\n' "$line"; done
STUB
cp "$HERE/desk-client.py" /usr/local/bin/ow-desk-client.py
chmod 755 /usr/local/bin/claude /usr/local/bin/codex /usr/local/bin/ow-desk-client.py
NOW=$(date +%s)
cat > /home/$U/.openwises/usage.json <<EOF
{"updated":$NOW,"families":{"claude":{"h5_pct":82,"h5_reset":$((NOW+3*3600+1200)),"week_pct":13,"week_reset":$((NOW+4*86400))},"codex":{"h5_pct":7,"h5_reset":$((NOW+2*3600)),"week_pct":3,"week_reset":$((NOW+4*86400))}}}
EOF
cat > /home/$U/.profile <<PROFILE
export ANTHROPIC_BASE_URL=http://127.0.0.1:$CENTRE_PORT/gw
export ANTHROPIC_API_KEY=owk_test_workspace_key
export OPENAI_BASE_URL=http://127.0.0.1:$CENTRE_PORT/gw/v1
export OPENAI_API_KEY=owk_test_workspace_key
PROFILE
chown -R $U:$U /home/$U

# --- client home with the registered key
H=$E/home; mkdir -p $H/.ssh; chmod 700 $H/.ssh
ssh-keygen -q -t ed25519 -N '' -C e2e -f $H/.ssh/id_openwises
mkdir -p /home/$U/.ssh; cp $H/.ssh/id_openwises.pub /home/$U/.ssh/authorized_keys; chown -R $U:$U /home/$U/.ssh; chmod 700 /home/$U/.ssh; chmod 600 /home/$U/.ssh/authorized_keys; cp /home/$U/.ssh/authorized_keys /home/$U/.ssh/authorized_keys.e2e-base

# --- throwaway sshd
mkdir -p /run/sshd $E/sshd
ssh-keygen -q -t ed25519 -N '' -f $E/sshd/host
cat > $E/sshd/config <<EOF
Port $SSHD_PORT
ListenAddress 127.0.0.1
HostKey $E/sshd/host
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
AllowUsers $U
PidFile $E/sshd/pid
LogLevel ERROR
EOF
/usr/sbin/sshd -f $E/sshd/config

# --- fake centre
python3 "$HERE/fake_centre.py" $CENTRE_PORT $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre.log 2>&1 &
CENTRE_PID=$!
python3 "$HERE/fake_centre.py" 18767 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS empty > $E/centre-empty.log 2>&1 &
CENTRE2_PID=$!

# --- "browser": follows the authorize redirect to the app's loopback callback
cat > /usr/local/bin/xdg-open <<'EOF'
#!/bin/sh
case "$1" in http://127.0.0.1:*/oauth/authorize*) (curl -s -o /dev/null -L --max-redirs 2 "$1" &) ;; esac
exit 0
EOF
chmod 755 /usr/local/bin/xdg-open

Xvfb :$XD -screen 0 2560x1600x24 -nolisten tcp >/dev/null 2>&1 &
XVFB=$!
sleep 1

run() { # name script seconds
  NAME=$1; SCRIPT=$2; SECS=$3
  if [ -n "${ONLY:-}" ]; then case " $ONLY " in *" $NAME "*) ;; *) return 0;; esac; fi
  if [ -n "${AUDIT_ONLY:-}" ]; then case "$NAME" in a-*) ;; *) return 0;; esac; fi
  DN=${DATA_AS:-$NAME}; [ -n "${KEEP_DATA:-}" ] || rm -rf $E/data-$DN; mkdir -p $E/data-$DN
  # 0.3.58: 「云端工作区」 is off by default; the flows before 0.3.58 test the cloud workspace, so they turn it
  # on first (CLOUD=1, the default here); the local-first flows run with CLOUD=0; CLOUD=auto leaves it alone.
  case "${CLOUD:-1}" in 0|1) SCRIPT="cloud=${CLOUD:-1};$SCRIPT";; esac
  # 0.3.68: new conversations with a folder run on this computer by default; the flows before 0.3.68 test the
  # node path, so they choose 云端运行 first (RUN=local for the local agent flows).
  SCRIPT="runmode=${RUN:-cloud};$SCRIPT"
  env -i PATH=/usr/local/bin:/usr/bin:/bin HOME=${HOME_OVERRIDE:-$H} USER=root LANG=C.UTF-8 DISPLAY=:$XD XDG_DATA_HOME=$E/data-$DN XDG_CONFIG_HOME=$E/data-$DN/cfg \
    WEBKIT_DISABLE_COMPOSITING_MODE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 \
    OPENWISES_CENTRE=http://127.0.0.1:${CENTRE_OVERRIDE:-$CENTRE_PORT} OPENWISES_UI_SCRIPT="$SCRIPT" OPENWISES_E2E_PICK="${PICK:-}" OPENWISES_E2E_WINDOW="${WIN:-1240x820}" OPENWISES_SSH="${OW_SSH:-}" OPENWISES_E2E_STALL_OPEN="${STALL:-}" \
    ${E2E_PROXY:+HTTPS_PROXY=$E2E_PROXY} ${DESK_ESC:+OPENWISES_DESK_FAKE_ESC=$DESK_ESC} ${DESK_TAKE:+OPENWISES_DESK_FAKE_TAKE=$DESK_TAKE} ${DESK_LOCK:+OPENWISES_DESK_FAKE_LOCK=$DESK_LOCK} ${E2E_WS:+OPENWISES_E2E_WS=$E2E_WS} ${E2E_EDGE:+OPENWISES_EDGE_PROBE=$E2E_EDGE} \
    "OPENWISES_E2E_NO_BROWSER=1" "OPENWISES_E2E_PING_DELAY=2" "OPENWISES_E2E_PORT_SHIFT=1000" "OPENWISES_FAKE_COPIES=${FAKE_COPIES:-}" "OPENWISES_FAKE_BUNDLE=${FAKE_BUNDLE:-}" OPENWISES_E2E_LOCAL_NODE="${LOCAL_NODE:-}" ${ANTHROPIC_API_KEY:+ANTHROPIC_API_KEY=$ANTHROPIC_API_KEY} OPENWISES_E2E_LOCAL_CLAUDE="${LOCAL_CLAUDE:-}" OPENWISES_E2E_CLAUDE_RELEASES="${CLAUDE_RELEASES:-}" OPENWISES_E2E_LOCAL_NODE_ID="${LOCAL_NODE_ID:-}" OPENWISES_DESK_FAKE="${DESK_FAKE:-}" OPENWISES_DESK_FAKE_LOG="$E/desk-$NAME.log" OPENWISES_DESK_FAKE_APP="${DESK_APP:-}" OPENWISES_DESK_FAKE_SECURE="${DESK_SECURE:-}" ${DESK_NOAX:+OPENWISES_DESK_FAKE_NOAX=$DESK_NOAX} ${DESK_NOSCREEN:+OPENWISES_DESK_FAKE_NOSCREEN=$DESK_NOSCREEN} \
    dbus-run-session -- "$APP" ${LINK:-} > $E/app-$NAME.log 2>&1 &
  P=$!
  ( while kill -0 $P 2>/dev/null; do if grep -aq "E2E-DROP-NOW" $E/app-$NAME.log 2>/dev/null; then N0=$(pgrep -fc "sshd(-session)?: $U" 2>/dev/null || true); pkill -KILL -f "sshd(-session)?: $U" 2>/dev/null || true; echo "drop hook: killed $N0 $U ssh sessions" >> $E/drop-$NAME.log; break; fi; sleep 0.25; done ) &
  if [ -n "${QUIT_TIMING:-}" ]; then
    # 0.3.64: time from the window close (the UI logs it) to the app process gone; $E/quit-$NAME.ms.
    i=0; T0=; while [ $i -lt $((SECS * 10)) ] && kill -0 $P 2>/dev/null; do
      if [ -z "$T0" ] && grep -aq "closing the window" $E/app-$NAME.log 2>/dev/null; then T0=$(date +%s%3N); fi
      sleep 0.1; i=$((i + 1)); done
    T1=$(date +%s%3N); rm -f $E/quit-$NAME.ms; [ -n "$T0" ] && ! kill -0 $P 2>/dev/null && echo $((T1 - T0)) > $E/quit-$NAME.ms
  else sleep "$SECS"; fi
  import -display :$XD -window root -crop "${WIN:-1240x820}+0+0" "$OUT/$NAME.png"
  kill $P 2>/dev/null || true; sleep 1; pkill -xf "$APP" 2>/dev/null || true
  cp $E/app-$NAME.log $OUT/ 2>/dev/null || true; [ -f $E/drop-$NAME.log ] && cat $E/drop-$NAME.log >> $OUT/app-$NAME.log
  echo "shot $NAME"
}

run zh-light-signin  "lang=zh;theme=light;check=no-english;check=notice-zh;check=bar-state:out" 10
run en-dark-signin-bar "lang=en;theme=dark;wait=2;check=bar-state:out" 10
# 0.3.33: top bar = one row (node chip with the public label + tabs, 28 px, same centre, 8 px gap).
for L in zh en; do for TH in light dark; do run "$L-$TH-onenode" "lang=$L;theme=$TH;signin;connect;wait=2;open=claude;wait=3;open=codex;wait=2;open=shell;wait=3;check=topbar-one" 24; done; done
# 0.3.35: the centre stops answering after sign-in: one actionable banner, never twice.
for L in zh en; do
  FAKE_OFFLINE_AFTER=7 python3 "$HERE/fake_centre.py" 18795 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-offline-$L.log 2>&1 &
  sleep 1; CENTRE_OVERRIDE=18795 run "$L-light-offline" "lang=$L;theme=light;signin;wait=8;check=centre-banner;wait=2" 26
  sleep 1
done
# 0.3.37 P0: a slow link (500 ms each way ≈ 1 s per SSH round trip, like #56) opens a shell and a Claude
# tab on the first try; the second tab rides the same seat connection.
python3 "$HERE/slow_proxy.py" 2633 $SSHD_PORT 500 > $E/slow.log 2>&1 &
SLOW_PID=$!
python3 "$HERE/fake_centre.py" 18797 2633 $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-slow.log 2>&1 &
SLOWC_PID=$!; sleep 1
WIN=1440x900 CENTRE_OVERRIDE=18797 run zh-light-slow "lang=zh;theme=light;signin;connect;wait=1;check=tab-time:shell:45;check=tab-time:claude:45;check=tab-time:shell:20;wait=1" 160
kill $SLOW_PID $SLOWC_PID 2>/dev/null || true
WIN=1440x900 run zh-light-newfrom "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;check=no-global-new;check=new-from:browse:row;check=new-from:settings:row;check=new-from:browse:key;check=new-from:settings:key;check=new-from:mine:key;check=conv-from:browse;check=conv-from:settings;wait=1" 80
# 0.3.38: CJK in the terminal: the bundled mono font, two cells per character, no gaps (screenshot gate).
WIN=1440x900 run zh-light-cjk "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;type=echo 中文没有空隙：ABCD 你好，世界。\n;wait=4;check=cjk-font" 30
WIN=1440x900 run zh-light-toggle "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;check=toggle-twice;wait=1" 24
# 0.3.38 (the user's shape): own node #3 with a paid AND an admin-assigned seat, offline own #19/#7, prefs from an
# older client. 全部关闭 stays closed through focus changes and a prefs pull, and after a restart.
FAKE_OWNER=1 python3 "$HERE/fake_centre.py" 18803 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-owner.log 2>&1 &
KRIS_PID=$!; sleep 1
CENTRE_OVERRIDE=18803 WIN=1440x900 run zh-light-user-before "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;open=shell;wait=3" 26
for L in zh en; do CENTRE_OVERRIDE=18803 WIN=1280x800 run "$L-light-user-city" "lang=$L;theme=light;signin;wait=6;check=city-lang;wait=1" 30; done
KEEP_DATA=1 DATA_AS=zh-light-user-before CENTRE_OVERRIDE=18803 WIN=1440x900 run zh-light-user-close "lang=zh;theme=light;signin;wait=6;check=close-undo;check=close-stays;check=bar-state:closed;check=new-none;wait=1" 64
KEEP_DATA=1 DATA_AS=zh-light-user-before CENTRE_OVERRIDE=18803 WIN=1440x900 run zh-light-user-restart "lang=zh;theme=light;signin;wait=2;check=closed-after-restart;check=open-connects;check=palette;wait=1" 50
# 0.3.38: back from other pages to the SAME conversation (row, node row, 「← 返回对话」, ⌘[ / Esc), owner fixture.
# 0.3.38: 使用者 | 分享者, remembered across a restart; ⌘N only for 使用者; copy keys.
CENTRE_OVERRIDE=18803 WIN=1440x900 run zh-light-role "lang=zh;theme=light;signin;wait=4;check=role-switch;wait=1" 30
KEEP_DATA=1 DATA_AS=zh-light-role CENTRE_OVERRIDE=18803 WIN=1440x900 run zh-light-role-restart "lang=zh;theme=light;signin;wait=4;check=role-persist;wait=1" 24
WIN=1440x900 run zh-light-copykeys "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;check=copy-keys;wait=1" 30
CENTRE_OVERRIDE=18803 WIN=1440x900 run zh-light-return "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;type=echo keep-this-line\\n;wait=2;check=conv-return;check=node-return;check=back-conv;wait=1" 50
# 0.3.38 F audit (AUDIT=1): every screen and state touched by this release on the real-user-shaped fixture,
# 1280 and 1440, zh and en, light and dark. Shots only (named a-<lang>-<theme>-<width>-<screen>).
if [ -n "${AUDIT:-}" ]; then
  for V in 1280x800:zh:light 1280x800:zh:dark 1280x800:en:light 1280x800:en:dark 1440x900:zh:light 1440x900:zh:dark 1440x900:en:light 1440x900:en:dark 1440x900:vi:light 1440x900:fr:light 1440x900:de:light 1440x900:es:light 1440x900:id:light 1440x900:th:light 1440x900:lo:light 1280x800:de:dark; do
    W=${V%%:*}; R=${V#*:}; L=${R%%:*}; TH=${R#*:}
    A="a-$L-$TH-${W%%x*}"; B="lang=$L;theme=$TH;signin;wait=4"; C="$B;connect;wait=3"
    WIN=$W run "$A-signin" "lang=$L;theme=$TH;wait=2" 8
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-tree" "$B;wait=2" 14
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-nodes" "$B;click=#sessions-view .tree-title-btn;wait=1" 14
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-claude" "$C;open=claude;wait=5" 22
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-codex" "$C;open=codex;wait=4" 20
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-shell" "$C;open=shell;wait=3" 18
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-files" "$C;open=claude;wait=4;click=#conv-pick;wait=1" 22
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-nodemenu" "$C;click=#sessions-view .node-more;wait=1" 18
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-subdetail" "$C;click=#sessions-view .node-more;click=#sessions-view [data-action=sub-detail];wait=1" 18
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-palette" "$C;open=claude;wait=3;key=k;wait=1" 22
    DESK_FAKE=1 CENTRE_OVERRIDE=18803 WIN=$W run "$A-desksheet" "$C;open=claude;wait=4;desksheet;wait=1" 22
    DESK_FAKE=1 CENTRE_OVERRIDE=18803 WIN=$W run "$A-deskon" "$C;open=claude;wait=4;desk=auto;wait=3" 24
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-settings" "$B;view=settings;wait=2" 14
    CENTRE_OVERRIDE=18803 LOCAL_NODE=no_docker WIN=$W run "$A-sharer" "$B;view=settings;wait=3;scroll=s-sharer;wait=1" 18
    CENTRE_OVERRIDE=18803 LOCAL_NODE=docker_error:wsl WIN=$W run "$A-docker-err" "$B;view=settings;wait=3;scroll=s-sharer;wait=1" 18
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-nodehost" "$B;view=settings;wait=3;scroll=s-node-host;wait=1" 18
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-billing" "$B;view=settings;wait=3;scroll=s-billing;wait=1" 18
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-browse" "$B;view=browse;wait=3" 16
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-nodepage" "$B;view=browse;wait=3;click=#nodes .node-compact;wait=2" 20
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-closed-all" "$B;click=#sessions-view .sessions-close-all;wait=2" 16
    CENTRE_OVERRIDE=18767 WIN=$W run "$A-no-nodes" "$B;wait=2" 14
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-seatpicker" "$C;key=n;wait=1" 20
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-enc-ws" "$C;open=claude;wait=3;click=#conv-pick;wait=1" 22
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-security" "$B;view=settings;wait=2;click=#settings-nav [data-sec=security];wait=1" 16
    CENTRE_OVERRIDE=18803 WIN=$W run "$A-role-sharer" "$B;click=#role-switch [data-role=sharer];wait=3" 18
    CENTRE_OVERRIDE=18767 WIN=$W run "$A-role-onboard" "$B;click=#role-switch [data-role=sharer];wait=3" 18
    WIN=$W run "$A-cjk" "$C;open=shell;wait=3;type=echo 测试中文输入，没有空隙。ABC 你好\\n;wait=2;type=测试中文;wait=1" 22
  done
  for LS in docker_off not_deployed deploying error running removed docker_error:virt docker_error:license docker_error:disk; do
    N=$(echo $LS | tr ':' '-')
    CENTRE_OVERRIDE=18803 LOCAL_NODE=$LS WIN=1440x900 run "a-zh-light-1440-docker-$N" "lang=zh;theme=light;signin;wait=4;view=settings;wait=3;scroll=s-sharer;wait=1" 18
  done
  echo AUDIT-DONE
fi
kill $KRIS_PID 2>/dev/null || true
# 0.3.37: 「我的节点」 tree. Mac-size screenshots: tree with 2 nodes, 订阅详情, empty state, 设置 → 订阅与账单, 本机操作 on.
# their own centre: hidden nodes follow the account (prefs), other runs keep every node
python3 "$HERE/fake_centre.py" 18799 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-prefs.log 2>&1 &
PREFS_PID=$!; sleep 1
CENTRE_OVERRIDE=18799 WIN=1440x900 run zh-light-noderemove "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;check=remove-node;wait=1" 45
KEEP_DATA=1 DATA_AS=zh-light-noderemove CENTRE_OVERRIDE=18799 WIN=1440x900 run zh-light-noderemove-again "lang=zh;theme=light;signin;wait=4;check=removed-persist;check=add-back;wait=2" 24
python3 "$HERE/fake_centre.py" 18801 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-empty2.log 2>&1 &
EMPTY_PID=$!; sleep 1
CENTRE_OVERRIDE=18767 WIN=1240x820 run zh-light-no-nodes "lang=zh;theme=light;signin;wait=4;check=bar-state:none" 16
CENTRE_OVERRIDE=18767 WIN=1240x820 run en-dark-no-nodes "lang=en;theme=dark;signin;wait=4;check=bar-state:none" 16
CENTRE_OVERRIDE=18801 WIN=1440x900 run zh-light-empty "lang=zh;theme=light;signin;connect;wait=2;check=empty-tree;wait=1" 20
CENTRE_OVERRIDE=18801 WIN=1280x800 run zh-light-empty-1280 "lang=zh;theme=light;signin;connect;wait=2;check=empty-tree;wait=1" 20
kill $EMPTY_PID $PREFS_PID 2>/dev/null || true
WIN=1440x900 run zh-light-billing "lang=zh;theme=light;signin;wait=3;check=billing;wait=1" 18
WIN=1280x800 run zh-light-billing-1280 "lang=zh;theme=light;signin;wait=3;check=billing;wait=1" 18
DESK_FAKE=1 WIN=1440x900 run zh-light-deskon-1440 "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=auto;wait=5;check=desk-on" 30
DESK_FAKE=1 WIN=1280x800 run zh-light-deskon-1280 "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=auto;wait=5;check=desk-on" 30
# 0.3.36: node row opens its workspace from 全球节点列表; 全部关闭 closes nodes, conversations stay, reopen works.
WIN=1440x900 run zh-light-nav-node "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;check=nav-node;wait=1" 22
WIN=1440x900 run zh-light-close-all "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;open=shell;wait=2;check=close-all;wait=2" 40
# 0.3.36 (Mac): the second top-bar row is never covered by the terminal (1 node, 3 tabs; Mac sizes).
for W in 1024x700 1280x800 1440x900; do WIN=$W run "zh-light-barclear-$W" "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;open=codex;wait=2;open=shell;wait=3;check=bar-clear" 24; done
# 0.3.36: 本机操作 on a Claude tab at Mac window sizes, one node (Claude opened from the bar).
for W in 1024x700 1280x800 1440x900; do WIN=$W run "zh-light-desk1-$W" "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;check=desk-visible" 18; done
# 0.3.35: one node, no tab yet: row 2 = ＋ 新对话 only.
for L in zh en; do run "$L-light-onenode-zero" "lang=$L;theme=light;signin;connect;wait=3;check=topbar-zero" 14; done
# 0.3.32: the forum hand-off carries the app language unchanged (fake centre logs the body).
for L in vi fr th; do run "$L-light-forum" "lang=$L;theme=light;signin;wait=2;forum;wait=2" 10; grep -q "web-handoff body .*\"lang\": \"$L\"" $E/centre.log && echo "PASS $L-light-forum: handoff-lang" || echo "FAIL $L-light-forum: handoff-lang"; done
# 0.3.35: the system proxy points at a port nothing listens on (the proxy app is not running) and the
# node has no public SSH address (node channel). The FIRST click connects, direct, with an info line.
grep -q " channel.e2e.test" /etc/hosts || echo "127.0.0.1 channel.e2e.test" >> /etc/hosts
python3 "$HERE/fake_channel.py" 127.0.0.1 18791 $SSHD_PORT > $E/channel.log 2>&1 &
CHANNEL_PID=$!
FAKE_CHANNEL=ws://channel.e2e.test:18791/c python3 "$HERE/fake_centre.py" 18793 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-proxydown.log 2>&1 &
PD_PID=$!; sleep 1
DEAD_PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')
for L in zh en; do
  E2E_PROXY=http://127.0.0.1:$DEAD_PORT E2E_WS=1 E2E_EDGE=0 CENTRE_OVERRIDE=18793 run "$L-light-proxy-down" "lang=$L;theme=light;signin;wait=1;check=first-connect:15;check=proxy-note" 24
done
kill $CHANNEL_PID $PD_PID 2>/dev/null || true
# 0.3.39 「兼容模式」: the WebSocket upgrade is refused on the way (403, as a blocking proxy does):
# the session still opens over HTTPS streaming, shell and Claude tabs work, the hint shows.
NO_WS=1 python3 "$HERE/fake_channel.py" 127.0.0.1 18792 $SSHD_PORT > $E/channel-nows.log 2>&1 &
NW_CH=$!
FAKE_CHANNEL=ws://channel.e2e.test:18792/c python3 "$HERE/fake_centre.py" 18794 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-nows.log 2>&1 &
NW_PID=$!; sleep 1
for L in zh en; do
  E2E_WS=1 E2E_EDGE=0 CENTRE_OVERRIDE=18794 run "$L-light-ws-blocked" "lang=$L;theme=light;signin;wait=1;check=first-connect:25;check=tab-time:shell:25;check=tab-time:claude:30;check=compat-hint" 90
done
E2E_WS=1 E2E_EDGE=0 CENTRE_OVERRIDE=18794 run zh-light-https-drop "lang=zh;theme=light;signin;wait=1;check=first-connect:25;open=claude;wait=3;check=sync-reattach:links;wait=1" 50
grep -q "stream open" $E/channel-nows.log && echo "PASS ws-blocked: https stream used" || echo "FAIL ws-blocked: https stream used"
kill $NW_CH $NW_PID 2>/dev/null || true
# 0.3.25 cold first connect: a new computer (no ~/.ssh). The workspace says needs_ssh_key until the
# node's next report (60 s); the key works right after the register 200: ready within 10 s.
# lag: the key works only 3 s after the 200 (SSH retried every 2 s). Then pending registrations (COLD_PENDING=2: the background one and the first click): 「正在准备，稍等…」 and a quiet retry, no error.
COLD_KEYS=/home/$U/.ssh/authorized_keys
for CV in cold:0:18769 pending:2:18771 lag:0:18773; do CN=${CV%%:*}; CP=${CV#*:}; CPORT=${CP#*:}; CP=${CP%%:*}
  COLD_AUTH_KEYS=$COLD_KEYS COLD_PENDING=$CP COLD_AUTH_DELAY=$([ $CN = lag ] && echo 3 || echo 0) COLD_REPORT_S=60 python3 "$HERE/fake_centre.py" $CPORT $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS cold > $E/centre-$CN.log 2>&1 &
  CPID=$!; sleep 0.5; rm -rf $E/home-$CN; mkdir -p $E/home-$CN
  HOME_OVERRIDE=$E/home-$CN CENTRE_OVERRIDE=$CPORT run "zh-light-$CN-connect" "lang=zh;theme=light;signin;wait=1;check=cold:$([ $CN = pending ] && echo 40 || echo 10)" $([ $CN = pending ] && echo 50 || echo 35)
  kill $CPID 2>/dev/null || true; cp $COLD_KEYS.e2e-base $COLD_KEYS 2>/dev/null || true
done
HOME_OVERRIDE=; CENTRE_OVERRIDE=
CENTRE_OVERRIDE=18767
run zh-light-empty-guide "lang=zh;theme=light;signin;wait=2;check=guide-empty;check=free-line;check=no-english" 12
run en-dark-empty-guide "lang=en;theme=dark;signin;wait=2;check=guide-empty;check=free-line" 12
# 0.3.43 installed-clients telemetry: version/platform once a day; install_id only while diagnostics are on.
run zh-light-ping-on "lang=zh;theme=light;signin;wait=5" 10
mkdir -p $E/data-zh-light-ping-off/com.openwises.desktop && echo '{"enabled":false}' > $E/data-zh-light-ping-off/com.openwises.desktop/diagnostics.json
KEEP_DATA=1 run zh-light-ping-off "lang=zh;theme=light;signin;wait=5" 10
if [ -z "${ONLY:-}" ] || case " $ONLY " in *" zh-light-ping-on "*) true;; *) false;; esac; then
grep -aq "clients-ping 204 id=true" $E/app-zh-light-ping-on.log && echo "PASS telemetry: ping with install_id (diagnostics on)" || { echo "FAIL telemetry on: $(grep -a clients-ping $E/app-zh-light-ping-on.log | tail -1)"; FAIL=1; }
grep -aq "clients-ping 204 id=false" $E/app-zh-light-ping-off.log && [ ! -e $E/data-zh-light-ping-off/com.openwises.desktop/install_id ] && echo "PASS telemetry: no install_id with diagnostics off" || { echo "FAIL telemetry off: $(grep -a clients-ping $E/app-zh-light-ping-off.log | tail -1)"; FAIL=1; }
fi
# 0.3.43 (Screen Recording lost after an update): an older OpenWises Desktop.app next to this one
# gets one line + Show in Finder + ?; a renamed bundle says how to fix it.
CP=$E/copies; rm -rf $CP; mkdir -p "$CP/Applications/OpenWises Desktop.app/Contents" "$CP/Applications/OpenWises Desktop 2.app/Contents" "$CP/Applications/Other.app/Contents" "$CP/renamed/OpenWises Desktop 2.app/Contents"
pl() { printf '<?xml version="1.0"?><plist><dict><key>CFBundleIdentifier</key><string>%s</string><key>CFBundleShortVersionString</key><string>%s</string></dict></plist>\n' "$2" "$3" > "$1/Contents/Info.plist"; }
pl "$CP/Applications/OpenWises Desktop.app" com.openwises.desktop 0.3.43
pl "$CP/Applications/OpenWises Desktop 2.app" com.openwises.desktop 0.3.40
pl "$CP/Applications/Other.app" com.example.other 0.1.0
pl "$CP/renamed/OpenWises Desktop 2.app" com.openwises.desktop 0.3.43
for L in zh en vi; do FAKE_COPIES="$CP/Applications" FAKE_BUNDLE="$CP/Applications/OpenWises Desktop.app" run "$L-light-old-copy" "lang=$L;theme=light;wait=2;check=old-copy;wait=1" 10; done
FAKE_COPIES="$CP/none" FAKE_BUNDLE="$CP/renamed/OpenWises Desktop 2.app" run zh-light-bad-name "lang=zh;theme=light;wait=2;check=bad-name;wait=1" 10
FAKE_COPIES="$CP/none" FAKE_BUNDLE="$CP/Applications/OpenWises Desktop.app" run zh-light-copy-clean "lang=zh;theme=light;wait=2;check=copy-clean;wait=1" 10
CENTRE_OVERRIDE=
run zh-light-claude  "lang=zh;theme=light;signin;connect;model=glm-4.6;open=claude;wait=2;type=帮我看看 website 目录\n" 18
run en-dark-codex    "lang=en;theme=dark;signin;connect;model=qwen3-coder;open=codex;wait=3" 18
run zh-dark-browse   "lang=zh;theme=dark;signin;view=browse;wait=2;check=node-region:AS;check=node-cards" 12
run en-light-browse  "lang=en;theme=light;signin;view=browse" 10
run en-light-drawer-workspace "lang=en;theme=light;signin;connect;drawer=open" 14
# 「项目」: a local folder (with a .gitignore) becomes the project; 「打开 Claude」 starts in its cloud copy.
P=$E/my-project; mkdir -p $P/src $P/node_modules/x $P/logs
printf 'console.log(1)\n' > $P/src/index.js; printf 'x' > $P/node_modules/x/a.js; printf 'l' > $P/logs/a.log; printf 'logs/\n' > $P/.gitignore
PICK=$P
# 0.3.40 hotfix: a large existing folder in local-only mode opened in a new Claude tab.
BL=$E/big-local; rm -rf $BL; mkdir -p $BL/.git/objects; for d in $(seq 1 60); do mkdir -p $BL/src$d; for f in $(seq 1 100); do echo "f $d $f" > $BL/src$d/f$f.txt; done; done
HF=/home/alice-e2e; rm -rf $HF; mkdir -p $HF/Documents; for f in $(seq 1 50); do echo x > $HF/Documents/f$f.txt; done
# 0.3.41: a home folder is refused when opened (zh-light-home-pick); it never reaches a tab.
PICK=$HF run zh-light-home-pick "lang=zh;theme=light;signin;connect;wait=3;check=home-pick;wait=1" 30
WIN=1440x900 run vi-light-drawer "lang=vi;theme=light;signin;connect;project;wait=6;open=claude;wait=3;drawer=open;wait=4;check=folder-panel" 28
WIN=1440x900 run en-light-drawer "lang=en;theme=light;signin;connect;project;wait=6;open=claude;wait=3;drawer=open;wait=4" 28
# 0.3.44 P0: a local folder chosen in the folder panel syncs by itself; its files list; Claude there sees them.
PP=/root/panel-proj; rm -rf $PP; mkdir -p $PP/src; echo hello > $PP/panel-hello.txt; echo x > $PP/src/a.txt
for L in zh en; do rm -rf $WS/panel-proj; PICK=$PP WIN=1440x900 run "$L-light-panel-local" "lang=$L;theme=light;signin;connect;wait=3;open=claude;wait=3;check=panel-local;open=claude;wait=4;check=panel-claude;wait=1" 70
  ls $WS/.ow-live/*/panel-proj/panel-hello.txt >/dev/null 2>&1 && [ ! -e $WS/panel-proj ] && echo "PASS $L panel folder: the files are in the private node copy (no cloud folder)" || { echo "FAIL $L panel folder: not in the node copy"; FAIL=1; }; rm -rf $WS/.ow-live; done
# 0.3.45: local-first folders. The node copy is private (0700 at every level), an edit on the
# node reaches this computer, closing the conversation deletes the node copy (no trash), local files stay.
LF=/root/lf-proj; rm -rf $LF $WS/.ow-live /tmp/ow-live-perm.txt; mkdir -p $LF/src; echo hello > $LF/lf-hello.txt; echo keep > $LF/src/keep.txt
TB=$(ls /home/$U/.openwises-trash 2>/dev/null | wc -l)
# 0.3.47 (node 1.0.29): one workspace per account per node, bind-mounted on every seat's ~/workspace
# (root-owned, setgid 2770); the node still reports ~/workspace. Seat A and seat B of one account on one node:
# the folder added on A is used from B with the same node copy (0 files uploaded again), and Codex and Claude
# both start in it. Here both seats are one test user, so ~/workspace itself is the account directory.
getent group owa_e2e >/dev/null || groupadd owa_e2e; usermod -aG owa_e2e $U
rm -rf $WS.keep; mv $WS $WS.keep; mkdir $WS; chown root:owa_e2e $WS; chmod 2770 $WS
rm -f /home/$U/claude-cwd.txt /tmp/ow-sw-*; rm -rf /home/$U/.codex/sessions
FAKE_TWO_SEATS=same FAKE_SEAT2_SAME_WS=1 python3 "$HERE/fake_centre.py" 18791 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-shared.log 2>&1 &
SHC=$!; sleep 1
CENTRE_OVERRIDE=18791 PICK=$LF WIN=1440x900 run zh-light-shared-ws "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;check=lf-add;openin=shell;wait=10;type=pwd -P > /tmp/ow-sw-pwdA && stat -c %i lf-hello.txt > /tmp/ow-sw-inoA && stat -c %a .. ../.. > /tmp/ow-sw-mode\n;wait=3;newchat=sco_2222222222222222222222222222222a;wait=8;check=shared-ws;openin=shell;wait=10;type=pwd -P > /tmp/ow-sw-pwdB && stat -c %i lf-hello.txt > /tmp/ow-sw-inoB\n;wait=3;openin=codex;wait=6;seat=sco_0123456789abcdef0123456789abcdef;wait=2;openin=claude;wait=6;dump=8" 170
PA=$(cat /tmp/ow-sw-pwdA 2>/dev/null || true); CX=$(cat /home/$U/.codex/sessions/*/*/*/rollout-e2e-*.jsonl 2>/dev/null | grep -o '"cwd":"[^"]*"' | tail -1 | cut -d'"' -f4 || true); CL=$(tail -1 /home/$U/claude-cwd.txt 2>/dev/null || true)
echo "$PA" | grep -q "^$WS/\.ow-live/[0-9a-f-]*/lf-proj$" && [ "$PA" = "$(cat /tmp/ow-sw-pwdB 2>/dev/null)" ] && [ -s /tmp/ow-sw-inoA ] && [ "$(cat /tmp/ow-sw-inoA)" = "$(cat /tmp/ow-sw-inoB 2>/dev/null)" ] && [ "$(ls -A $WS/.ow-live 2>/dev/null | wc -l)" = 1 ] && grep -q "ui: CHECK shared-ws PASS" $E/app-zh-light-shared-ws.log && echo "PASS shared workspace: two seats of one account on one node use ONE synced folder (same node copy, 0 files uploaded again)" || { echo "FAIL shared workspace: pwd $PA / $(cat /tmp/ow-sw-pwdB 2>/dev/null), ino $(cat /tmp/ow-sw-inoA 2>/dev/null)/$(cat /tmp/ow-sw-inoB 2>/dev/null), copies $(ls -A $WS/.ow-live 2>/dev/null | wc -l), $(grep -ao 'shared-ws {[^}]*}' $E/app-zh-light-shared-ws.log | tail -1)"; FAIL=1; }
echo "$PA" | grep -q "/\.ow-live/.*/lf-proj$" && [ "$CX" = "$PA" ] && [ "$CL" = "$PA" ] && echo "PASS shared workspace: Codex (seat B) and Claude (seat A) start in the same root" || { echo "FAIL shared workspace: roots codex=$CX claude=$CL want=$PA"; FAIL=1; }
[ "$(tr '\n' ' ' < /tmp/ow-sw-mode 2>/dev/null)" = "2770 2770 " ] && echo "PASS shared workspace: .ow-live copies are group-shared 2770 inside the account workspace" || { echo "FAIL shared workspace: modes $(tr '\n' ' ' < /tmp/ow-sw-mode 2>/dev/null)"; FAIL=1; }
kill $SHC 2>/dev/null; rm -rf $WS; mv $WS.keep $WS
# Migration: a folder synced to the seat's own ~/workspace before the node upgrade; the node (1.0.29) turns
# ~/workspace into the account workspace (files merged in, same path); Desktop keys the saved folder by
# node + account: same ID, same files on the node (inode), nothing uploaded again.
MP=/root/mig-proj; rm -rf $MP $WS/mig-proj; mkdir -p $MP/src; echo one > $MP/a.txt; echo two > $MP/src/b.txt
python3 "$HERE/fake_centre.py" 18792 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-migrate.log 2>&1 &
MGC=$!; sleep 1
CENTRE_OVERRIDE=18792 PICK=$MP DATA_AS=shmig WIN=1240x820 run zh-light-shared-before "lang=zh;theme=light;signin;connect;wait=3;check=mig-add;wait=1" 70
I1=$(stat -c %i $WS/mig-proj/a.txt 2>/dev/null || true)
rm -rf $WS.keep; mv $WS $WS.keep; mkdir $WS; chown root:owa_e2e $WS; chmod 2770 $WS; mv $WS.keep/mig-proj $WS/ 2>/dev/null || true; chgrp -R owa_e2e $WS/mig-proj 2>/dev/null || true
CENTRE_OVERRIDE=18792 KEEP_DATA=1 DATA_AS=shmig WIN=1240x820 run zh-light-shared-migrate "lang=zh;theme=light;signin;connect;wait=5;check=shared-migrated;wait=1" 70
[ -n "$I1" ] && [ "$I1" = "$(stat -c %i $WS/mig-proj/a.txt 2>/dev/null)" ] && [ "$(ls -A $WS/mig-proj | tr '\n' ' ')" = "a.txt src " ] && grep -q "ui: CHECK shared-migrated PASS" $E/app-zh-light-shared-migrate.log && echo "PASS shared workspace migration: the per-seat folder follows the node upgrade (same ID, 0 files uploaded again)" || { echo "FAIL shared workspace migration: ino $I1/$(stat -c %i $WS/mig-proj/a.txt 2>/dev/null), $(ls -A $WS/mig-proj 2>&1 | tr '\n' ' '), $(grep -ao 'shared-migrated {[^}]*}' $E/app-zh-light-shared-migrate.log | tail -1)"; FAIL=1; }
kill $MGC 2>/dev/null; rm -rf $WS; mv $WS.keep $WS
# 0.3.48 P0: a Claude conversation in a big local-first folder, started BEFORE the node switched
# ~/workspace to the account workspace (1.0.29); after the switch and the (node, account) rekey, clicking it in
# the sidebar opens it at once while the new node copy is still uploading, and 本机操作 is offered.
RB=/root/ro/lf-big; rm -rf /root/ro; mkdir -p $RB; i=0; while [ $i -lt 60 ]; do mkdir -p $RB/d$i; j=0; while [ $j -lt 100 ]; do echo "r $i $j" > $RB/d$i/f$j.txt; j=$((j+1)); done; i=$((i+1)); done
rm -rf $WS/.ow-live; touch /home/$U/claude-sid-on
python3 "$HERE/fake_centre.py" 18793 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-reopen.log 2>&1 &
ROC=$!; sleep 1
CENTRE_OVERRIDE=18793 PICK=$RB DATA_AS=reopenold WIN=1440x900 run zh-light-reopen-before "lang=zh;theme=light;signin;connect;wait=3;project=nosync;wait=3;open=claude;wait=15;sessions=show;wait=2" 70
rm -rf $WS.keep; mv $WS $WS.keep; mkdir $WS; chown root:owa_e2e $WS; chmod 2770 $WS; (cd $WS.keep && for x in * .[!.]*; do [ -e "$x" ] && mv "$x" $WS/; done; true); chgrp -R owa_e2e $WS 2>/dev/null || true
CENTRE_OVERRIDE=18793 KEEP_DATA=1 DATA_AS=reopenold WIN=1440x900 run zh-light-reopen-old "lang=zh;theme=light;signin;connect;wait=2;sessions=show;wait=1;check=reopen-old;wait=2" 60
grep -q "ui: CHECK reopen-old PASS" $E/app-zh-light-reopen-old.log && echo "PASS reopen after node 1.0.29: the earlier conversation in a big local-first folder opens from the sidebar while files upload; 本机操作 offered" || { echo "FAIL reopen after node 1.0.29: $(grep -ao 'reopen-old {.*}' $E/app-zh-light-reopen-old.log | tail -1 | cut -c1-500)"; FAIL=1; }
kill $ROC 2>/dev/null; rm -rf $WS; mv $WS.keep $WS; rm -f /home/$U/claude-sid-on
# 0.3.46 (a 6,634-file folder): the agent starts while files arrive, ONE progress line, the count moves.
LB=/root/lf-big; rm -rf $LB; mkdir -p $LB; i=0; while [ $i -lt 48 ]; do mkdir -p $LB/d$i; j=0; while [ $j -lt 100 ]; do echo "f $i $j" > $LB/d$i/f$j.txt; j=$((j+1)); done; i=$((i+1)); done
PICK=$LB WIN=1440x900 run zh-light-lf-big "lang=zh;theme=light;signin;connect;wait=3;check=lf-big;wait=1" 90
grep -q "ui: CHECK lf-big PASS" $E/app-zh-light-lf-big.log && echo "PASS big local-first folder: the agent starts while files arrive, one progress line, the count moves" || { echo "FAIL big local-first folder: $(grep -ao 'lf-big {.*}' $E/app-zh-light-lf-big.log | tail -1 | cut -c1-300)"; FAIL=1; }
rm -rf $WS/.ow-live
# 0.3.46 P0: a folder picked inside a running conversation joins it: same tab, same session,
# no restart, history kept, and the agent reads a file in the new folder.
rm -f /home/$U/claude-adddir.txt; touch /home/$U/claude-sid-on; PICK=$LF DATA_AS=pickconv WIN=1440x900 run zh-light-pick-in-conv "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;type=history-before-pick\n;wait=2;check=pick-in-conv;check=pick-joined-ui;dump=30;wait=1" 120
grep -q "ui: CHECK pick-in-conv PASS" $E/app-zh-light-pick-in-conv.log && grep -q '/\.ow-live/.*/lf-proj$' /home/$U/claude-adddir.txt 2>/dev/null && echo "PASS pick in a conversation: the folder joined the same conversation (no new one), the agent read its file" || { echo "FAIL pick in a conversation: $(grep -a 'pick-in-conv' $E/app-zh-light-pick-in-conv.log | tail -2 | tr '\n' ' ' | cut -c1-300)"; FAIL=1; }
# 0.3.47: the joined folder is highlighted in the panel and named on the chip, also after a restart.
grep -q "ui: CHECK pick-joined-ui PASS" $E/app-zh-light-pick-in-conv.log && echo "PASS pick in a conversation: the panel highlights the joined folder and the chip names it" || { echo "FAIL pick in a conversation: panel/chip: $(grep -ao 'pick-joined-ui {[^}]*}' $E/app-zh-light-pick-in-conv.log | tail -1)"; FAIL=1; }
KEEP_DATA=1 DATA_AS=pickconv WIN=1440x900 run zh-light-pick-in-conv-restart "lang=zh;theme=light;signin;connect;wait=10;check=pick-joined-ui;wait=1" 60
grep -q "ui: CHECK pick-joined-ui PASS" $E/app-zh-light-pick-in-conv-restart.log && echo "PASS pick in a conversation: after a restart the conversation still shows the joined folder" || { echo "FAIL pick in a conversation: after restart: $(grep -ao 'pick-joined-ui {[^}]*}' $E/app-zh-light-pick-in-conv-restart.log | tail -1)"; FAIL=1; }
rm -f /home/$U/claude-sid-on
# 0.3.57: folders are per conversation (a new one starts without the folder another joined);
# the row menu and the inline rename survive sidebar re-renders.
touch /home/$U/claude-sid-on; rm -f /home/$U/claude-adddir.txt; rm -rf $WS/.ow-live; PICK=$LF DATA_AS=perconv WIN=1440x900 run zh-light-per-conv "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;type=history-before-pick\n;wait=2;check=pick-in-conv;wait=1;newchat;wait=4;check=per-conv-folders;check=drop-pdf;check=hot-folder-remove;sessions=show;wait=1;check=menu-survives-render;check=sidebar-in-bounds;wait=1" 120
grep -q "ui: CHECK per-conv-folders PASS" $E/app-zh-light-per-conv.log && echo "PASS per-conversation folders: a new conversation starts without the folder another one joined" || { echo "FAIL per-conversation folders: $(grep -ao 'per-conv-folders {.*' $E/app-zh-light-per-conv.log | tail -1 | cut -c1-300)"; FAIL=1; }
grep -q "ui: CHECK hot-folder-remove PASS" $E/app-zh-light-per-conv.log && echo "PASS folder removed from a running conversation: same session, no reopen, history kept, other conversation untouched" || { echo "FAIL hot folder remove: $(grep -ao 'hot-folder-remove {[^}]*}' $E/app-zh-light-per-conv.log | tail -1)"; FAIL=1; }
grep -q "ui: CHECK drop-pdf PASS" $E/app-zh-light-per-conv.log && [ "$(find $WS -name 'e2e drop.pdf' -size +4M 2>/dev/null | head -1)" != "" ] && echo "PASS dropping a 5 MB PDF on a running Claude tab uploads it and types its path; the tab lives on" || { echo "FAIL drop pdf: $(grep -ao 'drop-pdf {[^}]*}' $E/app-zh-light-per-conv.log | tail -1)"; FAIL=1; }
grep -q "ui: CHECK sidebar-in-bounds PASS" $E/app-zh-light-per-conv.log && echo "PASS sidebar: nothing starts left of the sidebar, also after a long label scrolls into view" || { echo "FAIL sidebar shifted: $(grep -ao 'sidebar-in-bounds {.*' $E/app-zh-light-per-conv.log | tail -1 | cut -c1-300)"; FAIL=1; }
grep -q "ui: CHECK menu-survives-render PASS" $E/app-zh-light-per-conv.log && echo "PASS row menu and rename stay open while the sidebar re-renders" || { echo "FAIL row menu/rename: $(grep -ao 'menu-survives-render {[^}]*}' $E/app-zh-light-per-conv.log | tail -1)"; FAIL=1; }
rm -f /home/$U/claude-sid-on
rm -rf $WS/.ow-live
PICK=$LF WIN=1440x900 run zh-light-local-first "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=lf-add;openin=shell;wait=10;type=stat -c %a . .. ../.. > /tmp/ow-live-perm.txt && echo from-node > node-edit.txt && stat -c %i lf-hello.txt > /tmp/ow-ino1\n;wait=3;check=lf-back;check=lf-end;openin=shell;wait=12;type=pwd > /tmp/ow-pwd2 && stat -c %i lf-hello.txt > /tmp/ow-ino2\n;wait=3;dump=8;check=lf-reuse;wait=2" 150
[ "$(cat $LF/node-edit.txt 2>/dev/null)" = from-node ] && echo "PASS local-first: the edit made on the node is on this computer" || { echo "FAIL local-first: node edit not local ($(ls $LF | tr '\n' ' '))"; FAIL=1; }
[ "$(tr '\n' ' ' < /tmp/ow-live-perm.txt 2>/dev/null)" = "700 700 700 " ] && echo "PASS local-first: the node copy is private (0700 folder, id and .ow-live)" || { echo "FAIL local-first: node copy modes: $(tr '\n' ' ' < /tmp/ow-live-perm.txt 2>/dev/null)"; FAIL=1; }
[ -n "$(ls -A $WS/.ow-live 2>/dev/null)" ] && [ ! -e $WS/lf-proj ] && [ "$(ls /home/$U/.openwises-trash 2>/dev/null | wc -l)" = "$TB" ] && [ -s /tmp/ow-ino1 ] && [ "$(cat /tmp/ow-ino1)" = "$(cat /tmp/ow-ino2 2>/dev/null)" ] && grep -q "/.ow-live/.*/lf-proj$" /tmp/ow-pwd2 && grep -q "ui: CHECK lf-reuse PASS" $E/app-zh-light-local-first.log && echo "PASS local-first: closing the conversation keeps the node copy; the next conversation reuses it (0 files uploaded, no cloud folder, no trash)" || { echo "FAIL local-first: node copy not reused: $(ls -A $WS/.ow-live 2>/dev/null | wc -l) copies, ino $(cat /tmp/ow-ino1 2>/dev/null)/$(cat /tmp/ow-ino2 2>/dev/null), $(grep -ao 'lf-reuse {[^}]*}' $E/app-zh-light-local-first.log | tail -1)"; FAIL=1; }
rm -rf $WS/.ow-live /tmp/ow-ino1 /tmp/ow-ino2 /tmp/ow-pwd2
[ "$(cat $LF/lf-hello.txt 2>/dev/null)" = hello ] && [ "$(cat $LF/src/keep.txt 2>/dev/null)" = keep ] && echo "PASS local-first: the local files are untouched" || { echo "FAIL local-first: local files changed: $(ls -R $LF | tr '\n' ' ')"; FAIL=1; }
# Quit (or a dropped connection) with a node copy in use: whatever the exit could not delete is deleted on the next connect.
# 0.3.51: 最近删除 in a local-first folder: it opens and stays open while sync re-renders the panel;
# 撤销 always restores into the LOCAL folder (live copy present, copy purged, name taken -> suffix).
RT() { grep -q "ui: CHECK trash-undo\(-purged\)\? PASS" $E/app-$1.log; }
rm -rf $WS/.ow-live $WS/.openwises-trash /home/$U/.openwises-trash; rm -f "$LF/lf-hello (1).txt"; echo hello > $LF/lf-hello.txt
PICK=$LF DATA_AS=trashlive WIN=1440x900 run zh-light-trash-live "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=lf-add;wait=2;check=trash-del;wait=5;check=trash-undo;wait=8" 100
RT zh-light-trash-live && [ "$(cat $LF/lf-hello.txt 2>/dev/null)" = hello ] && echo "PASS trash restore (live copy): 最近删除 stays open while syncing; 撤销 puts the file back in the local folder" || { echo "FAIL trash restore (live copy): local=$(cat $LF/lf-hello.txt 2>/dev/null || echo missing) $(grep -ao 'trash-undo {[^}]*}' $E/app-zh-light-trash-live.log | tail -1)"; FAIL=1; }
rm -rf $WS/.ow-live; echo hello > $LF/lf-hello.txt
# The same list also holds what 清理重复文件 moved to the node's cleanup trash (node 1.0.30; fake centre trash).
HYG=$E/hyg-trash; rm -rf $HYG; mkdir -p $HYG; rm -f $LF/dup.txt
FAKE_HYG_TRASH=$HYG python3 "$HERE/fake_centre.py" 18794 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-hyg.log 2>&1 &
HYC=$!; sleep 1
CENTRE_OVERRIDE=18794 PICK=$LF DATA_AS=trashpurged WIN=1440x900 run zh-light-trash-del "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=lf-add;wait=2;check=trash-del;wait=8" 70
G1=$([ -e $LF/lf-hello.txt ] && echo present || echo gone)
FID=$(grep -ao '"id":"[0-9a-f-]\{36\}"' $OUT/app-zh-light-trash-del.log | head -1 | cut -d'"' -f4)
mkdir -p $HYG/hyg1 && echo dup > $HYG/hyg1/f && printf '{"path":".ow-live/%s/lf-proj/dup.txt","size":4,"deleted_at":%s,"expires_at":%s}' "$FID" "$(date +%s)" "$(( $(date +%s) + 30*86400 ))" > $HYG/hyg1/meta.json
CENTRE_OVERRIDE=18794 KEEP_DATA=1 DATA_AS=trashpurged WIN=1440x900 run zh-light-trash-purged "lang=zh;theme=light;signin;connect;wait=6;check=trash-undo-purged;wait=4" 130
RT zh-light-trash-purged && [ "$G1" = gone ] && [ "$(cat $LF/lf-hello.txt 2>/dev/null)" = hello ] && [ "$(cat $LF/dup.txt 2>/dev/null)" = dup ] && [ ! -e $WS/.ow-live/$FID/lf-proj/dup.txt ] && echo "PASS trash restore (copy purged): one 最近删除 (deleted file + cleanup item); 撤销 puts both back in the local folder without a node copy" || { echo "FAIL trash restore (copy purged): node=$(ls -A $WS/.ow-live/$FID/lf-proj 2>/dev/null | tr '\n' ' ') $(grep -ao 'cleanup item restored {[^}]*}' $E/app-zh-light-trash-purged.log | tail -1) fid=$FID after delete=$G1 local=$(cat $LF/lf-hello.txt 2>/dev/null || echo missing) dup=$(cat $LF/dup.txt 2>/dev/null || echo missing) $(grep -ao 'trash-undo {[^}]*}' $E/app-zh-light-trash-purged.log | tail -1)"; FAIL=1; }
kill $HYC 2>/dev/null; rm -f $LF/dup.txt
rm -rf $WS/.ow-live; echo hello > $LF/lf-hello.txt
PICK=$LF DATA_AS=trashclash WIN=1440x900 run zh-light-trash-del2 "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=lf-add;wait=2;check=trash-del;wait=8" 70
echo other > $LF/lf-hello.txt
KEEP_DATA=1 DATA_AS=trashclash WIN=1440x900 run zh-light-trash-clash "lang=zh;theme=light;signin;connect;wait=6;check=trash-undo;wait=4" 70
RT zh-light-trash-clash && [ "$(cat $LF/lf-hello.txt 2>/dev/null)" = other ] && [ "$(cat "$LF/lf-hello (1).txt" 2>/dev/null)" = hello ] && echo "PASS trash restore (name taken): the restored file gets a suffix, the newer file stays" || { echo "FAIL trash restore (name taken): $(ls $LF | tr '\n' ' ') $(grep -ao 'trash-undo {[^}]*}' $E/app-zh-light-trash-clash.log | tail -1)"; FAIL=1; }
rm -rf $WS/.ow-live; rm -f "$LF/lf-hello (1).txt"; echo hello > $LF/lf-hello.txt
rm -rf $WS/.ow-live; PICK=$LF WIN=1440x900 run zh-light-lf-quit "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=lf-add;wait=2" 70
N1=$(ls -A $WS/.ow-live 2>/dev/null | wc -l); ID=$(grep -ao '"id":"[0-9a-f-]*"' $OUT/app-zh-light-lf-quit.log | head -1 | cut -d'"' -f4); [ -n "$ID" ] && mkdir -p $WS/.ow-live/$ID/lf-proj && echo stale > $WS/.ow-live/$ID/lf-proj/stale.txt; chown -R $U:$U $WS/.ow-live 2>/dev/null || true
KEEP_DATA=1 DATA_AS=zh-light-lf-quit run zh-light-lf-quit-restart "lang=zh;theme=light;signin;connect;wait=10" 24
[ -n "$ID" ] && [ ! -e $WS/.ow-live/$ID/lf-proj/stale.txt ] && [ "$(cat $LF/lf-hello.txt)" = hello ] && [ ! -e $LF/stale.txt ] && echo "PASS local-first: a copy left by a quit is deleted on the next connect, the reopened conversation gets a fresh one (exit purge left $N1)" || { echo "FAIL local-first: copy after reconnect: $(ls -A $WS/.ow-live/ 2>/dev/null | tr '\n' ' ') id=$ID"; FAIL=1; }
# 0.3.64 (Kris: spinning beach ball on close/quit): with a live folder syncing and 3 open conversations, closing the
# window ends the app within 2 s (the teardown runs off the main thread, bounded).
rm -rf $WS/.ow-live; QUIT_TIMING=1 PICK=$LF WIN=1440x900 run zh-light-quit-fast "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=lf-add;wait=2;open=claude;wait=3;open=claude;wait=3;closewin;wait=30" 60
QMS=$(cat $E/quit-zh-light-quit-fast.ms 2>/dev/null || true)
[ -n "$QMS" ] && [ "$QMS" -le 2000 ] && grep -aq "CHECK lf-add PASS" $E/app-zh-light-quit-fast.log && echo "PASS quit: closing the window with a live folder and 3 conversations ended the app in $QMS ms ($(grep -ao 'quit: teardown done in [0-9]* ms' $E/app-zh-light-quit-fast.log | head -1))" || { echo "FAIL quit: [${QMS:-app still running}] ms; $(grep -ao 'quit: teardown done in [0-9]* ms\|CHECK lf-add [A-Z]*' $E/app-zh-light-quit-fast.log | tr '\n' ' ')"; FAIL=1; }
for L in zh en vi th de; do rm -rf $WS/.ow-live; PICK=$LF WIN=1440x900 run "$L-light-local-first-panel" "lang=$L;theme=light;signin;connect;wait=3;open=claude;wait=3;check=lf-add;drawer=open;wait=2" 60; done; rm -rf $WS/.ow-live
PICK=$BL run zh-light-local-autosync "lang=zh;theme=light;signin;connect;wait=3;project=nosync;wait=3;open=claude;check=local-autosync;wait=1" 150
run zh-light-project "lang=zh;theme=light;signin;connect;project;wait=6;open=claude;wait=4;check=claude-open;scroll=terms" 26
run en-dark-project  "lang=en;theme=dark;signin;connect;project;check=sync-done;agent=codex;pick=codex/gpt-6.1-terra;wait=3;open=codex;wait=5;pick=codex/gpt-6.1-sol;wait=5;scroll=terms" 50
run en-light-project-settings "lang=en;theme=light;signin;connect;project;wait=5;drawer=open" 18
# 0.3.38: 加密 always visible; on -> recovery code -> 🔒 on the chip -> 设置 › 安全与加密.
run zh-light-enc "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;check=enc-ws;project;wait=6;check=enc-tip;open=claude;wait=3;check=enc-folder;wait=1" 58
# 0.3.65 recovery code: computer A turns encryption on (code shown, a wrong group refused, the right one
# turns it on) -> the wrapped key is kept with the cloud copy; a fresh profile (computer B, empty folder of the same
# name) is locked until 输入恢复码 (wrong code refused), then the sealed file arrives decrypted. Then an encrypted
# folder without a code (made before 0.3.65) asks once and saves a new one.
RCA=$E/rc-a/rc-proj; RCB=$E/rc-b/rc-proj; rm -rf $E/rc-a $E/rc-b $WS/rc-proj; mkdir -p $RCA $RCB; printf 'PRIVATE-E2E-BODY\n' > $RCA/secret.pem; printf 'plain notes\n' > $RCA/notes.txt
PICK=$RCA run zh-light-rc-enable "lang=zh;theme=light;signin;connect;project;wait=6;open=claude;wait=3;check=enc-folder;wait=8" 110
RCCODE=$(grep -ao 'e2e-rc-code OWR[-A-Z0-9]*' $E/app-zh-light-rc-enable.log | tail -1 | cut -d' ' -f2)
RCBLOB=$WS/rc-proj/.openwises-recovery.json
[ -n "$RCCODE" ] && [ -s $RCBLOB ] && grep -q '"kdf":"argon2id"' $RCBLOB && ! grep -q "$(echo $RCCODE | cut -d- -f2-5)" $RCBLOB && head -c 7 $WS/rc-proj/secret.pem | grep -q OWENC1 && [ ! -e $RCA/.openwises-recovery.json ] && echo "PASS recovery code: wrapped key (argon2id) kept with the cloud copy, code not in it, .pem sealed, nothing synced down" || { echo "FAIL recovery code enable: code=${RCCODE:+set} blob=$(head -c 60 $RCBLOB 2>/dev/null) pem=$(head -c 7 $WS/rc-proj/secret.pem 2>/dev/null)"; FAIL=1; }
PICK=$RCB run zh-light-rc-restore "lang=zh;theme=light;signin;connect;project;wait=8;check=rc-restore:$RCCODE;wait=4" 200
grep -q "ui: CHECK rc-restore:.* PASS" $E/app-zh-light-rc-restore.log && [ "$(cat $RCB/secret.pem 2>/dev/null)" = PRIVATE-E2E-BODY ] && [ "$(cat $RCB/notes.txt 2>/dev/null)" = "plain notes" ] && head -c 7 $WS/rc-proj/secret.pem | grep -q OWENC1 && echo "PASS recovery code on a fresh profile: locked, wrong code refused, right code restores the key, .pem decrypted locally (still sealed in the cloud)" || { echo "FAIL recovery restore: $(grep -ao 'rc-restore [^"]*' $E/app-zh-light-rc-restore.log | tail -1) local=$(head -c 7 $RCB/secret.pem 2>/dev/null)"; FAIL=1; }
RCF=$(ls $E/data-zh-light-rc-enable/*/folders.json $E/data-zh-light-rc-enable/*/*/folders.json 2>/dev/null | head -1)
[ -n "$RCF" ] && python3 -c "import json,sys; p=sys.argv[1]; d=json.load(open(p)); fs=d if isinstance(d,list) else d.get('folders',[]); [f.pop('recovery',None) for f in fs]; json.dump(d,open(p,'w'))" "$RCF"; rm -f $RCBLOB
KEEP_DATA=1 DATA_AS=zh-light-rc-enable PICK= run zh-light-rc-ask "stubconfirm;lang=zh;theme=light;signin;connect;wait=6;check=rc-ask;wait=8" 90
grep -q "ui: CHECK rc-ask PASS" $E/app-zh-light-rc-ask.log && [ -s $RCBLOB ] && echo "PASS recovery code for an existing encrypted folder: asked once at launch, new code saved to the cloud" || { echo "FAIL recovery ask: $(grep -ao 'rc-ask [^"]*' $E/app-zh-light-rc-ask.log | tail -1) folders=${RCF:-none} blob=$([ -s $RCBLOB ] && echo yes || echo no)"; FAIL=1; }
# 0.3.11: the folder picker under the conversation, the drawer beside it, the remove dialog.
WIN=1440x900; run zh-light-picker "lang=zh;theme=light;signin;connect;project;wait=6;open=claude;wait=3;picker=open;wait=1;check=picker-open" 26
WIN=1440x900; run en-dark-picker "lang=en;theme=dark;signin;connect;project;wait=6;open=claude;wait=3;picker=open;wait=1;check=picker-open" 26
WIN=1440x900; run zh-light-drawer "lang=zh;theme=light;signin;connect;project;wait=6;open=claude;wait=3;drawer=open;wait=4;check=folder-panel" 28
WIN=1440x900; run en-dark-drawer "lang=en;theme=dark;signin;connect;project;wait=6;open=codex;wait=3;drawer=open;wait=4;check=folder-panel" 28
WIN=1440x900; run zh-light-remove "lang=zh;theme=light;signin;connect;project;wait=6;open=claude;wait=2;drawer=open;wait=2;removedlg;wait=4" 28
WIN=1440x900; run en-light-remove "lang=en;theme=light;signin;connect;project;wait=6;open=claude;wait=2;drawer=open;wait=2;removedlg;wait=4" 28
WIN=
run zh-light-sessions "lang=zh;theme=light;signin;connect;project;wait=6;open=claude;wait=3;open=codex;wait=4;scroll=sessions-view" 30
run en-dark-sessions  "lang=en;theme=dark;signin;connect;project;wait=6;open=codex;wait=4;scroll=sessions-view" 26
for WIN in 1280x800 1440x900 1920x1080; do run "zh-light-sessions-$WIN" "lang=zh;theme=light;signin;connect;project;wait=6;open=codex;wait=3;open=claude;wait=4" 28; done
WIN=1440x900; run zh-light-workspace-before "lang=zh;theme=light;signin;connect;project;wait=6;fullbefore;sessions=hide;open=codex;wait=4" 24
WIN=1440x900; run zh-light-workspace-after "lang=zh;theme=light;signin;connect;project;wait=6;open=codex;wait=3;open=claude;wait=4" 26
WIN=1440x900; run zh-light-workspace-focus "lang=zh;theme=light;signin;connect;project;wait=6;open=codex;wait=3;focus=on;wait=1" 24
WIN=1440x900; run en-dark-sessions-collapsed "lang=en;theme=dark;signin;connect;project;wait=6;open=codex;wait=3;sessions=hide;wait=1" 24
WIN=1440x900; run zh-light-onebar-browse "lang=zh;theme=light;signin;connect;project;wait=6;open=codex;wait=3;view=browse;wait=2" 24
WIN=1000x760; run zh-light-sessions-narrow "lang=zh;theme=light;signin;connect;project;wait=6;open=codex;wait=3" 24
WIN=1000x760; run zh-light-sessions-narrow-open "lang=zh;theme=light;signin;connect;project;wait=6;open=codex;wait=3;sessions=show;wait=1" 26
WIN=
PICK=
WIN=1440x900; run en-light-browse-nodes "lang=en;theme=light;signin;view=browse;wait=2;check=node-cards" 12; WIN=
STREAM=${E2E_STREAM_SECS:-60}
run zh-light-ime-static "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=ime-static;wait=1" 26
run zh-light-help-tips "lang=zh;theme=light;signin;wait=3;check=no-inline-help;wait=1" 16
run en-dark-help-tips "lang=en;theme=dark;signin;wait=3;check=no-inline-help;wait=1" 16
DESK_FAKE=1 run zh-light-desk-refit "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=auto;check=desk-call:click x=640 y=400|ok;check=desk-refit;wait=1" 50
run zh-light-termtheme-dark "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;check=term-theme-set:dark;wait=1" 24
run zh-light-termtheme-eye "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;check=term-theme-set:eye;wait=1" 24
run zh-light-termtheme-light "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;check=term-theme-set:light;wait=1" 24
run zh-light-termtheme-contrast "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;check=term-theme-set:contrast;wait=1" 24
run zh-light-termthemes "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;check=term-themes;wait=1" 24
# 0.3.39: a big folder (8,000 files + a .git with churning objects, like his Syncthing-
# synced repos) picked while a conversation is typing: the conversation stays; a forced drop reattaches.
BIG=$E/big-project; if [ ! -d $BIG ]; then mkdir -p $BIG/.git/objects $BIG/.stfolder
  for d in $(seq 1 80); do mkdir -p $BIG/src$d; for f in $(seq 1 100); do echo "file $d $f" > $BIG/src$d/f$f.txt; done; done
  for o in $(seq 1 500); do echo obj$o > $BIG/.git/objects/o$o; done; fi
( for i in $(seq 1 400); do echo x$i > $BIG/.git/objects/churn$((i % 50)); echo t > $BIG/.syncthing.f$i.tmp; rm -f $BIG/.syncthing.f$i.tmp; sleep 0.2; done ) &
CHURN=$!
PICK=$BIG run zh-light-sync-keeps "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;project;wait=2;check=sync-keeps-conv;check=sync-no-storm;check=sync-reattach;check=sync-old-move;wait=1" 120
kill $CHURN 2>/dev/null || true
N=$(grep -c "term Claude" $OUT/app-zh-light-local-autosync.log 2>/dev/null || true); [ "$N" = 1 ] && echo "PASS local-only folder: one Claude process" || { echo "FAIL local-only folder: $N Claude starts"; FAIL=1; }
for N in "" 2 3 4 5; do rm -rf $E/big-during$N; cp -r $BIG $E/big-during$N; PICK=$E/big-during$N run en-dark-project-during$N  "lang=en;theme=dark;signin;connect;project;wait=2;agent=codex;pick=codex/gpt-6.1-terra;wait=3;open=codex;wait=5;pick=codex/gpt-6.1-sol;wait=5;scroll=terms" 120; done
rm -rf $E/big-perm; cp -r $BIG $E/big-perm; PICK=$E/big-perm run en-dark-project-perm-during "lang=en;theme=dark;signin;connect;project;wait=2;agent=claude;open=claude;wait=1;perm=bypassPermissions;wait=150" 180
for L in zh en vi fr de es id th lo; do for W in 1024x700 1280x800; do WIN=$W run "$L-light-modelfit-$W" "lang=$L;theme=light;signin;connect;wait=2;open=claude;wait=4;check=model-fit;wait=1" 22; done; done
# 0.3.40: remove a synced local folder: blocked while a conversation uses it; otherwise one line,
# out of the list, cloud copy to the 30-day trash (restorable); the local files are untouched.
# 0.3.41: file operations on the cloud side, and a cloud delete in a synced folder lands in the system trash here.
run zh-light-file-ops "lang=zh;theme=light;signin;connect;wait=3;check=file-ops;wait=1" 120
[ "$(cat $WS/fo/A/x.txt 2>/dev/null)" = 2 ] && [ "$(cat "$WS/fo/A/x (1).txt" 2>/dev/null)" = 3 ] && [ ! -e $WS/fo/D1/A ] && echo "PASS file ops: overwrite and merge on the node" || { echo "FAIL file ops on the node: $(ls -R $WS/fo 2>&1 | tr '\n' ' ')"; FAIL=1; }
rm -rf $E/sdfold; mkdir -p $E/sdfold; echo keep-me > $E/sdfold/a.txt; echo b > $E/sdfold/b.txt
PICK=$E/sdfold run zh-light-sync-del "lang=zh;theme=light;signin;connect;project;wait=8;check=sync-del;wait=12" 50
TF=$(ls $E/data-zh-light-sync-del/Trash/files/a.txt* 2>/dev/null | head -1)
[ ! -e $E/sdfold/a.txt ] && [ -n "$TF" ] && [ "$(cat "$TF")" = keep-me ] && ls $E/data-zh-light-sync-del/Trash/info/ | grep -q "a.txt.*trashinfo" && [ -e $E/sdfold/b.txt ] && echo "PASS sync delete: the local file is in the system trash (restorable), not unlinked" || { echo "FAIL sync delete: local=$(ls $E/sdfold) trash=$TF"; FAIL=1; }
rm -rf $E/rmfold; mkdir -p $E/rmfold/sub; echo keep-me > $E/rmfold/a.txt; echo keep-sub > $E/rmfold/sub/b.txt
PICK=$E/rmfold run zh-light-rm-blocked "lang=zh;theme=light;signin;connect;project;wait=6;open=claude;wait=4;check=rm-blocked;wait=1" 40
rm -rf $E/rmfold2; mkdir -p $E/rmfold2/sub; echo keep-me > $E/rmfold2/a.txt; echo keep-sub > $E/rmfold2/sub/b.txt
PICK=$E/rmfold2 run zh-light-rm-idle "lang=zh;theme=light;signin;connect;project;wait=6;check=rm-idle;check=rm-restore;wait=1" 40
[ "$(cat $E/rmfold2/a.txt 2>/dev/null)" = keep-me ] && [ "$(cat $E/rmfold2/sub/b.txt 2>/dev/null)" = keep-sub ] && echo "PASS remove: the local files are untouched" || { echo "FAIL remove: local files changed"; FAIL=1; }
rm -f /tmp/ow-punct.txt
run zh-light-punct "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;check=punct-keys;wait=1" 24
grep -q "?!本地？！，" /tmp/ow-punct.txt 2>/dev/null && echo "PASS punct: ? ! 本地？！， reached the PTY" || { echo "FAIL punct: PTY got: $(cat /tmp/ow-punct.txt 2>/dev/null)"; FAIL=1; }
run en-light-punct "lang=en;theme=light;signin;connect;wait=2;open=shell;wait=3;check=punct-burst;wait=1" 24
# 0.3.41 P0 (retina 2488x1484): a NEW Claude tab, and one opened while another tab is active, get a PTY
# as wide as the pane.
WIN=2488x1484 run zh-light-ptysize-big "lang=zh;theme=light;signin;connect;wait=2;open=claude;check=pty-size;wait=1" 30
# The pane changes width while the open is still in flight (slow node: hedged open), as on a test Mac.
STALL=1 WIN=2488x1484 run zh-light-ptysize-late "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=1;key=b;check=pty-size;wait=1" 40
WIN=1920x1080 run zh-light-ptysize-2nd "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;open=claude;check=pty-size;wait=1" 34
run zh-light-ime-first "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;check=ime-first;wait=1" 24
# 0.3.41 P0 (exit 143): Opus-shape Claude in 跳过确认 with history; the app restarts while the node
# holder is live; the reopened tab re-attaches to the SAME process (0.3.40 resumed it and SIGTERMed it).
if [ -x "$HERE/bin/ow-term" ] && { [ -z "${ONLY:-}" ] || case " $ONLY " in *" zh-light-holder-restart "*|*" zh-light-route-switch "*) true;; *) false;; esac; }; then
  cp "$HERE/bin/ow-term" /usr/local/bin/ow-term; touch /home/owtest/claude-sid-on; : > /home/owtest/claude-pids.txt; chown $U /home/owtest/claude-pids.txt
  run zh-light-holder-before "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;perm=bypassPermissions;wait=5;type=hello history\n;wait=2" 34
  HP1=$(tail -1 /home/owtest/claude-pids.txt)
  KEEP_DATA=1 DATA_AS=zh-light-holder-before run zh-light-holder-restart "lang=zh;theme=light;signin;connect;wait=6;check=holder-reattach;wait=1" 50
  HP2=$(tail -1 /home/owtest/claude-pids.txt)
  if [ -n "$HP1" ] && kill -0 "$HP1" 2>/dev/null && [ "$HP1" = "$HP2" ]; then echo "PASS holder: the live Claude ($HP1) re-attached after a restart, not resumed or killed"; else echo "FAIL holder: Claude before=$HP1 after=$HP2 alive=$(kill -0 "$HP1" 2>/dev/null && echo y || echo n)"; FAIL=1; fi
  # 0.3.43: mid-session route switch: the tab re-attaches over the new route, the same Claude keeps running.
  run zh-light-route-switch "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;perm=bypassPermissions;wait=5;type=before switch\n;wait=2;check=route-switch;wait=1" 60
  grep -aq "route-switch moved" $E/app-zh-light-route-switch.log && echo "PASS route switch: the shared connection moved mid-session" || { echo "FAIL route switch: no move logged"; FAIL=1; }
  for x in $(pgrep -u $U -f "ow-term serve" 2>/dev/null); do kill "$x" 2>/dev/null; done
  rm -f /usr/local/bin/ow-term /home/owtest/claude-sid-on /home/owtest/.claude/projects/*/359ad7ef-1c2d-4e5f-8a9b-0c1d2e3f4a5b.jsonl
fi
run zh-light-ime-fast "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;check=ime-fast;wait=1" 24
# 0.3.61 (macOS Pinyin): late Space / number / Enter commit keys, Shift 中/英 toggle, 「？」 with a candidate,
# the next word composed before the echo: the PTY gets exactly the committed text, no stray space.
rm -f /tmp/ow-ime.txt
run zh-light-ime-mac "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;check=ime-mac;wait=1" 32
# 0.3.64 (the 40 ms swallow): a commit key delivered 60 ms late is swallowed, a real key 15 ms after a commit is not.
rm -f /tmp/ow-imet.txt
run zh-light-ime-timing "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;check=ime-timing;wait=1" 32
IMT=$(cat /tmp/ow-imet.txt 2>/dev/null || true)
grep -q "ui: CHECK ime-timing PASS" $E/app-zh-light-ime-timing.log && [ "$IMT" = "你好世界 ok" ] && echo "PASS ime-timing: late commit key swallowed, fast real key kept (你好世界 ok)" || { echo "FAIL ime-timing: PTY got [$IMT] $(grep -a 'ime-timing ' $E/app-zh-light-ime-timing.log | tail -1)"; FAIL=1; }
# 0.3.62 P0 (Kris 12-11): two images pasted while a Pinyin composition was open, then typing (ASCII, Pinyin, and
# after removing a chip) still reaches the agent.
rm -f /tmp/ow-paste.txt
run zh-light-paste-type "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;check=paste-type;wait=1" 45
P62=$(tail -1 /tmp/ow-paste.txt 2>/dev/null || true)  # a missing file is a FAIL below, never a silent end of the run (sh -e)
grep -q "ui: CHECK paste-type PASS" $E/app-zh-light-paste-type.log && [ "$P62" = "abc你好d" ] && echo "PASS paste-type: after pasting two images mid-composition, typing reached the agent (abc你好d)" || { echo "FAIL paste-type: last line [$P62] $(grep -a 'paste-type ' $E/app-zh-light-paste-type.log | tail -1)"; FAIL=1; }
[ "$(cat /tmp/ow-ime.txt 2>/dev/null)" = "你好hello world世界本地书？ok" ] && echo "PASS ime-mac: the PTY got exactly 你好hello world世界本地书？ok" || { echo "FAIL ime-mac: PTY got: $(cat /tmp/ow-ime.txt 2>/dev/null | od -c | head -3 | tr '\n' ' ')"; FAIL=1; }
run zh-light-cjk-gap "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;type=echo 打字还可以吗中文没有空隙\n;wait=2;check=cjk-gap;wait=1" 24
run zh-light-bottom-static "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;type=/suggest\n;wait=3;type=\n;wait=3;type=/stream\n;check=bottom-static:$((STREAM + 5))" $((STREAM + 40))
run zh-light-chips "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;type=/suggest\n;wait=2;check=chips;chip=改内网;wait=1;type=\n;wait=2;check=chip-sent" 22
run zh-light-session-sync "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=sessions:1/1/1;closetab;wait=1;check=sessions:1/0/0;delsession;wait=1;check=sessions:0/0/0" 20
# 0.3.44 P0: rename a conversation from its sidebar row (double-click, ⋯ 重命名) and its tab; the name
# stays after a restart. Editor screenshots: row and tab, several languages and both themes.
run zh-light-conv-rename "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=conv-rename;wait=1" 34
# 0.3.44 P0: every popover (node cards, row ⋯, ＋▾, filter, language) closes on an outside press
# (terminal and sidebar) and on Esc with the terminal focused.
WIN=1440x900 run zh-light-pop-outside "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;check=pop-outside;wait=1" 40
WIN=1440x900 run en-dark-pop-outside "lang=en;theme=dark;signin;connect;wait=3;open=claude;wait=3;check=pop-outside;wait=1" 40
KEEP_DATA=1 DATA_AS=zh-light-conv-rename run zh-light-conv-rename-restart "lang=zh;theme=light;signin;connect;wait=4;check=conv-name-persist;wait=1" 20
for L in zh en vi th; do run "$L-light-conv-rename-row" "lang=$L;theme=light;signin;connect;wait=3;open=claude;wait=3;check=conv-rename-open:row;wait=1" 20; done
for L in zh de; do run "$L-dark-conv-rename-tab" "lang=$L;theme=dark;signin;connect;wait=3;open=claude;wait=3;check=conv-rename-open:tab;wait=1" 20; done
STALL=1; run zh-light-hedge "lang=zh;theme=light;signin;connect;wait=3;open=claude;check=first-screen:5" 14; STALL=
run zh-light-multiline "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;type=第一行;newline;type=second line\n;wait=2;check=multiline" 16
run zh-light-select-stays "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;type=keep this line selected\n;wait=1;check=select-stays" 20
run zh-light-claude-exit "lang=zh;theme=light;signin;connect;wait=3;check=launch-enabled;check=sonnet-first;open=claude;check=first-screen;wait=3;check=clean-start;check=no-prompt;type=/exit\n;wait=3;check=agent-exited;check=no-prompt" 20
WIN=760x900; run zh-light-nodehost-narrow "lang=zh;theme=light;signin;view=settings;wait=1;nodehostdemo;wait=1;scroll=s-node-host" 14
WIN=1240x820; run en-dark-nodehost "lang=en;theme=dark;signin;view=settings;wait=1;nodehostdemo;wait=1;scroll=s-node-host;check=nodehost-en" 14
WIN=1440x900; run zh-light-perm "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;perm=plan;wait=5" 22
WIN=
WIN=1440x900; run zh-light-scrollback "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;type=/lines\n;wait=3;wheel=top;wait=1;check=first-line;bottom;wait=1;check=at-bottom;drag=top;wait=1;check=first-line;wait=1" 30
WIN=
run zh-light-guide-detail "lang=zh;theme=light;signin;wait=2;check=guide-detail" 10
# 0.3.31 本机操作 (fake screen/input backend): auto mode round trip, 每步确认 with the first-call
# prompt and 60 s window, a refused secure field, a blocked app, and off again.
# 0.3.36 P0: on/off and 停止 never restart Claude: same tab, same PTY, replies keep coming.
DESK_FAKE=1 run zh-light-desk-keep "lang=zh;theme=light;signin;connect;open=claude;wait=3;check=desk-keep;wait=1" 60
# Esc and screen lock (fake backend: a flag file appears ~22 s after start, removed 3 s later).
for X in esc lock; do rm -f $E/desk-$X
  if [ $X = esc ]; then DESK_ESC=$E/desk-esc DESK_FAKE=1 run zh-light-desk-$X "lang=zh;theme=light;signin;connect;open=claude;wait=3;check=desk-extstop:$X;wait=1" 50
  else DESK_LOCK=$E/desk-lock DESK_FAKE=1 run zh-light-desk-$X "lang=zh;theme=light;signin;connect;open=claude;wait=3;check=desk-extstop:$X;wait=1" 50; fi
done
for N in 2 3 4 5 6 7 8 9 10; do rm -f $E/desk-esc; DESK_ESC=$E/desk-esc DESK_FAKE=1 run zh-light-desk-esc$N "lang=zh;theme=light;signin;connect;open=claude;wait=3;check=desk-extstop:esc;wait=1" 40; done
# 0.3.39 take-control and the agent cursor (fake take flag).
DESK_TAKE=$E/desk-take DESK_FAKE=1 run zh-light-desk-guide "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=auto;check=desk-guide;wait=1" 70; DESK_TAKE=$E/desk-take DESK_FAKE=1 run en-dark-desk-guide "lang=en;theme=dark;signin;connect;open=claude;wait=3;desk=auto;check=desk-guide;wait=1" 70
# 0.3.36: one-click toggle; the consent sheet only the first time on this device.
DESK_FAKE=1 run zh-light-desk-toggle "lang=zh;theme=light;signin;connect;open=claude;wait=3;check=desk-toggle;wait=1" 34
DESK_FAKE=1 run zh-light-desk-auto "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=auto;wait=5;check=desk-on;type=/desk\n;deskanswer=allow;check=desk-text:desk ok tools:12 shot:1280x800 click:ok;wait=1" 40
DESK_FAKE=1 run zh-light-desk-ask "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=ask;wait=5;type=/desk\n;deskanswer=allow;deskanswer=allow60;check=desk-text:desk ok tools:12 shot:1280x800 click:ok;wait=1" 40
DESK_FAKE=1 run zh-light-desk-question "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=ask;wait=5;type=/desk\n;deskanswer=allow;wait=2" 24
touch $E/desk-secure; DESK_FAKE=1 DESK_SECURE=$E/desk-secure run zh-light-desk-secure "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=auto;wait=5;type=/desktype\n;deskanswer=allow;check=desk-text:desk refused: Refused: the focused field is a password;deskoff;wait=4;check=desk-off" 44
DESK_FAKE=1 DESK_APP=1Password run en-light-desk-blocked "lang=en;theme=light;signin;connect;open=claude;wait=3;desk=auto;wait=5;type=/desk\n;deskanswer=allow;check=desk-text:desk refused: Refused: a banking;wait=1" 40
# 0.3.38: the permission gate (Accessibility missing -> checklist, grey; allowed -> on; revoked -> amber
# chip + explicit tool error); OpenWises in front moves out of the way before a click; open_url opens
# once (and by profile); a blocked app is refused by name; list_apps shows the Chrome profiles.
rm -f $E/desk-noax; DESK_NOAX=$E/desk-noax DESK_FAKE=1 run zh-light-desk-perm "lang=zh;theme=light;signin;connect;open=claude;wait=3;check=desk-perm;wait=1" 60
DESK_FAKE=1 DESK_APP=OpenWises run zh-light-desk-away "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=auto;wait=5;check=desk-call:click x=640 y=400|ok;wait=3" 40
# 0.3.43 auto web auth + web preview: the seat (same host here, so the local side listens on port+1000) prints a
# sign-in URL with a localhost:18999 callback and serves an app on :18998. The harness plays the browser callback.
( for i in $(seq 1 240); do grep -aq "seat_auth_open port=18999" $E/app-zh-light-web-auth.log 2>/dev/null && { sleep 1; curl -s -m 5 -o /dev/null http://127.0.0.1:19999/ && echo "callback sent" >> $E/drop-zh-light-web-auth.log; break; }; sleep 0.25; done ) &
WIN=1440x900 run zh-light-web-auth "lang=zh;theme=light;signin;connect;wait=2;open=shell;wait=3;type=cd /tmp && (timeout 50 python3 -m http.server 18999 --bind 127.0.0.1 >/dev/null 2>&1 &) && (timeout 50 python3 -m http.server 18998 --bind 127.0.0.1 >/dev/null 2>&1 &) && sleep 1 && echo https://auth.example.com/oauth/authorize?client_id=x\&redirect_uri=http%3A%2F%2Flocalhost%3A18999%2Fcb && echo Local: http://localhost:18998/\n;wait=2;check=web-auth;check=web-preview;wait=1" 60
DESK_FAKE=1 run zh-light-desk-look "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=default;wait=5;check=desk-look;wait=1" 60
DESK_FAKE=1 run zh-light-desk-openurl "lang=zh;theme=light;signin;connect;open=claude;wait=3;desk=auto;wait=5;check=desk-call:open_url url=https://www.amazon.com|ok: opened in;check=desk-call:open_url url=https://www.example.com profile=Personal|ok: opened in Google Chrome, profile;check=desk-call:list_apps|ok: profiles=Work,Personal;wait=1" 60
DESK_FAKE=1 run en-light-desk-focusblocked "lang=en;theme=light;signin;connect;open=claude;wait=3;desk=auto;wait=5;check=desk-call:focus_app app=1Password|refused: Refused;wait=1" 40
for L in zh en; do DESK_FAKE=1 run "$L-light-desk-sheet" "lang=$L;theme=light;signin;connect;open=claude;wait=3;desksheet;wait=1" 16; done
# 0.3.29: two seats on two nodes: 新对话 shows the picker; a conversation on each; tree, chips, connections.
mkdir -p $WS/seat2; chown $U:$U $WS/seat2
FAKE_TWO_SEATS=1 python3 "$HERE/fake_centre.py" 18783 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-two.log 2>&1 &
TP=$!; sleep 0.5
for L in zh en; do CENTRE_OVERRIDE=18783 WIN=1240x820 run "$L-light-two-seats-picker" "lang=$L;theme=light;signin;wait=3;newchat;wait=2" 12; done
for L in zh en; do CENTRE_OVERRIDE=18783 WIN=1240x820 run "$L-light-two-seats" "lang=$L;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;newchat=sco_2222222222222222222222222222222a;wait=8;nodeadd=cur,shell;wait=4;check=seats:2;seatchip=sco_0123456789abcdef0123456789abcdef;wait=1" 38; done
for L in zh en; do for TH in light dark; do CENTRE_OVERRIDE=18783 WIN=1240x820 run "$L-$TH-twonodes" "lang=$L;theme=$TH;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;newchat=sco_2222222222222222222222222222222a;wait=6;nodeadd=cur,shell;wait=4;check=topbar-two;check=bar-state:opened;check=bar-switch;check=bar-reconnect;check=bar-close" 80; done; done
# 0.3.42 screenshots of the node card switcher with 1, 3 and 8 nodes (zh, en, vi).
FAKE_TWO_SEATS=1 FAKE_MANY=3 python3 "$HERE/fake_centre.py" 18771 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-many3.log 2>&1 &
FAKE_TWO_SEATS=1 FAKE_MANY=8 python3 "$HERE/fake_centre.py" 18772 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-many8.log 2>&1 &
sleep 1
for L in zh en vi; do
  WIN=1280x800 run "$L-light-cards-1" "lang=$L;theme=light;signin;connect;wait=2;open=claude;wait=3;cards" 16
  CENTRE_OVERRIDE=18771 WIN=1280x800 run "$L-light-cards-3" "lang=$L;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;cards" 20
  CENTRE_OVERRIDE=18772 WIN=1280x800 run "$L-light-cards-8" "lang=$L;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;check=nc-pop;cards" 24
done
# 0.3.42: several nodes at once, one card switcher, one click opens the agent, back link, ended seats.
for L in zh en vi; do CENTRE_OVERRIDE=18783 WIN=1280x800 run "$L-light-multinode" "lang=$L;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;newchat=sco_2222222222222222222222222222222a;wait=6;check=nc-pop;check=nc-noseat;check=one-click;check=back-home;check=ended-seat;wait=1" 90; done
# 0.3.37 tree screenshots (two-seat centre 18783 is up here)
CENTRE_OVERRIDE=18783 WIN=1440x900 run zh-light-tree2 "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;newchat=sco_2222222222222222222222222222222a;wait=6;check=tree;wait=1" 30
CENTRE_OVERRIDE=18783 WIN=1280x800 run zh-light-tree2-1280 "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;newchat=sco_2222222222222222222222222222222a;wait=6;check=tree;wait=1" 30
CENTRE_OVERRIDE=18783 WIN=1440x900 run zh-light-subdetail "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;check=sub-detail;wait=1" 24
CENTRE_OVERRIDE=18783 WIN=1280x800 run zh-light-subdetail-1280 "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;check=sub-detail;wait=1" 24
# 0.3.36: two nodes, a Claude conversation on each, Mac window sizes: 本机操作 visible.
for W in 1024x700 1280x800 1440x900; do CENTRE_OVERRIDE=18783 WIN=$W run "zh-light-desk2-$W" "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;newchat=sco_2222222222222222222222222222222a;wait=6;check=desk-visible" 26; done
kill $TP 2>/dev/null
# 0.3.30: two seats on ONE node: one sidebar group (node -> conversations), grey seat labels,
# no second chip; ＋ on the node row starts a terminal there (「终端 N」).
FAKE_TWO_SEATS=three python3 "$HERE/fake_centre.py" 18786 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-three.log 2>&1 &
sleep 1
# 0.3.41 P0 (new tabs always went to the seat at 100 %): auto pick, switch from the status bar, the banner button.
# 0.3.42 P0: the last-used seat A is revoked at the centre; B (30 %) and C (10 %) stay usable: on launch
# the app selects C (most room) and connects; A reads 已结束; no 重试 on it.
FAKE_TWO_SEATS=three FAKE_REVOKE_A=1 python3 "$HERE/fake_centre.py" 18773 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-revoked.log 2>&1 &
sleep 1
for L in zh en; do
  KEEP_DATA= DATA_AS=$L-light-revoked CENTRE_OVERRIDE=18786 WIN=1280x800 run "$L-light-revoked-before" "lang=$L;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6" 20
  KEEP_DATA=1 DATA_AS=$L-light-revoked CENTRE_OVERRIDE=18773 WIN=1280x800 run "$L-light-revoked" "lang=$L;theme=light;signin;wait=14;check=revoked-switch;wait=1" 45
done
CENTRE_OVERRIDE=18786 WIN=1440x900 run zh-light-seat-auto "lang=zh;theme=light;signin;wait=3;check=seat-auto;wait=2" 30
CENTRE_OVERRIDE=18786 WIN=1440x900 run zh-light-codex-route "lang=zh;theme=light;signin;wait=3;check=codex-route;wait=2" 40
CENTRE_OVERRIDE=18786 WIN=1440x900 run zh-light-seat-switch "lang=zh;theme=light;signin;wait=3;newchat=sco_0123456789abcdef0123456789abcdef;wait=4;check=seat-switch;wait=1" 34
CENTRE_OVERRIDE=18786 WIN=1440x900 run en-light-seat-banner "lang=en;theme=light;signin;wait=3;newchat=sco_0123456789abcdef0123456789abcdef;wait=4;check=seat-banner;wait=2" 50
FAKE_TWO_SEATS=same python3 "$HERE/fake_centre.py" 18785 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-same.log 2>&1 &
TP=$!; sleep 0.5
for L in zh en; do CENTRE_OVERRIDE=18785 WIN=1240x820 run "$L-light-two-seats-same" "lang=$L;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;newchat=sco_2222222222222222222222222222222a;wait=8;nodeadd=cur,shell;wait=4;check=seats:2:1;seatchip=home;wait=1" 38; done
# 0.3.36 (Mac 0.3.35 bug): a Claude tab of the node's OTHER seat on screen: 本机操作 still shows (1280 / 1440).
for W in 1280x800 1440x900; do CENTRE_OVERRIDE=18785 WIN=$W run "zh-light-desk-sameseat-$W" "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=6;newchat=sco_2222222222222222222222222222222a;wait=6;select=sco_0123456789abcdef0123456789abcdef;wait=2;check=desk-visible" 30; done
kill $TP 2>/dev/null; WIN=

# 0.3.27 成为分享者: the three steps (fake centre -15c2 states) and the in-app plan wizard.
for SH in deployed upstream; do FAKE_SHARER=$SH python3 "$HERE/fake_centre.py" 18781 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-sharer.log 2>&1 &
  SP=$!; sleep 0.5
  for L in zh en; do CENTRE_OVERRIDE=18781 WIN=1240x820 run "$L-light-sharer-$SH" "lang=$L;theme=light;signin;view=settings;wait=2;scroll=s-sharer;wait=2" 14; done
  # 0.3.31 -18: the city picker (time zone / suggested prefill), 确认 sets the node's city.
  [ $SH = deployed ] && LOCAL_NODE=running LOCAL_NODE_ID=i9 CENTRE_OVERRIDE=18781 WIN=1240x820 run "zh-light-sharer-city" "lang=zh;theme=light;signin;view=settings;wait=3;scroll=s-sharer;check=city-set;wait=2" 18
  # 0.3.34: step ① per REAL local state (fake states); the centre's node i9 is "another machine".
  [ $SH = deployed ] && for LS in no_docker docker_off not_deployed deploying error running removed; do LOCAL_NODE=$LS CENTRE_OVERRIDE=18781 WIN=1240x820 run "zh-light-local-$LS" "lang=zh;theme=light;signin;view=settings;wait=3;scroll=s-sharer;check=local-state:$LS;wait=1" 16; done
  [ $SH = deployed ] && for LS in no_docker not_deployed; do LOCAL_NODE=$LS CENTRE_OVERRIDE=18781 WIN=1240x820 run "en-light-local-$LS" "lang=en;theme=light;signin;view=settings;wait=3;scroll=s-sharer;check=local-state:$LS;wait=1" 16; done
  # 0.3.38: Docker 出错 with its reason and fix; 启动 Docker shows 启动中 with seconds.
  [ $SH = deployed ] && for R in wsl virt license disk; do LOCAL_NODE=docker_error:$R CENTRE_OVERRIDE=18781 WIN=1240x820 run "zh-light-dockerr-$R" "lang=zh;theme=light;signin;view=settings;wait=3;scroll=s-sharer;check=local-state:docker_error;check=docker-fix:$R;wait=1" 18; done
  [ $SH = deployed ] && LOCAL_NODE=docker_off CENTRE_OVERRIDE=18781 WIN=1240x820 run "zh-light-docker-start" "lang=zh;theme=light;signin;view=settings;wait=3;scroll=s-sharer;check=docker-start;wait=1" 22
  [ $SH = upstream ] && { FAKE_SHARER=upstream FAKE_ASSIGN_ONLY=1 python3 "$HERE/fake_centre.py" 18789 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-assign.log 2>&1 & AP=$!; sleep 0.5
    for L in zh en vi fr de es id th lo; do CENTRE_OVERRIDE=18789 WIN=1280x800 run "$L-light-assign-only-look" "lang=$L;theme=light;signin;view=settings;wait=3;scroll=s-sharer;wait=4" 16; case $L in zh|en|vi|th|lo) CENTRE_OVERRIDE=18789 WIN=1280x800 run "$L-light-assign-only" "lang=$L;theme=light;signin;view=settings;wait=3;scroll=s-sharer;wait=2;check=plan-assign-only;wait=1" 24;; esac; kill $AP 2>/dev/null; sleep 0.5
      FAKE_SHARER=upstream FAKE_ASSIGN_ONLY=1 python3 "$HERE/fake_centre.py" 18789 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-assign.log 2>&1 & AP=$!; sleep 0.5; done; kill $AP 2>/dev/null; }
  # 0.3.45 (centre 88): 分配席位 → 「新建份额」 in Desktop (refusal reason, pending 生效中, limits sent, cancel).
  [ $SH = upstream ] && { FAKE_SHARER=upstream python3 "$HERE/fake_centre.py" 18788 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-seats.log 2>&1 & SA=$!; sleep 0.5
    CENTRE_OVERRIDE=18788 WIN=1280x800 run "zh-light-assign-seat" "lang=zh;theme=light;signin;view=settings;wait=3;scroll=s-sharer;wait=1;check=assign-seat;wait=1" 40
    ! grep -q '"limits"' $E/centre-seats.log && grep -q '"share_ai": "both"' $E/centre-seats.log && grep -q '"share_name": "团队份额"' $E/centre-seats.log && echo "PASS assign seat: name and AI reached the centre, no USD allowance (default allowance)" || { echo "FAIL assign seat body: $(grep 'assign body' $E/centre-seats.log | tail -1)"; FAIL=1; }
    for L in zh en vi fr de es id th lo; do kill $SA 2>/dev/null; sleep 0.5; FAKE_SHARER=upstream python3 "$HERE/fake_centre.py" 18788 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-seats-$L.log 2>&1 & SA=$!; sleep 0.5
      CENTRE_OVERRIDE=18788 WIN=1280x800 run "$L-light-assign-seat-look" "lang=$L;theme=light;signin;view=settings;wait=3;scroll=s-sharer;wait=1;check=assign-seat:look;scroll=s-sharer;wait=1" 40; done; kill $SA 2>/dev/null; }
  [ $SH = upstream ] && CENTRE_OVERRIDE=18781 WIN=1240x820 run "zh-light-sharer-publish" "lang=zh;theme=light;signin;view=settings;wait=3;scroll=s-sharer;check=plan-publish;wait=2" 20
  # 0.3.39 sharer walk-through: every step at 1280, zh, the 分享者 home; screenshots for review.
  [ $SH = deployed ] && for LS in no_docker docker_off docker_error:wsl not_deployed deploying error running removed; do N=$(echo $LS | tr ':' '-'); LOCAL_NODE=$LS CENTRE_OVERRIDE=18781 WIN=1280x800 run "sw-1-$N" "lang=zh;theme=light;signin;wait=2;view=sharer;wait=3" 16; done
  [ $SH = deployed ] && LOCAL_NODE=running LOCAL_NODE_ID=i9 CENTRE_OVERRIDE=18781 WIN=1280x800 run "sw-2-upstream" "lang=zh;theme=light;signin;wait=2;view=sharer;wait=3;scroll=s-sharer;wait=1" 16
  [ $SH = upstream ] && CENTRE_OVERRIDE=18781 WIN=1280x800 run "sw-3-wizard" "lang=zh;theme=light;signin;wait=2;view=sharer;wait=4" 16
  [ $SH = upstream ] && CENTRE_OVERRIDE=18781 WIN=1280x800 run "sw-4-published" "lang=zh;theme=light;signin;wait=2;view=sharer;wait=3;check=city-needed;wait=2" 24
  kill $SP 2>/dev/null; done; WIN=

CENTRE_OVERRIDE=18767 WIN=1280x800 run "sw-0-onboard" "lang=zh;theme=light;signin;wait=3;click=#role-switch [data-role=sharer];wait=3" 18
# 0.3.26: the sidebar footer stays as compact as 0.3.24 (121 px at 1240x820), with and without the e-mail.
run zh-light-foot "lang=zh;theme=light;signin;wait=2;check=foot-height:121" 10
run zh-light-foot-noemail "lang=zh;theme=light;signin;wait=2;noemail;wait=1;check=foot-height:121" 10
run en-light-foot "lang=en;theme=light;signin;wait=2;check=foot-height:121" 10
# Copy: with mouse reporting on, a plain drag selects and copies (no padding).
run zh-light-copy "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=4;check=copy-select;wait=1" 22
# 0.3.15: the slim workspace line, settings sections, the four new languages (one language on screen).
for W in 1240x820 1024x768 760x900; do WIN=$W; run "zh-light-shell-$W" "lang=zh;theme=light;signin;connect;wait=2;open=claude;wait=3;check=slim-line" 24; done
WIN=1240x820; run en-dark-shell-menu "lang=en;theme=dark;signin;connect;wait=2;open=claude;wait=3;menu=open-more;wait=1" 20
WIN=1240x820; run zh-light-settings-sections "lang=zh;theme=light;signin;view=settings;wait=1;check=settings-sections" 12
WIN=1240x820; run zh-light-usage-match "lang=zh;theme=light;signin;wait=3;check=usage-match;connect;wait=3;check=usage-match" 16
for L in vi fr de es id th; do for W in 1240x820 760x900; do WIN=$W; run "$L-light-workspace-$W" "lang=$L;theme=light;signin;connect;wait=2;open=claude;wait=3;check=no-cjk" 24; WIN=$W; run "$L-dark-settings-$W" "lang=$L;theme=dark;signin;view=settings;wait=1;check=no-cjk" 12; done; done
# Main controls never cut their labels at 1240 (every language).
for L in en zh vi fr de es id th; do WIN=1240x820; run "$L-light-noclip" "lang=$L;theme=light;signin;connect;wait=2;open=claude;wait=3;check=no-ellipsis" 18; run "$L-light-noclip-settings" "lang=$L;theme=light;signin;view=settings;wait=1;check=no-ellipsis" 12; done
WIN=
# 「在 OpenWises Desktop 中打开」 on a node portal: not signed in yet -> sign in, pick the node, connect.
LINK="openwises://connect?site=https%3A%2F%2Fnxtokyo.openwises.com"
run zh-light-portal-link "lang=zh;theme=light;wait=10;check=connected-sco_0123456789abcdef0123456789abcdef" 16
LINK="openwises://connect?site=https%3A%2F%2Fevil.example.com"
run zh-light-bad-link "lang=zh;theme=light;wait=4;check=no-english" 8
LINK=
run zh-light-settings "lang=zh;theme=light;signin;view=settings;wait=1;check=diag-default-on;tap=10;wait=1;check=tap-silent;check=no-test-mode;scroll=s-advanced" 14
# 加密 (last: it seals files in the shared test workspace).
P=$E/my-project; printf 'TOKEN=e2e-secret-value\n' > $P/.env; PICK=$P
WIN=1440x900; run zh-light-encrypt "lang=zh;theme=light;signin;connect;project;wait=6;open=claude;wait=2;drawer=open;wait=2;encrypt=globs;wait=8;tip=open;wait=1" 34
P2=$E/notes; mkdir -p $P2; printf "hello\n" > $P2/readme.md; printf "K=v\n" > $P2/.env; PICK=$P2
WIN=1440x900; run en-dark-encrypt-tip "lang=en;theme=dark;signin;connect;project;wait=6;open=claude;wait=2;drawer=open;wait=2;encrypt=all;wait=8;tip=open;wait=1" 34
WIN=; PICK=

# --- checks
# 0.3.68 local agent mode (「本机运行（不传文件）」): Claude runs HERE in the picked folder; only its model calls go
# through the seat (ssh -L to the seat's gateway, here the fake centre's /gw). The stub prints what it got (never
# the key) and calls the gateway's model list with its per-launch token through the forward.
LA=/root/la/la-proj; rm -rf /root/la; mkdir -p $LA; echo hello > $LA/la-hello.txt; rm -f /tmp/ow-la.txt
cat > /usr/local/bin/ow-local-claude <<'EOF'
#!/bin/sh
case "$1" in --version) echo "2.1.999 (Claude Code)"; exit 0;; esac
{ echo "args: $*"; echo "cwd: $(pwd -P)"; echo "base: $ANTHROPIC_BASE_URL"; echo "home: $CLAUDE_CONFIG_DIR"
  [ -n "${ANTHROPIC_API_KEY:-}" ] && echo "apikey: set" || echo "apikey: unset"
  [ -n "${ANTHROPIC_AUTH_TOKEN:-}" ] && echo "token: set" || echo "token: unset"
  echo "gw: $(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $ANTHROPIC_AUTH_TOKEN" "${ANTHROPIC_BASE_URL%/}/v1/models")"
  echo "gwbad: $(curl -s -o /dev/null -w '%{http_code}' -H "Authorization: Bearer wrong" "${ANTHROPIC_BASE_URL%/}/v1/models")"; } >> /tmp/ow-la.txt
mkdir -p "$CLAUDE_CONFIG_DIR/projects/x"; printf '{"type":"user","cwd":"%s"}\n' "$(pwd -P)" > "$CLAUDE_CONFIG_DIR/projects/x/7c0e8a52-1d2b-4c3d-9e4f-5a6b7c8d9e0f.jsonl"
echo "LOCAL AGENT STUB in $(pwd -P)"
while printf '> ' && IFS= read -r line; do echo "local stub: $line"; done
EOF
chmod 755 /usr/local/bin/ow-local-claude
ANTHROPIC_API_KEY=user-own-key LOCAL_CLAUDE=/usr/local/bin/ow-local-claude CLOUD=0 PICK=$LA DATA_AS=la RUN=local WIN=1440x900 run zh-light-local-agent "lang=zh;theme=light;signin;connect;wait=3;ncnew;wait=2;nc=pick;wait=10;dump=12;wait=1" 80
LOCAL_CLAUDE=/usr/local/bin/ow-local-claude CLOUD=0 KEEP_DATA=1 DATA_AS=la RUN=local WIN=1440x900 run zh-light-local-agent-resume "lang=zh;theme=light;signin;connect;wait=10;dump=12;wait=1" 60
# Not installed: one button installs into the app's own folder from a (fake) release server, then it starts.
RS=/root/la-rel/2.1.999/linux-x64; mkdir -p $RS; cp /usr/local/bin/ow-local-claude $RS/claude; echo 2.1.999 > /root/la-rel/latest
printf '{"version":"2.1.999","platforms":{"linux-x64":{"binary":"claude","checksum":"%s","size":%s}}}' "$(sha256sum $RS/claude | cut -c1-64)" "$(stat -c %s $RS/claude)" > /root/la-rel/2.1.999/manifest.json
(cd /root/la-rel && python3 -m http.server 18821 --bind 127.0.0.1 > $E/la-rel.log 2>&1) & LAREL=$!; sleep 1
LOCAL_CLAUDE=none CLAUDE_RELEASES=http://127.0.0.1:18821 CLOUD=0 PICK=$LA DATA_AS=la-install RUN=local WIN=1440x900 run en-dark-local-agent-install "lang=en;theme=dark;signin;connect;wait=3;ncnew;wait=2;nc=pick;wait=6;click=.term-notice button.primary;wait=10;dump=12;wait=1" 80
kill $LAREL 2>/dev/null || true
{ echo "== local agent"; cat /tmp/ow-la.txt
  grep -q "cwd: $LA" /tmp/ow-la.txt && grep -q "gw: 200" /tmp/ow-la.txt && grep -q "gwbad: 401" /tmp/ow-la.txt && grep -q "apikey: unset" /tmp/ow-la.txt && grep -q "token: set" /tmp/ow-la.txt && grep -q "base: http://127.0.0.1:[0-9]*/gw" /tmp/ow-la.txt && echo "LA-RUN PASS" || echo "LA-RUN FAIL"
  grep -q "args: .*--permission-mode acceptEdits" /tmp/ow-la.txt && echo "LA-PERM PASS" || echo "LA-PERM FAIL"
  grep -q "args: --resume 7c0e8a52-1d2b-4c3d-9e4f-5a6b7c8d9e0f" /tmp/ow-la.txt && echo "LA-RESUME PASS" || echo "LA-RESUME FAIL"
  grep -q "home: $E/data-la-install/.*local-agent/claude-home" /tmp/ow-la.txt && [ -n "$(find $E/data-la-install -path "*local-agent/bin/claude" -perm -u+x 2>/dev/null)" ] && echo "LA-INSTALL PASS" || echo "LA-INSTALL FAIL"
  ! grep -aq "opened local-first for a tab\|sync_live_start" $E/app-zh-light-local-agent.log && [ ! -e $WS/la-proj ] && echo "LA-NOUPLOAD PASS" || echo "LA-NOUPLOAD FAIL"
  [ ! -e $H/.claude ] && ! grep -rqs "owk_test_workspace_key" $E/data-la $H && echo "LA-NOKEYONDISK PASS" || echo "LA-NOKEYONDISK FAIL"
} | tee $OUT/local-agent.txt
# 0.3.58 local-first, 「云端工作区」 off (the default): ＋新对话 asks for a local folder first; no folder =
# an empty scratch folder on the node (never ~/workspace); 「文件」 lists the local folder; nothing goes to the cloud.
touch $E/lf58-mark; sleep 1
LF58=/root/lf58/lf-proj; rm -rf /root/lf58; mkdir -p $LF58/src; echo hello > $LF58/lf-hello.txt; echo keep > $LF58/src/keep.txt
for L in zh en vi; do CLOUD=0 WIN=1440x900 run "$L-light-lf58-new" "lang=$L;theme=light;signin;connect;wait=3;ncnew;wait=2;check=nc-sheet;nc=none;wait=5;check=lf-scratch;check=drop-pdf;check=lf-default-ui;check=lf-settings;wait=1" 75; done
CLOUD=0 PICK=$LF58 DATA_AS=lf58 WIN=1440x900 run zh-light-lf58-local "lang=zh;theme=light;signin;connect;wait=3;ncnew;wait=2;nc=pick;wait=6;check=lf-new-local;check=lf-files;wait=1" 100
CLOUD=0 KEEP_DATA=1 DATA_AS=lf58 WIN=1440x900 run zh-light-lf58-last "lang=zh;theme=light;signin;connect;wait=3;ncnew;wait=2;check=nc-last;nc=last;wait=6;check=lf-new-local;wait=1" 90
CLOUD=0 WIN=1024x700 run en-dark-lf58-sheet "lang=en;theme=dark;signin;connect;wait=3;ncnew;wait=2" 30
CLOUD=0 WIN=1024x700 run vi-light-lf58-settings "lang=vi;theme=light;signin;wait=3;view=settings;scroll=s-storage;wait=1" 24
CLOUD=0 PICK=$LF58 DATA_AS=lf58 KEEP_DATA=1 WIN=1280x800 run zh-dark-lf58-files "lang=zh;theme=dark;signin;connect;wait=3;ncnew;wait=2;nc=last;wait=6;picker=1;wait=1" 60
# 0.3.58 P0: the seat a conversation was bound to is revoked; another seat on the
# same node is live. After a restart the conversation opens on the live seat with a working prompt.
touch /home/$U/claude-sid-on; : > /home/$U/claude-args.txt
CLOUD=0 KEEP_DATA= DATA_AS=lf58-rebind CENTRE_OVERRIDE=18786 WIN=1280x800 run zh-light-lf58-rebind-before "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=34" 55
CLOUD=0 KEEP_DATA=1 DATA_AS=lf58-rebind CENTRE_OVERRIDE=18773 WIN=1280x800 run zh-light-lf58-rebind "lang=zh;theme=light;signin;wait=8;check=seat-rebind;wait=1" 70
# 0.3.61: the moved conversation continues (its transcript copy on this computer was carried to the new seat).
grep -q -- "--resume 359ad7ef-1c2d-4e5f-8a9b-0c1d2e3f4a5b" /home/$U/claude-args.txt && echo "PASS local-first: the conversation on the revoked seat continued on the live seat (same Claude session)" || { echo "FAIL local-first: rebind resume: $(tail -2 /home/$U/claude-args.txt | tr '\n' ' ')"; LF58FAIL=1; }
rm -f /home/$U/claude-sid-on
# 0.3.60 P0: the revoked seat's conversation had a local folder; after the restart its
# node copy runs through the live seat (no 同步已暂停, no "not found" in Files).
getent group owa_e2e >/dev/null || groupadd owa_e2e; usermod -aG owa_e2e $U
rm -rf $WS.keep60; mv $WS $WS.keep60; mkdir $WS; chown root:owa_e2e $WS; chmod 2770 $WS
FAKE_TWO_SEATS=three FAKE_SEAT2_SAME_WS=1 python3 "$HERE/fake_centre.py" 18806 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-rbf.log 2>&1 &
RBF1=$!
FAKE_TWO_SEATS=three FAKE_SEAT2_SAME_WS=1 FAKE_REVOKE_A=1 python3 "$HERE/fake_centre.py" 18807 $SSHD_PORT $U $E/sshd/host.pub $H/.ssh/id_openwises.pub $WS > $E/centre-rbf2.log 2>&1 &
RBF2=$!; sleep 1
CLOUD=1 KEEP_DATA= DATA_AS=lf60-rebindf CENTRE_OVERRIDE=18806 PICK=$LF58 WIN=1280x800 run zh-light-lf60-rebindf-before "lang=zh;theme=light;signin;wait=2;newchat=sco_0123456789abcdef0123456789abcdef;wait=8;check=lf-add;wait=2" 60
CLOUD=1 KEEP_DATA=1 DATA_AS=lf60-rebindf CENTRE_OVERRIDE=18807 PICK=$LF58 WIN=1280x800 run zh-light-lf60-rebindf "lang=zh;theme=light;signin;wait=8;check=seat-rebind-folder;wait=1" 90
kill $RBF1 $RBF2 2>/dev/null
rm -rf $WS; mv $WS.keep60 $WS
# 0.3.61: fast clicking between conversations always shows the last one (and highlights it); the
# panel type scale (titles 14 px in panels, every ? right after its text) in the cleanup view and Settings.
WIN=1440x900 run zh-light-lf61-switch "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;open=claude;wait=3;open=shell;wait=3;sessions=show;wait=1;check=switch-rapid;check=old-chat-gone;wait=1" 75
for L in zh en; do WIN=1280x800 run $L-light-lf61-clean "lang=$L;theme=light;signin;connect;wait=3;open=claude;wait=3;picker=1;wait=1;click=#files-view .files-clean;wait=2;check=type-scale:clean;wait=1" 45
  CLOUD=0 WIN=1280x800 run $L-light-lf61-panel "lang=$L;theme=light;signin;connect;wait=3;ncnew;wait=1;check=type-scale:sheet;nc=none;wait=4;picker=1;wait=1;check=type-scale:panel;wait=1" 50; done
# 0.3.61: 「同步到云端」 per folder. Unticked (default) keeps no cloud copy; ticked survives a restart and
# syncs both ways in the background; a chat in a folder whose big first sync still runs opens and answers at once.
[ ! -e $WS/lf-proj ] && echo "PASS local-first: an unticked folder keeps no cloud copy (only the chat's temporary copy)" || { echo "FAIL local-first: an unticked folder left $WS/lf-proj"; LF58FAIL=1; }
LC=/root/lf61/lf-cloud; rm -rf /root/lf61 $WS/lf-cloud; mkdir -p $LC/src; echo hello > $LC/lf-hello.txt; echo keep > $LC/src/keep.txt
CLOUD=0 PICK=$LC DATA_AS=lf61-cloud WIN=1440x900 run zh-light-lf61-cloud "lang=zh;theme=light;signin;connect;wait=3;ncnew;wait=2;nc=pick;wait=6;check=cloud-check:on;wait=2" 60
CLOUD=0 KEEP_DATA=1 PICK=$LC DATA_AS=lf61-cloud WIN=1440x900 run zh-light-lf61-cloud-restart "lang=zh;theme=light;signin;connect;wait=8;closetab;wait=1;closetab;wait=6;check=cloud-check:persist;wait=8" 90
[ -f $WS/lf-cloud/lf-hello.txt ] && [ -f $WS/lf-cloud/src/keep.txt ] && echo "PASS local-first: a ticked folder keeps a cloud copy (two-way sync) after a restart" || { echo "FAIL local-first: ticked folder not in the cloud: $(ls $WS/lf-cloud 2>&1 | head -3 | tr '\n' ' ')"; LF58FAIL=1; }
BG=/root/lf61/lf-big61; mkdir -p $BG; i=0; while [ $i -lt 1500 ]; do head -c 40000 /dev/urandom > $BG/f$i.bin; i=$((i+1)); done
CLOUD=0 PICK=$BG DATA_AS=lf61-big WIN=1440x900 run zh-light-lf61-big "lang=zh;theme=light;signin;connect;wait=3;picker=1;wait=1;click=#conv-pop .conv-add;wait=3;check=cloud-check:big:lf-big61;check=cloud-noerror;ncnew;wait=1;nc=last;check=chat-during-sync;check=cloud-noerror;wait=1" 110
# 0.3.67 P0 (a 7,109-file folder): a conversation never waits for a sync: a new chat and a chat
# reopened after a restart in a 7,200-file 「同步到云端」 folder answer within 10 s while the files keep arriving.
B7=/root/lf67/lf-big67; mkdir -p $B7/src; i=0; while [ $i -lt 7200 ]; do head -c 3000 /dev/urandom > $B7/src/f$i.txt; i=$((i+1)); done; echo top > $B7/README.md
CLOUD=0 PICK=$B7 DATA_AS=lf67-big WIN=1440x900 run zh-light-lf67-big "lang=zh;theme=light;signin;connect;wait=3;picker=1;wait=1;click=#conv-pop .conv-add;wait=3;check=cloud-check:big:lf-big67;ncnew;wait=1;nc=last;check=chat-during-sync:lf-big67;wait=1" 110
CLOUD=0 KEEP_DATA=1 DATA_AS=lf67-big WIN=1440x900 run zh-light-lf67-reopen "lang=zh;theme=light;signin;connect;wait=1;sessions=show;click=#sessions-view .session-item .session-open;check=chat-during-sync:lf-big67;wait=1" 60
# 0.3.68 P0 (picker said Opus, the gateway got the node default): a conversation started on the node default, the
# picker then set to Opus while it was closed: reopened, the agent is started with that model and the picker shows it.
rm -f /home/$U/claude-args.txt
CLOUD=0 DATA_AS=m68 WIN=1440x900 run zh-light-model68 "lang=zh;theme=light;signin;connect;wait=3;ncnew;wait=1;nc=none;wait=4;closetab;wait=1;pick=claude-opus-4-5;wait=1;sessions=show;click=#sessions-view .session-item .session-open;wait=5;check=model-shown:claude-opus-4-5;wait=1" 60
M68=$(tail -1 /home/$U/claude-args.txt 2>/dev/null || true)
case "$M68" in *"--model claude-opus-4-5"*) grep -q "ui: CHECK model-shown:claude-opus-4-5 PASS" $E/app-zh-light-model68.log && echo "PASS model68: reopened with the picked model (args: $M68) and the picker shows it" || { echo "FAIL model68: picker $(grep -ao 'model-shown {[^}]*}' $E/app-zh-light-model68.log | tail -1)"; FAIL=1; };; *) echo "FAIL model68: agent args [$M68]"; FAIL=1;; esac
for c in zh-light-lf67-big zh-light-lf67-reopen; do grep -q "ui: CHECK chat-during-sync:lf-big67 PASS" $E/app-$c.log && echo "PASS sync-never-blocks $c: $(grep -ao 'chat-during-sync {[^}]*}[^}]*}' $E/app-$c.log | head -1 | cut -c1-200)" || { echo "FAIL sync-never-blocks $c: $(grep -ao 'chat-during-sync {.*' $E/app-$c.log | head -1 | cut -c1-200)"; FAIL=1; }; done
rm -rf /root/lf67 $WS/lf-big67
rm -rf /root/lf61 $WS/lf-big61
# 0.3.61: the model picked last stays selected (restart, new chat); a model the node dropped falls back
# to the node default with one line.
CLOUD=0 DATA_AS=lf61-model WIN=1440x900 run zh-light-lf61-model "lang=zh;theme=light;signin;connect;wait=3;ncnew;wait=1;nc=none;wait=4;pick=claude-opus-4-5;wait=2" 40
CLOUD=0 KEEP_DATA=1 DATA_AS=lf61-model WIN=1440x900 run zh-light-lf61-model-restart "lang=zh;theme=light;signin;connect;wait=3;ncnew;wait=1;nc=none;wait=4;check=model-kept:claude-opus-4-5;check=model-gone;wait=1" 50
# 0.3.63: the sidebar menu and the inline rename stay open for 30 s with output and polls running;
# 同步到云端 ticks with one click while the conversation runs, stays ticked after a restart, no error box during a big sync.
WIN=1440x900 run zh-light-lf63-hold "lang=zh;theme=light;signin;connect;wait=3;open=claude;wait=3;open=claude;wait=3;sessions=show;wait=1;check=menu-hold;wait=1;check=rename-hold;wait=1" 100
# A user from before 0.3.58 with a whole-workspace conversation: the switch turned itself on (nothing disappears).
CLOUD=auto KEEP_DATA=1 DATA_AS=zh-light-return CENTRE_OVERRIDE=18803 WIN=1440x900 run zh-light-lf58-auto "lang=zh;theme=light;cloudauto;signin;wait=3;check=lf-cloud-auto;wait=1" 30
for c in zh-light-lf58-new:nc-sheet zh-light-lf58-new:lf-scratch zh-light-lf58-new:lf-default-ui zh-light-lf58-new:lf-settings en-light-lf58-new:lf-scratch en-light-lf58-new:lf-default-ui vi-light-lf58-new:lf-scratch zh-light-lf58-local:lf-new-local zh-light-lf58-local:lf-files zh-light-lf58-last:nc-last zh-light-lf58-last:lf-new-local zh-light-lf58-auto:lf-cloud-auto zh-light-lf58-rebind:seat-rebind zh-light-lf60-rebindf-before:lf-add zh-light-lf60-rebindf:seat-rebind-folder zh-light-lf61-switch:switch-rapid zh-light-lf61-switch:old-chat-gone zh-light-lf61-clean:type-scale:clean en-light-lf61-clean:type-scale:clean zh-light-lf61-panel:type-scale:panel en-light-lf61-panel:type-scale:panel zh-light-lf61-panel:type-scale:sheet zh-light-lf61-cloud:cloud-check:on zh-light-lf61-cloud-restart:cloud-check:persist zh-light-lf61-big:cloud-check:big:lf-big61 zh-light-lf61-big:chat-during-sync zh-light-lf61-model-restart:model-kept:claude-opus-4-5 zh-light-lf61-model-restart:model-gone zh-light-lf63-hold:menu-hold zh-light-lf63-hold:rename-hold zh-light-lf61-big:cloud-noerror; do
  n=${c%%:*}; k=${c#*:}
  grep -q "ui: CHECK $k PASS" $E/app-$n.log && echo "PASS local-first $n: $k" || { echo "FAIL local-first $n: $k ($(grep -a "$k " $E/app-$n.log | tail -1 | cut -c1-200))"; LF58FAIL=1; }
done
grep -q "^/home/$U/.openwises/scratch/s[0-9a-z]*$" /home/$U/claude-cwd.txt && echo "PASS local-first: a chat without a folder ran in its own scratch folder on the node" || { echo "FAIL local-first scratch cwd: $(tail -3 /home/$U/claude-cwd.txt | tr '\n' ' ')"; LF58FAIL=1; }
[ -n "$(find /home/$U/.openwises/scratch -name 'e2e_drop.pdf' -size +4M 2>/dev/null | head -1)" ] && grep -q "ui: CHECK drop-pdf PASS" $E/app-zh-light-lf58-new.log && echo "PASS local-first: a PDF dropped on a chat without a folder went into its scratch folder" || { echo "FAIL local-first drop: $(grep -ao 'drop-pdf {[^}]*}' $E/app-zh-light-lf58-new.log | tail -1)"; LF58FAIL=1; }
NEWC=$(find /home/$U/.openwises -newer $E/lf58-mark -name '*.owc' 2>/dev/null | head -3)
[ -z "$NEWC" ] && echo "PASS local-first: nothing (chats, conversation list) was written to the cloud workspace" || { echo "FAIL local-first: cloud writes $NEWC"; LF58FAIL=1; }
NEWW=$(find $WS -newer $E/lf58-mark ! -path "$WS/.ow-live*" ! -path "$WS/.openwises*" ! -path "$WS/lf-cloud*" ! -path "$WS/lf-big61*" ! -path "$WS" 2>/dev/null | head -3)
[ -z "$NEWW" ] && echo "PASS local-first: ~/workspace untouched (only the temporary .ow-live copy)" || { echo "FAIL local-first: workspace changed $NEWW"; LF58FAIL=1; }
FAIL=${LF58FAIL:-0}
if [ -z "${ONLY:-}" ] || case " $ONLY " in *" zh-light-proxy-down "*) true;; *) false;; esac; then
  PDLOG=$E/data-zh-light-proxy-down/com.openwises.desktop/desktop.log
  grep -q "proxy 127.0.0.1:$DEAD_PORT is not running; direct" $PDLOG && echo "PASS zh-light-proxy-down: dead proxy skipped, direct at once" || { echo "FAIL zh-light-proxy-down: no direct fallback logged"; FAIL=1; }
  grep -q "channel open 127.0.0.1 /c" $E/channel.log && echo "PASS zh-light-proxy-down: node channel used" || { echo "FAIL zh-light-proxy-down: node channel not used"; FAIL=1; }
fi
# Built-in client as an ssh -T stand-in (folder sync, forwards): pinned key from the app's known_hosts.
KHN=$E/data-zh-light-claude/com.openwises.desktop/ssh_known_hosts
if "$APP" --native-ssh -T -o "UserKnownHostsFile=$KHN" -o "HostKeyAlias=[127.0.0.1]:$SSHD_PORT" -i $H/.ssh/id_openwises -p $SSHD_PORT -l $U -- 127.0.0.1 echo native-ok 2>/dev/null | grep -q native-ok; then echo "PASS built-in ssh child (--native-ssh) with the pinned key"; else echo "FAIL --native-ssh"; FAIL=1; fi
printf '[127.0.0.1]:%s ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n' $SSHD_PORT > $E/kh-wrong
if "$APP" --native-ssh -T -o "UserKnownHostsFile=$E/kh-wrong" -i $H/.ssh/id_openwises -p $SSHD_PORT -l $U -- 127.0.0.1 echo native-ok 2>/dev/null | grep -q native-ok; then echo "FAIL built-in ssh accepted a wrong host key"; FAIL=1; else echo "PASS built-in ssh refuses a wrong host key"; fi
[ "${OW_SSH:-}" = native ] && { grep -q "ssh mode = built-in" $E/data-zh-light-claude/com.openwises.desktop/desktop.log 2>/dev/null && echo "PASS connect used the built-in client" || { echo "FAIL connect did not use the built-in client"; FAIL=1; }; }
# Windows fallback path: ssh through the app as ProxyCommand (stdio bridge, no local socket in ssh).
if ssh -F /dev/null -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -i $H/.ssh/id_openwises -p $SSHD_PORT -o "ProxyCommand=\"$APP\" --stdio-bridge %p" $U@127.0.0.1 echo stdio-bridge-ok 2>/dev/null | grep -q stdio-bridge-ok; then echo "PASS ssh through the app as ProxyCommand (stdio bridge)"; else echo "FAIL stdio bridge"; FAIL=1; fi
# 0.3.39: a permission mode picked WHILE the Claude tab waits for the first sync is the one it starts with (one launch).
L=$(grep -a "term Claude" $OUT/app-en-dark-project-perm-during.log 2>/dev/null); [ "$(printf "%s\n" "$L" | grep -c "term Claude")" = 1 ] && printf "%s" "$L" | grep -q "bypassPermissions" && echo "PASS permission picked during the first-sync wait: exactly one process, --permission-mode bypassPermissions" || { echo "FAIL permission picked during the first-sync wait: $(printf "%s" "$L" | grep -o "permission=[^ ]*" | tr '\n' '|')"; FAIL=1; }
# 0.3.39 (owner flow): a model picked WHILE the tab waits for the first sync is the one that starts (one launch).
for N in "" 2 3 4 5; do L=$(grep -a "term Codex" $OUT/app-en-dark-project-during$N.log 2>/dev/null); [ "$(printf "%s\n" "$L" | grep -c "term Codex")" = 1 ] && printf "%s" "$L" | grep -q "gpt-6.1-sol" && echo "PASS model picked during the first-sync wait: exactly one process, gpt-6.1-sol (run $N)" || { echo "FAIL model picked during the first-sync wait: $(printf "%s" "$L" | grep -o "model=[^ ]*" | tr '\n' '|')"; FAIL=1; }; done
grep -a "term Codex" $OUT/app-en-dark-project.log 2>/dev/null | grep -q "gpt-6.1-sol" && grep -qx -- "resume 0199a3f2-7c1e-7d30-9b2a-6f1d2e3c4b5a --model gpt-6.1-sol" /home/owtest/codex-args.txt 2>/dev/null && echo "PASS model switch resumes this tab conversation by id: codex resume <id> --model gpt-6.1-sol" || { echo "FAIL model switch: $(cat /home/owtest/codex-args.txt 2>/dev/null)"; FAIL=1; }
grep -a "term Codex" $OUT/app-en-dark-project.log 2>/dev/null | head -1 | grep -q "gpt-6.1-terra" && echo "PASS project Codex launch got --model gpt-6.1-terra" || { echo "FAIL project Codex model: $(cat /home/owtest/codex-args.txt 2>/dev/null)"; FAIL=1; }
[ -f $WS/my-project/src/index.js ] && [ ! -e $WS/my-project/node_modules ] && [ ! -e $WS/my-project/logs ] && echo "PASS project synced to the workspace; node_modules and .gitignore entries skipped" || { echo "FAIL project sync"; FAIL=1; }
if [ -f $E/data-zh-light-bad-link/com.openwises.desktop/sign-in.json ]; then echo "FAIL a foreign link started a sign-in"; FAIL=1; else echo "PASS a link to a non-OpenWises site is ignored (no sign-in started)"; fi
sh "$HERE/check-lang-labels.sh" || FAIL=1
N=$(cat $E/data-*/com.openwises.desktop/desktop.log 2>/dev/null | grep -c "edge probes:" || true); echo "INFO edge probe lines in app logs: ${N:-0} (the fixture has no relay routes, so probe rounds may not run here)"
for c in "zh-light-assign-seat:assign-seat" "en-light-assign-seat-look:assign-seat:look" "vi-light-assign-seat-look:assign-seat:look" "lo-light-assign-seat-look:assign-seat:look" "zh-light-local-first:lf-add" "zh-light-local-first:lf-back" "zh-light-local-first:lf-end" "zh-light-assign-only:plan-assign-only" "en-light-assign-only:plan-assign-only" "vi-light-assign-only:plan-assign-only" "th-light-assign-only:plan-assign-only" "lo-light-assign-only:plan-assign-only" "zh-light-panel-local:panel-local" "zh-light-panel-local:panel-claude" "en-light-panel-local:panel-local" "en-light-panel-local:panel-claude" "zh-light-pop-outside:pop-outside" "en-dark-pop-outside:pop-outside" "zh-light-conv-rename:conv-rename" "zh-light-conv-rename-restart:conv-name-persist" "zh-light-conv-rename-row:conv-rename-open:row" "en-light-conv-rename-row:conv-rename-open:row" "vi-light-conv-rename-row:conv-rename-open:row" "th-light-conv-rename-row:conv-rename-open:row" "zh-dark-conv-rename-tab:conv-rename-open:tab" "de-dark-conv-rename-tab:conv-rename-open:tab" "zh-light-route-switch:route-switch" "zh-light-web-auth:web-auth" "zh-light-web-auth:web-preview" "zh-light-desk-look:desk-look" "zh-light-old-copy:old-copy" "en-light-old-copy:old-copy" "vi-light-old-copy:old-copy" "zh-light-bad-name:bad-name" "zh-light-copy-clean:copy-clean" "zh-light-revoked:revoked-switch" "en-light-revoked:revoked-switch" "zh-light-multinode:nc-pop" "zh-light-multinode:nc-noseat" "en-light-multinode:nc-noseat" "vi-light-multinode:nc-noseat" "zh-light-multinode:one-click" "zh-light-multinode:back-home" "zh-light-multinode:ended-seat" "en-light-multinode:nc-pop" "en-light-multinode:one-click" "en-light-multinode:back-home" "en-light-multinode:ended-seat" "vi-light-multinode:nc-pop" "vi-light-multinode:one-click" "vi-light-multinode:ended-seat" "zh-light-cards-8:nc-pop" "en-light-cards-8:nc-pop" "vi-light-cards-8:nc-pop" "zh-light-user-city:city-lang" "en-light-user-city:city-lang" "zh-light-file-ops:file-ops" "zh-light-sync-del:sync-del" "zh-light-seat-auto:seat-auto" "zh-light-codex-route:codex-route" "zh-light-seat-switch:seat-switch" "en-light-seat-banner:seat-banner" "zh-light-ptysize-big:pty-size" "zh-light-ptysize-2nd:pty-size" "zh-light-ptysize-late:pty-size" "zh-light-ime-first:ime-first" "zh-light-holder-restart:holder-reattach" "zh-light-punct:punct-keys" "en-light-punct:punct-burst" "zh-light-rm-blocked:rm-blocked" "zh-light-rm-idle:rm-idle" "zh-light-rm-idle:rm-restore" "zh-light-local-autosync:local-autosync" "zh-light-modelfit-1024x700:model-fit" "zh-light-modelfit-1280x800:model-fit" "en-light-modelfit-1024x700:model-fit" "en-light-modelfit-1280x800:model-fit" "vi-light-modelfit-1024x700:model-fit" "vi-light-modelfit-1280x800:model-fit" "fr-light-modelfit-1024x700:model-fit" "fr-light-modelfit-1280x800:model-fit" "de-light-modelfit-1024x700:model-fit" "de-light-modelfit-1280x800:model-fit" "es-light-modelfit-1024x700:model-fit" "es-light-modelfit-1280x800:model-fit" "id-light-modelfit-1024x700:model-fit" "id-light-modelfit-1280x800:model-fit" "th-light-modelfit-1024x700:model-fit" "th-light-modelfit-1280x800:model-fit" "lo-light-modelfit-1024x700:model-fit" "lo-light-modelfit-1280x800:model-fit" "sw-4-published:city-needed" "zh-light-sync-keeps:sync-keeps-conv" "zh-light-sync-keeps:sync-old-move" "zh-light-sync-keeps:sync-no-storm" "zh-light-sync-keeps:sync-reattach" "zh-light-https-drop:sync-reattach:links" "zh-light-termthemes:term-themes" "zh-light-desk-refit:desk-refit" "zh-light-help-tips:no-inline-help" "en-dark-help-tips:no-inline-help" "zh-light-ws-blocked:first-connect:25" "zh-light-ws-blocked:tab-time:shell:25" "zh-light-ws-blocked:tab-time:claude:30" "zh-light-ws-blocked:compat-hint" "en-light-ws-blocked:compat-hint" "zh-light-desk-guide:desk-guide" "en-dark-desk-guide:desk-guide" "zh-light-signin:bar-state:out" "en-dark-signin-bar:bar-state:out" "zh-light-no-nodes:bar-state:none" "en-dark-no-nodes:bar-state:none" "zh-light-user-close:bar-state:closed" "zh-light-twonodes:bar-state:opened" "zh-light-twonodes:bar-switch" "zh-light-twonodes:bar-reconnect" "zh-light-twonodes:bar-close" "en-dark-twonodes:bar-state:opened" "zh-light-newfrom:no-global-new" "zh-light-newfrom:new-from:browse:row" "zh-light-newfrom:new-from:settings:row" "zh-light-newfrom:new-from:browse:key" "zh-light-newfrom:new-from:settings:key" "zh-light-newfrom:new-from:mine:key" "zh-light-newfrom:conv-from:browse" "zh-light-newfrom:conv-from:settings" "zh-light-toggle:toggle-twice" "zh-light-role:role-switch" "zh-light-role-restart:role-persist" "zh-light-copykeys:copy-keys" "zh-light-enc:enc-ws" "zh-light-enc:enc-folder" "zh-light-enc:enc-tip" "zh-light-return:conv-return" "zh-light-return:node-return" "zh-light-return:back-conv" "zh-light-cjk:cjk-font" "zh-light-dockerr-wsl:docker-fix:wsl" "zh-light-dockerr-virt:docker-fix:virt" "zh-light-dockerr-license:docker-fix:license" "zh-light-dockerr-disk:docker-fix:disk" "zh-light-docker-start:docker-start" "zh-light-user-close:close-undo" "zh-light-user-close:close-stays" "zh-light-user-close:new-none" "zh-light-user-restart:closed-after-restart" "zh-light-user-restart:open-connects" "zh-light-user-restart:palette" "zh-light-slow:tab-time:shell:45" "zh-light-slow:tab-time:claude:45" "zh-light-slow:tab-time:shell:20" "zh-light-tree2:tree" "zh-light-subdetail:sub-detail" "zh-light-noderemove:remove-node" "zh-light-noderemove-again:removed-persist" "zh-light-noderemove-again:add-back" "zh-light-empty:empty-tree" "zh-light-billing:billing" "zh-light-deskon-1440:desk-on" "zh-light-nav-node:nav-node" "zh-light-close-all:close-all" "zh-light-barclear-1024x700:bar-clear" "zh-light-barclear-1280x800:bar-clear" "zh-light-barclear-1440x900:bar-clear" "zh-light-desk-sameseat-1280x800:desk-visible" "zh-light-desk-sameseat-1440x900:desk-visible" "zh-light-desk-keep:desk-keep" "zh-light-desk-esc:desk-extstop:esc" "zh-light-desk-esc2:desk-extstop:esc" "zh-light-desk-esc3:desk-extstop:esc" "zh-light-desk-esc4:desk-extstop:esc" "zh-light-desk-esc5:desk-extstop:esc" "zh-light-desk-esc6:desk-extstop:esc" "zh-light-desk-esc7:desk-extstop:esc" "zh-light-desk-esc8:desk-extstop:esc" "zh-light-desk-esc9:desk-extstop:esc" "zh-light-desk-esc10:desk-extstop:esc" "zh-light-desk-lock:desk-extstop:lock" "zh-light-desk-toggle:desk-toggle" "zh-light-desk1-1024x700:desk-visible" "zh-light-desk2-1024x700:desk-visible" "zh-light-desk1-1280x800:desk-visible" "zh-light-desk1-1440x900:desk-visible" "zh-light-desk2-1280x800:desk-visible" "zh-light-desk2-1440x900:desk-visible" "zh-light-proxy-down:first-connect:15" "en-light-proxy-down:first-connect:15" "zh-light-proxy-down:proxy-note" "en-light-proxy-down:proxy-note" "zh-light-cold-connect:cold:10" "zh-light-onenode:topbar-one" "zh-light-onenode-zero:topbar-zero" "zh-light-offline:centre-banner" "en-light-offline:centre-banner" "en-light-onenode-zero:topbar-zero" "en-dark-onenode:topbar-one" "zh-light-twonodes:topbar-two" "zh-dark-twonodes:topbar-two" "en-light-twonodes:topbar-two" "en-dark-twonodes:topbar-two" "zh-light-desk-auto:desk-on" "zh-light-desk-auto:desk-text:desk ok tools:12 shot:1280x800 click:ok" "zh-light-desk-ask:desk-text:desk ok tools:12 shot:1280x800 click:ok" "zh-light-desk-perm:desk-perm" "zh-light-desk-away:desk-call:click x=640 y=400|ok" "zh-light-desk-openurl:desk-call:open_url url=https://www.amazon.com|ok: opened in" "zh-light-desk-openurl:desk-call:open_url url=https://www.example.com profile=Personal|ok: opened in Google Chrome, profile" "zh-light-desk-openurl:desk-call:list_apps|ok: profiles=Work,Personal" "en-light-desk-focusblocked:desk-call:focus_app app=1Password|refused: Refused" "zh-light-desk-secure:desk-off" "en-light-desk-blocked:desk-text:desk refused: Refused: a banking" "zh-light-two-seats:seats:2" "en-light-two-seats:seats:2" "zh-light-two-seats-same:seats:2:1" "en-light-two-seats-same:seats:2:1" "zh-light-local-no_docker:local-state:no_docker" "zh-light-local-docker_off:local-state:docker_off" "zh-light-local-not_deployed:local-state:not_deployed" "zh-light-local-deploying:local-state:deploying" "zh-light-local-error:local-state:error" "zh-light-local-running:local-state:running" "zh-light-local-removed:local-state:removed" "zh-light-sharer-city:city-set" "zh-light-sharer-publish:plan-publish" "zh-light-foot:foot-height:121" "zh-light-foot-noemail:foot-height:121" "en-light-foot:foot-height:121" "zh-light-lag-connect:cold:10" "zh-light-pending-connect:cold:40" "zh-light-claude-exit:first-screen" "zh-light-multiline:multiline" "zh-light-hedge:first-screen:5" "zh-light-chips:chips" "zh-light-bottom-static:bottom-static:$((STREAM + 5))" "zh-light-ime-static:ime-static" "zh-light-ime-fast:ime-fast" "zh-light-ime-mac:ime-mac" "zh-light-cjk-gap:cjk-gap" "zh-dark-browse:node-region:AS" "zh-dark-browse:node-cards" "en-light-browse-nodes:node-cards" "zh-light-chips:chip-sent" "zh-light-session-sync:sessions:1/1/1" "zh-light-session-sync:sessions:1/0/0" "zh-light-session-sync:sessions:0/0/0" "zh-light-select-stays:select-stays" "zh-light-usage-match:usage-match" "zh-light-copy:copy-select" "en-light-noclip-settings:no-ellipsis" "zh-light-noclip-settings:no-ellipsis" "vi-light-noclip-settings:no-ellipsis" "fr-light-noclip-settings:no-ellipsis" "de-light-noclip-settings:no-ellipsis" "es-light-noclip-settings:no-ellipsis" "id-light-noclip-settings:no-ellipsis" "th-light-noclip-settings:no-ellipsis" "th-light-noclip:no-ellipsis" "th-light-workspace-1240x820:no-cjk" "th-dark-settings-760x900:no-cjk" "en-light-noclip:no-ellipsis" "zh-light-noclip:no-ellipsis" "vi-light-noclip:no-ellipsis" "fr-light-noclip:no-ellipsis" "de-light-noclip:no-ellipsis" "es-light-noclip:no-ellipsis" "id-light-noclip:no-ellipsis" "zh-light-shell-1240x820:slim-line" "zh-light-shell-760x900:slim-line" "zh-light-settings-sections:settings-sections" "vi-light-workspace-1240x820:no-cjk" "id-light-workspace-1240x820:no-cjk" "fr-light-workspace-1240x820:no-cjk" "de-light-workspace-1240x820:no-cjk" "es-light-workspace-1240x820:no-cjk" "vi-dark-settings-760x900:no-cjk" "fr-dark-settings-760x900:no-cjk" "de-dark-settings-760x900:no-cjk" "es-dark-settings-760x900:no-cjk" "id-dark-settings-760x900:no-cjk" "zh-light-claude-exit:clean-start" "zh-light-claude-exit:launch-enabled" "zh-light-settings:diag-default-on" "en-dark-nodehost:nodehost-en" "zh-light-settings:tap-silent" "zh-light-settings:no-test-mode" "zh-light-claude-exit:sonnet-first" "zh-light-claude-exit:no-prompt" "zh-light-claude-exit:agent-exited" "zh-light-portal-link:connected-sco_0123456789abcdef0123456789abcdef" "zh-light-empty-guide:guide-empty" "zh-light-empty-guide:free-line" "en-dark-empty-guide:free-line" "en-dark-empty-guide:guide-empty" "zh-light-guide-detail:guide-detail" "zh-light-project:claude-open" "zh-light-scrollback:first-line" "zh-light-scrollback:at-bottom" "zh-light-picker:picker-open" "en-dark-picker:picker-open" "zh-light-drawer:folder-panel" "en-dark-drawer:folder-panel" "zh-light-home-pick:home-pick" "vi-light-drawer:folder-panel" "zh-light-signin:no-english" "zh-light-signin:notice-zh" "zh-light-empty-guide:no-english"; do
  n=${c%%:*}; k=${c#*:}
  grep -q "ui: CHECK $k PASS" $E/app-$n.log && echo "PASS $n: $k" || { echo "FAIL $n: $k"; FAIL=1; }
done
# 0.3.38 desk fake-backend logs: moved out of the way BEFORE the click, back afterwards; one open per address.
DL=$E/desk-zh-light-desk-away.log
[ -f $DL ] && [ "$(grep -n -m1 '^away$' $DL | cut -d: -f1)" -lt "$(grep -n -m1 '^click ' $DL | cut -d: -f1)" ] 2>/dev/null && grep -q '^back$' $DL && echo "PASS desk: OpenWises in front moved out of the way, the click went through, then it came back" || { echo "FAIL desk away: $(tr '\n' '|' < $DL 2>/dev/null | head -c 200)"; FAIL=1; }
DL=$E/desk-zh-light-desk-openurl.log
[ "$(grep -c '^open_url https://www.amazon.com ' $DL 2>/dev/null)" = 1 ] && grep -q '^open_url https://www.example.com browser=Google Chrome profile=Profile 1$' $DL && echo "PASS desk: open_url opened once (and by profile folder)" || { echo "FAIL desk open_url: $(tr '\n' '|' < $DL 2>/dev/null | head -c 200)"; FAIL=1; }
DL=$E/desk-en-light-desk-focusblocked.log
! grep -q '^focus_app' $DL 2>/dev/null && echo "PASS desk: a blocked app is never focused" || { echo "FAIL desk focus blocked: $(tr '\n' '|' < $DL | head -c 200)"; FAIL=1; }
KH=$E/data-zh-light-claude/com.openwises.desktop/ssh_known_hosts
grep -q "^\[127.0.0.1\]:$SSHD_PORT ssh-ed25519 " "$KH" && echo "PASS pinned host key stored in the app known_hosts" || { echo "FAIL known_hosts"; FAIL=1; }
[ "$(stat -c %a "$KH")" = 600 ] && echo "PASS known_hosts mode 600" || { echo "FAIL known_hosts mode"; FAIL=1; }
TOK=$E/data-zh-light-claude/com.openwises.desktop/sign-in.json
grep -q owdr_ "$TOK" && [ "$(stat -c %a "$TOK")" = 600 ] && echo "PASS sign-in stored (no keychain service in the container: owner-only file)" || { echo "FAIL sign-in storage"; FAIL=1; }
grep -q "id_openwises" $E/app-*.log && { echo "FAIL private key path leaked to log"; FAIL=1; } || echo "PASS no key paths in app logs"
[ ! -e $H/.ssh/known_hosts ] && echo "PASS user's ~/.ssh/known_hosts untouched" || { echo "FAIL user known_hosts written"; FAIL=1; }
head -c 7 $WS/my-project/.env 2>/dev/null | grep -q OWENC1 && ! grep -q e2e-secret-value $WS/my-project/.env && [ -f $WS/my-project/src/index.js ] && grep -q console $WS/my-project/src/index.js && echo "PASS 加密: .env sealed in the cloud (OWENC1), other files plain" || { echo "FAIL encryption: $(head -c 40 $WS/my-project/.env 2>/dev/null | od -c | head -2)"; FAIL=1; }
grep -qx -- "--permission-mode plan" /home/owtest/claude-args.txt 2>/dev/null && echo "PASS 权限模式: Claude relaunched with --permission-mode plan" || { echo "FAIL permission mode: $(cat /home/owtest/claude-args.txt 2>/dev/null | tail -3)"; FAIL=1; }
mkdir -p "$OUT/logs" && cp $E/app-*.log "$OUT/logs/" 2>/dev/null || true
for d in $E/data-*; do [ -f $d/com.openwises.desktop/desktop.log ] && cp $d/com.openwises.desktop/desktop.log "$OUT/logs/$(basename $d).desktop.log"; done
kill $CENTRE_PID $CENTRE2_PID $XVFB 2>/dev/null || true; kill "$(cat $E/sshd/pid)" 2>/dev/null || true
ls -la "$OUT"
exit $FAIL
