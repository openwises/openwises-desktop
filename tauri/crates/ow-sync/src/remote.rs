//! The cloud side of a sync pair: a JSON-lines RPC client for agent.py.
//! The agent is streamed through a one-line bootstrap, so nothing has to be
//! pre-installed on the workspace except python3. Transports:
//!   ssh_transport()      -> the system OpenSSH client with the caller's
//!                           hardened arguments (BatchMode: never prompts,
//!                           never accepts a changed host key)
//!   loopback_transport() -> the same agent as a local child process (tests)

use crate::error::{Result, SyncError};
use crate::local::{check_rel, sha256_hex};
use crate::reconcile::{Entry, LargeFile};
use base64::Engine as _;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Notify};

pub const AGENT_SOURCE: &[u8] = include_bytes!("../agent/agent.py");
pub const AGENT_VERSION: u64 = 1;
/// File bytes per request. Small enough that one request does not hold the
/// connection for long (terminal echo shares it; speed batch 4).
const CHUNK: usize = 128 * 1024;
/// 0.3.46: uploads go in 1 MiB pieces: each piece waits for its reply, so on a
/// 100-200 ms link 128 KiB pieces alone held a first upload near 1 MB/s.
const PUT_CHUNK: usize = 1024 * 1024;

macro_rules! bootstrap {
    () => {
        r#"import sys;n=int(sys.stdin.buffer.readline());exec(compile(sys.stdin.buffer.read(n),"openwises-sync-agent","exec"))"#
    };
}
/// No single quotes: it is passed inside '...' to the remote POSIX shell.
pub const BOOTSTRAP: &str = bootstrap!();
pub const AGENT_COMMAND: &str = concat!("python3 -u -c '", bootstrap!(), "'");

/// Starts one agent process; the child must have piped stdin/stdout/stderr.
pub type Transport = Arc<dyn Fn() -> std::io::Result<Child> + Send + Sync>;

fn piped(mut cmd: Command) -> std::io::Result<Child> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.spawn()
}

/// `args` are complete (the caller appends AGENT_COMMAND as the last one).
pub fn ssh_transport(ssh_path: PathBuf, args: Vec<String>) -> Transport {
    Arc::new(move || {
        let mut cmd = Command::new(&ssh_path);
        cmd.args(&args);
        piped(cmd)
    })
}

pub fn loopback_transport(python: &str) -> Transport {
    let python = python.to_string();
    Arc::new(move || {
        let mut cmd = Command::new(&python);
        cmd.args(["-u", "-c", BOOTSTRAP]);
        piped(cmd)
    })
}

/// Plain SSH target for `ssh_args` (stand-alone use and tests).
#[derive(Clone, Debug, Default)]
pub struct SshTarget {
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub identity_file: Option<String>,
    pub extra_args: Vec<String>,
}

/// Arguments for `ssh` that never prompt, ending with host and AGENT_COMMAND.
pub fn ssh_args(t: &SshTarget) -> Result<Vec<String>> {
    if t.host.is_empty() || t.host.starts_with('-') || t.host.chars().any(char::is_whitespace) {
        return Err(SyncError::new("BAD_HOST", "invalid SSH host"));
    }
    let mut a: Vec<String> = ["-T", "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-o", "ConnectTimeout=15"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(p) = t.port {
        a.push("-p".into());
        a.push(p.to_string());
    }
    if let Some(i) = &t.identity_file {
        a.push("-i".into());
        a.push(i.clone());
    }
    if let Some(u) = &t.user {
        a.push("-l".into());
        a.push(u.clone());
    }
    a.extend(t.extra_args.iter().cloned());
    a.push(t.host.clone());
    a.push(AGENT_COMMAND.to_string());
    Ok(a)
}

pub fn classify_stderr(text: &str) -> &'static str {
    let t = text.to_lowercase();
    if t.contains("host key verification failed") || t.contains("remote host identification has changed") {
        return "HOSTKEY";
    }
    if t.contains("permission denied") || t.contains("publickey") || t.contains("too many authentication failures") {
        return "AUTH";
    }
    if t.contains("python3: not found") || t.contains("python3: command not found") {
        return "NO_PYTHON";
    }
    if let Some(i) = t.find("no such file or directory") {
        let line_end = t[i..].find('\n').map(|n| i + n).unwrap_or(t.len());
        if t[i..line_end].contains("python3") {
            return "NO_PYTHON";
        }
    }
    "OFFLINE"
}

