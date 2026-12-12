#!/usr/bin/env python3
# e2e only: stands in for Claude Code's MCP client. Reads --mcp-config from the stub CLI's
# arguments, starts the configured server (the node relay), and runs a few tool calls.
#   desk-client.py "<stub args>" <scenario: shot | type | call "<tool> k=v ...">
import json, subprocess, sys

args = sys.argv[1].split()
if "--mcp-config" not in args:
    print("desk error: no --mcp-config"); sys.exit(0)
cfg = json.load(open(args[args.index("--mcp-config") + 1]))
srv = cfg["mcpServers"]["ow_desk"]
p = subprocess.Popen([srv["command"]] + srv["args"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
n = 0
def rpc(method, params=None, note=False):
    global n
    msg = {"jsonrpc": "2.0", "method": method}
    if params is not None: msg["params"] = params
    if not note: n += 1; msg["id"] = n
    p.stdin.write((json.dumps(msg) + "\n").encode()); p.stdin.flush()
    if note: return None
    line = p.stdout.readline()
    if not line: raise SystemExit("desk error: relay closed")
    return json.loads(line)
def call(name, a):
    r = rpc("tools/call", {"name": name, "arguments": a})["result"]
    return r
try:
    init = rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}})
    rpc("notifications/initialized", note=True)
    tools = rpc("tools/list")["result"]["tools"]
    scen = sys.argv[2] if len(sys.argv) > 2 else "shot"
    if scen == "call":
        # 0.3.38: one tool call; numbers become integers. Prints "desk call <tool>: ok|refused: <text>".
        parts = sys.argv[3].split()
        a = {}
        for kv in parts[1:]:
            k, _, v = kv.partition("=")
            a[k] = int(v) if v.lstrip("-").isdigit() else v
        r = call(parts[0], a)
        t = " ".join(c.get("text", "") for c in r["content"] if c["type"] == "text")
        try:
            j = json.loads(t)
            t = "profiles=" + ",".join(p for b in j.get("browsers", []) for p in b.get("profiles", [])) + " windows=%d" % len(j.get("windows", []))
        except ValueError:
            pass
        print("desk call %s: %s%s" % (parts[0], "refused: " if r.get("isError") else "ok: ", t[:160]))
    elif scen == "type":
        r = call("type", {"text": "hello"})
        t = " ".join(c.get("text", "") for c in r["content"] if c["type"] == "text")
        print(("desk refused: " if r.get("isError") else "desk typed: ") + t[:80])
    else:
        r = call("screenshot", {})
        if r.get("isError"):
            print("desk refused: " + r["content"][0]["text"][:80])
        else:
            note = [c["text"] for c in r["content"] if c["type"] == "text"][0]
            c = call("click", {"x": 640, "y": 400})
            print("desk ok tools:%d shot:%s click:%s" % (len(tools), note.split()[-1], "ok" if not c.get("isError") else "refused"))
except SystemExit as e:
    print(str(e))
except Exception as e:
    print("desk error: %s" % e)
p.stdin.close(); p.wait(timeout=5)
