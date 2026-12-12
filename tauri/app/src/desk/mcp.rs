//! The 本机操作 MCP server (newline-delimited JSON-RPC 2.0, the MCP stdio framing). The node's
//! shim relays the agent's stdio to a unix socket that sshd forwards back to this app, so the
//! server runs here, beside the screen it describes.
use serde_json::{json, Value};

pub const SERVER: &str = "ow_desk";

pub fn tools() -> Value {
    let xy = |extra: Value| { let mut p = json!({"x": {"type": "integer", "description": "x in screenshot pixels"}, "y": {"type": "integer", "description": "y in screenshot pixels"}}); if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) { o.extend(e.clone()); } p };
    json!([
        {"name": "screenshot", "description": "Take a screenshot of the user's screen (at most 1280 px wide). Coordinates for the other tools are pixels of this image.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "click", "description": "Click at a point of the last screenshot.", "inputSchema": {"type": "object", "properties": xy(json!({"button": {"type": "string", "enum": ["left", "right", "middle"]}, "double": {"type": "boolean"}})), "required": ["x", "y"]}},
        {"name": "move", "description": "Move the mouse pointer.", "inputSchema": {"type": "object", "properties": xy(json!({})), "required": ["x", "y"]}},
        {"name": "type", "description": "Type text into the focused field (never into password fields).", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}},
        {"name": "key", "description": "Press a key combination such as enter, tab, cmd+c or ctrl+shift+t.", "inputSchema": {"type": "object", "properties": {"keys": {"type": "string"}}, "required": ["keys"]}},
        {"name": "scroll", "description": "Scroll at a point; dy > 0 scrolls down, dx > 0 right (lines).", "inputSchema": {"type": "object", "properties": xy(json!({"dx": {"type": "integer"}, "dy": {"type": "integer"}})), "required": ["x", "y"]}},
        {"name": "wait", "description": "Wait a number of milliseconds (at most 30000).", "inputSchema": {"type": "object", "properties": {"ms": {"type": "integer"}}}},
        // 0.3.38: whole apps, windows and web pages in one step (preferred over pixel clicks).
        {"name": "list_apps", "description": "List the open windows front to back: app, title, whether it is in front / visible / minimized / on the current desktop, and the browser profile of browser windows; plus each browser's profiles. Use it before switching apps or opening pages.", "inputSchema": {"type": "object", "properties": {}}},
        {"name": "focus_app", "description": "Bring a running app's window to the front (switching to its desktop if needed). Optional title: part of the window title, to pick one window (e.g. a browser profile's window).", "inputSchema": {"type": "object", "properties": {"app": {"type": "string", "description": "App name as shown by list_apps"}, "title": {"type": "string"}}, "required": ["app"]}},
        {"name": "open_url", "description": "Open a web address (http/https) in a new tab. Without browser/profile: the front-most browser window. With profile (the display name, e.g. Work): that browser profile; with browser: that browser (safari, chrome, edge, firefox, brave). Returns the browser, profile and window used.", "inputSchema": {"type": "object", "properties": {"url": {"type": "string"}, "browser": {"type": "string", "enum": ["default", "safari", "chrome", "edge", "firefox", "brave"]}, "profile": {"type": "string"}}, "required": ["url"]}},
        {"name": "open_app", "description": "Start (or bring to the front) an app by its name, e.g. Notes, TextEdit, Calculator, Notepad.", "inputSchema": {"type": "object", "properties": {"app": {"type": "string"}}, "required": ["app"]}},
        {"name": "window", "description": "Focus, maximize (fill the screen's usable area), restore or minimize a window, or move it to the current desktop. Without app: the window in front.", "inputSchema": {"type": "object", "properties": {"action": {"type": "string", "enum": ["focus", "maximize", "restore", "minimize", "move-to-current-desktop"]}, "app": {"type": "string"}, "title": {"type": "string", "description": "part of the window title"}}, "required": ["action"]}}
    ])
}

/// What a tool call returns: text, or a PNG screenshot plus its size line.
pub enum Out { Text(String), Image { png_b64: String, note: String }, Error(String) }

pub fn result(o: Out) -> Value {
    match o {
        Out::Text(t) => json!({"content": [{"type": "text", "text": t}]}),
        Out::Image { png_b64, note } => json!({"content": [{"type": "image", "data": png_b64, "mimeType": "image/png"}, {"type": "text", "text": note}]}),
        Out::Error(t) => json!({"content": [{"type": "text", "text": t}], "isError": true}),
    }
}