type Pending = oneshot::Sender<Result<Value>>;
type OnChange = Arc<dyn Fn() + Send + Sync>;
type OnClose = Box<dyn FnOnce(SyncError) + Send>;

pub struct RemoteReplica {
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
    pending: Mutex<HashMap<u64, Pending>>,
    next_id: AtomicU64,
    closed: AtomicBool,
    close_error: Mutex<Option<SyncError>>,
    on_change: Mutex<Option<OnChange>>,
    on_close: Mutex<Option<OnClose>>,
    kill: Notify,
    timeout: Duration,
}

pub struct RemoteScan {
    pub entries: HashMap<String, Entry>,
    pub large: Vec<LargeFile>,
}

impl RemoteReplica {
    /// Starts the agent and says hello (creates the root if missing).
    pub async fn connect(transport: &Transport, root: &str, ignore: &[String], max_file_bytes: u64, timeout: Duration) -> Result<Arc<Self>> {
        let mut child = transport().map_err(|e| {
            let m = e.to_string();
            match m.strip_prefix("PROJECT: ") { Some(rest) => SyncError::new("PROJECT", rest), None => SyncError::new("OFFLINE", m) }
        })?;
        let mut stdin = child.stdin.take().ok_or_else(|| SyncError::new("OFFLINE", "no stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| SyncError::new("OFFLINE", "no stdout"))?;
        let stderr = child.stderr.take();
        // Stream the agent first; a write failure shows up as a closed connection below.
        let mut head = format!("{}\n", AGENT_SOURCE.len()).into_bytes();
        head.extend_from_slice(AGENT_SOURCE);
        let wrote = stdin.write_all(&head).await.is_ok() && stdin.flush().await.is_ok();
        let me = Arc::new(RemoteReplica {
            stdin: tokio::sync::Mutex::new(Some(stdin)),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            close_error: Mutex::new(None),
            on_change: Mutex::new(None),
            on_close: Mutex::new(None),
            kill: Notify::new(),
            timeout,
        });
        let io = me.clone();
        tokio::spawn(async move { io.pump(child, stdout, stderr).await });
        if !wrote {
            me.close();
        }
        let info = me
            .call("hello", json!({"root": root, "ignore": ignore, "maxFileBytes": max_file_bytes, "create": true}))
            .await?;
        if info.get("version").and_then(Value::as_u64) != Some(AGENT_VERSION) {
            me.close();
            return Err(SyncError::new("VERSION", "agent version mismatch"));
        }
        Ok(me)
    }

    async fn pump(self: Arc<Self>, mut child: Child, stdout: tokio::process::ChildStdout, stderr: Option<tokio::process::ChildStderr>) {
        let err_task = tokio::spawn(async move {
            let mut text = String::new();
            if let Some(mut e) = stderr {
                let mut buf = [0u8; 4096];
                loop {
                    match e.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            text.push_str(&String::from_utf8_lossy(&buf[..n]));
                            if text.len() > 8000 {
                                let cut = text.len() - 4000;
                                let cut = (cut..text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(0);
                                text = text[cut..].to_string();
                            }
                        }
                    }
                }
            }
            text
        });
        let mut reader = BufReader::new(stdout);
        let mut line = Vec::new();
        loop {
            tokio::select! {
                r = reader.read_until(b'\n', &mut line) => {
                    match r {
                        Ok(0) | Err(_) => break,
                        Ok(_) => { self.dispatch(&line); line.clear(); }
                    }
                }
                _ = self.kill.notified() => { let _ = child.start_kill(); }
            }
        }
        let stderr_text = match tokio::time::timeout(Duration::from_secs(5), err_task).await {
            Ok(Ok(t)) => t,
            _ => String::new(),
        };
        if tokio::time::timeout(Duration::from_secs(3), child.wait()).await.is_err() {
            let _ = child.start_kill();
            let _ = child.wait().await;
        }
        let last = stderr_text.trim().lines().last().unwrap_or("").to_string();
        let err = SyncError::new(classify_stderr(&stderr_text), if last.is_empty() { "connection closed".to_string() } else { last });
        *self.close_error.lock().unwrap() = Some(err.clone());
        self.closed.store(true, Ordering::SeqCst);
        let pending: Vec<Pending> = self.pending.lock().unwrap().drain().map(|(_, p)| p).collect();
        for p in pending {
            let _ = p.send(Err(err.clone()));
        }
        let cb = self.on_close.lock().unwrap().take();
        if let Some(cb) = cb {
            cb(err);
        }
    }

    fn dispatch(&self, line: &[u8]) {
        let msg: Value = match serde_json::from_slice(line) {
            Ok(v) => v,
            Err(_) => return, // shell noise
        };
        if msg.get("event").and_then(Value::as_str) == Some("changed") {
            let cb = self.on_change.lock().unwrap().clone();
            if let Some(cb) = cb {
                cb();
            }
            return;
        }
        let Some(id) = msg.get("id").and_then(Value::as_u64) else { return };
        let Some(p) = self.pending.lock().unwrap().remove(&id) else { return };
        if msg.get("ok").and_then(Value::as_bool) == Some(true) {
            let _ = p.send(Ok(msg));
        } else {
            let code = msg.get("code").and_then(Value::as_str).unwrap_or("IO");
            let text = msg.get("error").and_then(Value::as_str).unwrap_or("");
            let _ = p.send(Err(SyncError::new(code, text)));
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn set_on_change(&self, cb: Option<OnChange>) {
        *self.on_change.lock().unwrap() = cb;
    }

    /// Called once when the connection ends; called right away if it already did.
    pub fn set_on_close(&self, cb: Option<OnClose>) {
        if self.is_closed() {
            if let Some(cb) = cb {
                let err = self.close_error.lock().unwrap().clone().unwrap_or_else(|| SyncError::new("OFFLINE", "connection closed"));
                cb(err);
            }
            return;
        }
        *self.on_close.lock().unwrap() = cb;
    }

    pub async fn call(&self, op: &str, params: Value) -> Result<Value> {
        if self.is_closed() {
            return Err(SyncError::new("OFFLINE", "not connected"));
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        if self.is_closed() {
            self.pending.lock().unwrap().remove(&id);
            return Err(SyncError::new("OFFLINE", "not connected"));
        }
        let mut msg = Map::new();
        msg.insert("id".into(), json!(id));
        msg.insert("op".into(), json!(op));
        if let Value::Object(p) = params {
            msg.extend(p);
        }
        let mut line = serde_json::to_vec(&Value::Object(msg)).map_err(|e| SyncError::new("IO", e.to_string()))?;
        line.push(b'\n');
        {
            let mut guard = self.stdin.lock().await;
            let ok = match guard.as_mut() {
                Some(s) => s.write_all(&line).await.is_ok() && s.flush().await.is_ok(),
                None => false,
            };
            if !ok {
                // The process is going away (for example ssh refused a changed host
                // key). Wait for the reader, which answers this call with the
                // classified close error instead of a bare "not connected".
                drop(guard);
                if self.is_closed() {
                    self.pending.lock().unwrap().remove(&id);
                    return Err(self.close_error.lock().unwrap().clone().unwrap_or_else(|| SyncError::new("OFFLINE", "not connected")));
                }
            }
        }
        match tokio::time::timeout(self.timeout, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(SyncError::new("OFFLINE", "connection closed")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                self.kill.notify_one(); // a stuck agent is ended; the close callback follows
                Err(SyncError::new("TIMEOUT", op))
            }
        }
    }

    pub async fn scan(&self) -> Result<RemoteScan> {
        let res = self.call("scan", json!({})).await?;
        let mut entries = HashMap::new();
        if let Some(obj) = res.get("entries").and_then(Value::as_object) {
            for (rel, e) in obj {
                check_rel(rel)?;
                let e: Entry = serde_json::from_value(e.clone()).map_err(|e| SyncError::new("IO", e.to_string()))?;
                entries.insert(rel.clone(), e);
            }
        }
        let large: Vec<LargeFile> = res.get("large").cloned().map(serde_json::from_value).transpose().map_err(|e| SyncError::new("IO", e.to_string()))?.unwrap_or_default();
        Ok(RemoteScan { entries, large })
    }

    pub async fn entry_at(&self, rel: &str) -> Result<Option<Entry>> {
        let res = self.call("entry", json!({"path": check_rel(rel)?})).await?;
        match res.get("entry") {
            None | Some(Value::Null) => Ok(None),
            Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| SyncError::new("IO", e.to_string())),
        }
    }

    pub async fn read_file(&self, rel: &str) -> Result<Vec<u8>> {
        check_rel(rel)?;
        let mut out = Vec::new();
        loop {
            crate::throttle::acquire(CHUNK).await;
            let res = self.call("read", json!({"path": rel, "offset": out.len(), "max": CHUNK})).await?;
            let data = res.get("data").and_then(Value::as_str).unwrap_or("");
            let b = base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| SyncError::new("IO", e.to_string()))?;
            out.extend_from_slice(&b);
            if res.get("eof").and_then(Value::as_bool).unwrap_or(true) {
                break;
            }
        }
        Ok(out)
    }

    pub async fn write_file(&self, rel: &str, data: &[u8], exec: bool, expect: Option<&Entry>) -> Result<()> {
        check_rel(rel)?;
        let sha = sha256_hex(data);
        let mut offset = 0usize;
        loop {
            let end = (offset + PUT_CHUNK).min(data.len());
            let piece = &data[offset..end];
            let fin = end >= data.len();
            let mut p = json!({
                "path": rel, "offset": offset,
                "data": base64::engine::general_purpose::STANDARD.encode(piece),
                "final": fin, "exec": exec, "expect": expect,
            });
            if fin {
                p["sha256"] = json!(sha);
            }
            crate::throttle::acquire(piece.len()).await;
            let sent = std::time::Instant::now();
            self.call("put", p).await?;
            crate::throttle::note_throughput(piece.len(), sent.elapsed());
            offset = end;
            if offset >= data.len() {
                break;
            }
        }
        Ok(())
    }

    pub async fn mkdir(&self, rel: &str, expect: Option<&Entry>) -> Result<()> {
        self.call("mkdir", json!({"path": check_rel(rel)?, "expect": expect})).await.map(|_| ())
    }

    pub async fn remove(&self, rel: &str, expect: Option<&Entry>) -> Result<()> {
        self.call("remove", json!({"path": check_rel(rel)?, "expect": expect})).await.map(|_| ())
    }

    pub async fn rename(&self, from: &str, to: &str, expect: Option<&Entry>) -> Result<()> {
        self.call("rename", json!({"path": check_rel(from)?, "to": check_rel(to)?, "expect": expect})).await.map(|_| ())
    }

    pub async fn watch(&self, on_change: OnChange, interval_sec: f64) -> Result<()> {
        self.set_on_change(Some(on_change));
        self.call("watch", json!({"interval": interval_sec})).await.map(|_| ())
    }

    /// Ends the session: EOF to the agent, killed after 2 s if still running.
    pub fn close(self: &Arc<Self>) {
        if self.is_closed() {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            me.stdin.lock().await.take();
            tokio::time::sleep(Duration::from_secs(2)).await;
            if !me.is_closed() {
                me.kill.notify_one();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_args_never_prompt_and_quote_the_bootstrap() {
        let a = ssh_args(&SshTarget { host: "openwises".into(), port: Some(2222), ..Default::default() }).unwrap();
        assert!(a.iter().any(|x| x == "BatchMode=yes"));
        assert_eq!(a[a.len() - 2], "openwises");
        let last = &a[a.len() - 1];
        assert!(last.starts_with("python3 -u -c '") && last.ends_with('\''));
        assert!(!last["python3 -u -c '".len()..last.len() - 1].contains('\''));
        assert!(ssh_args(&SshTarget { host: "-oProxyCommand=x".into(), ..Default::default() }).is_err());
    }

    #[test]
    fn stderr_classification() {
        assert_eq!(classify_stderr("Host key verification failed.\r\n"), "HOSTKEY");
        assert_eq!(classify_stderr("u@h: Permission denied (publickey)."), "AUTH");
        assert_eq!(classify_stderr("sh: 1: python3: not found"), "NO_PYTHON");
        assert_eq!(classify_stderr("ssh: connect to host x port 22: Connection refused"), "OFFLINE");
    }
}
