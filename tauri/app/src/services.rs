//! Shared services for feature modules that live beside the core app (for
//! example the chat module): the signed-in session and the workspace SSH
//! connection. Feature modules get `State<Arc<AppState>>` in their commands and
//! call these instead of re-implementing sign-in or SSH.
//!
//! - `access_token(&state)`: a valid centre access token (refreshes as needed).
//! - `with_api(&state, |token| ...)`: one API call with refresh-and-retry.
//! - `state.lang()`: the window language ("zh" / "en").
//! - `state.conn(sub_id)`: the checked workspace connection of a subscription
//!   (after the user pressed Connect).
//! - `port_forward(&state, sub_id, host, port)`: a local loopback port that
//!   reaches `host:port` as seen from the user's workspace (e.g. the node
//!   gateway), over the same hardened SSH options and pinned server key.
//! - `ssh_run(&state, &conn, remote, stdin, timeout)`: one remote command.
#![allow(dead_code)]
pub use crate::auth::{access_token, with_api};
pub use crate::state::{AppState, CmdError, CmdResult, Conn};
pub use crate::workspace::ssh_run;

use crate::workspace::ssh_path_text;
use ow_core::ssh::{self, SshFiles};
use std::process::Stdio;
use std::time::Duration;

/// A running `ssh -N -L` forward; dropping it ends the forward.
pub struct Forward {
    pub local_port: u16,
    child: tokio::process::Child,
}

impl Forward {
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

pub async fn port_forward(state: &AppState, sub_id: &str, host: &str, port: u16) -> CmdResult<Forward> {
    let lang = state.lang();
    let conn = state.conn(sub_id)?;
    let local_port = std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map(|a| a.port()).map_err(|_| CmdError::new("forward", "port"))?;
    let (bin, pre) = crate::nssh::ssh_cmd().ok_or_else(|| CmdError::text("ssh_missing", &lang, "这台电脑没有安装 OpenSSH 客户端。", "OpenSSH is not installed on this computer."))?;
    let kh = ssh_path_text(&state.known_hosts_file());
    let key = ssh_path_text(&conn.key_file);
    let args = ssh::forward_args(&conn.endpoint, &SshFiles { key: &key, known_hosts: &kh }, local_port, host, port).map_err(|_| CmdError::new("forward", "invalid target"))?;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(&pre).args(&args).env_clear().envs(ssh::child_env()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|_| CmdError::new("forward", "spawn"))?;
    // Wait until the local port accepts connections (or ssh exits).
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(("127.0.0.1", local_port)).await.is_ok() {
            return Ok(Forward { local_port, child });
        }
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = child.kill().await;
    Err(CmdError::text("forward", &lang, "无法建立到节点网关的安全通道。", "Could not open the secure channel to the node gateway."))
}