/// One request line -> the reply line (None for notifications). `call` runs a tool.
pub async fn handle<F, Fut>(line: &str, call: F) -> Option<Value>
where F: FnOnce(String, Value) -> Fut, Fut: std::future::Future<Output = Out> {
    let Ok(req) = serde_json::from_str::<Value>(line) else {
        return Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}}));
    };
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let id = id?; // notifications (initialized, cancelled) get no reply
    let reply = |r: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": r}));
    match method {
        "initialize" => {
            let v = req.pointer("/params/protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-06-18").to_string();
            reply(json!({"protocolVersion": v, "capabilities": {"tools": {}}, "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS}))
        }
        "ping" => reply(json!({})),
        "tools/list" => reply(json!({"tools": tools()})),
        "tools/call" => {
            let name = req.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let args = req.pointer("/params/arguments").cloned().unwrap_or(json!({}));
            reply(result(call(name, args).await))
        }
        _ => Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}})),
    }
}

/// What a tool call gets while 本机操作 is off for the conversation (also the app's own refusal).
pub const OFF: &str = "Computer control is off for this conversation. Ask the user to click the Computer control (本机操作) button in the bar below this conversation to allow it.";

/// 0.3.36: the node-side MCP server for Claude. It answers initialize / tools/list itself (so Claude
/// can start with it attached while 本机操作 is off) and relays each tools/call over a fresh
/// connection to the forwarded unix socket; no socket (off) -> the OFF line. Runs with `python3 -I`.
const SHIM_T: &str = r#"import json, socket, sys
SOCK = sys.argv[1]
TOOLS = json.loads(r'''__TOOLS__''')
OFF = "__OFF__"
INSTR = "__INSTR__"
def send(o):
    sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def relay(line):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        s.connect(SOCK)
    except OSError:
        return None
    try:
        s.sendall(line.encode() + b"\n")
        buf = b""
        while not buf.endswith(b"\n"):
            b = s.recv(1 << 20)
            if not b: break
            buf += b
        return buf.decode() if buf else None
    finally:
        s.close()
while True:
    line = sys.stdin.readline()
    if not line: break
    line = line.strip()
    if not line: continue
    try: req = json.loads(line)
    except ValueError: continue
    rid = req.get("id"); m = req.get("method", "")
    if rid is None: continue
    if m == "initialize":
        v = (req.get("params") or {}).get("protocolVersion") or "2025-06-18"
        send({"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": v, "capabilities": {"tools": {}}, "serverInfo": {"name": "ow_desk", "version": "__VER__"}, "instructions": INSTR}})
    elif m == "ping":
        send({"jsonrpc": "2.0", "id": rid, "result": {}})
    elif m == "tools/list":
        send({"jsonrpc": "2.0", "id": rid, "result": {"tools": TOOLS}})
    elif m == "tools/call":
        r = relay(line)
        if r:
            sys.stdout.write(r if r.endswith("\n") else r + "\n"); sys.stdout.flush()
        else:
            send({"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": OFF}], "isError": True}})
    else:
        send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "method not found"}})
"#;

pub const INSTRUCTIONS: &str = "Operate the user's own computer. Prefer the app tools over pixel clicks: list_apps to see the open windows and browser profiles, focus_app / open_app to switch to or start an app, open_url to open a web page (by default a new tab in the front-most browser window; use the browser profile the user named and ask if it is unclear), window to focus, maximize, restore or minimize a window or bring it to the current desktop. Use screenshot and then click / type / key / scroll on its pixel coordinates only for work inside a page or app; maximize a small browser window before working inside it. Always tell the user which app, window and profile you used. Each action may need the user's approval. Banking, payment and password apps are blocked; never type passwords. Works only while the user has turned on Computer control (本机操作) for this conversation.";

/// The shim text for the node (tool list and texts filled in).
pub fn shim() -> String {
    SHIM_T.replace("__TOOLS__", &tools().to_string()).replace("__OFF__", OFF).replace("__INSTR__", INSTRUCTIONS).replace("__VER__", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn speaks_mcp() {
        let r = handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#, |_, _| async { Out::Text(String::new()) }).await.unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], SERVER);
        assert!(handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, |_, _| async { Out::Text(String::new()) }).await.is_none());
        let l = handle(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, |_, _| async { Out::Text(String::new()) }).await.unwrap();
        let names: Vec<&str> = l["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["screenshot", "click", "move", "type", "key", "scroll", "wait", "list_apps", "focus_app", "open_url", "open_app", "window"]);
        // every listed tool parses (the shim and the policy agree on the names)
        for n in &names { assert_ne!(crate::desk::policy::parse(n, &json!({})), Err("tool"), "{n}"); }
        let c = handle(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"click","arguments":{"x":1,"y":2}}}"#,
            |n, a| async move { Out::Text(format!("{n} {}", a["x"])) }).await.unwrap();
        assert_eq!(c["result"]["content"][0]["text"], "click 1");
        let e = handle(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"x"}}"#, |_, _| async { Out::Error("no".into()) }).await.unwrap();
        assert_eq!(e["result"]["isError"], true);
        assert_eq!(handle("{", |_, _| async { Out::Text(String::new()) }).await.unwrap()["error"]["code"], -32700);
    }
}
