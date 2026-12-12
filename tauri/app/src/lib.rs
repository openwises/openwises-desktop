//! OpenWises Desktop 0.2: Rust backend for the Tauri window.
mod auth;
mod copies;
mod seatfwd;
mod local_agent;
mod clients;
mod chat;
mod files;
mod legacy;
mod nodes;
mod paste;
mod local_files;
pub mod services;
mod state;
mod sync;
mod term;
mod tunnel;
mod hstream;
mod edge;
mod vscode;

pub use vscode::ssh_proxy_main;
mod updater;
mod usage;
mod workspace;
mod cpu;
mod preflight;
mod explain;
mod node_host;
mod projects;
mod folder_crypt;
mod clip;
mod owner;
mod winstate;
mod prepurchase;
pub mod nssh;
pub mod desk;

/// `--native-ssh <ssh-style args>` (see nssh.rs).
pub fn native_ssh_main(args: &[String]) -> i32 { nssh::cli_main(args) }

use state::{pick_lang, AppState};
use std::sync::Arc;
use tauri::Manager;

/// Delivers `openwises://oauth?...` to a waiting sign-in and brings the window up.
fn handle_links(app: &tauri::AppHandle, urls: Vec<String>) {
    let state = app.state::<Arc<AppState>>();
    for u in urls {
        if let Ok(parsed) = url::Url::parse(&u) {
            if parsed.scheme() == "openwises" && parsed.host_str() == Some("oauth") {
                let _ = state.deep_link_tx.send(parsed.query().unwrap_or("").to_string());
            } else if let Some(host) = ow_core::api::parse_connect_link(&u) {
                // 「在 OpenWises Desktop 中打开」 on a node portal: the window picks it up.
                // open=vscode (「在本机 VS Code 中打开」): connect, then open VS Code there.
                if parsed.query_pairs().any(|(k, v)| k == "open" && v == "vscode") {
                    *state.pending_vscode.lock().unwrap() = true;
                }
                // 0.3.29: 「在桌面端打开」 on 我的订阅 names the exact seat (&seat=sco_…): "host|seat".
                let seat = parsed.query_pairs().find(|(k, _)| k == "seat").map(|(_, v)| v.into_owned()).filter(|v| ow_core::api::valid_subscription_id(v));
                let target = match seat { Some(sid) => format!("{host}|{sid}"), None => host.clone() };
                *state.pending_node.lock().unwrap() = Some(target.clone());
                use tauri::Emitter;
                let _ = app.emit("open-node", target);
            }
        }
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// False when the embedded UI files differ from the ones this binary was built with.
pub static INTEGRITY_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn integrity_check(app: &tauri::AppHandle) -> bool {
    use sha2::{Digest, Sha256};
    let expected = env!("OW_UI_HASH");
    if expected == "none" { return true; } // built without ui-dist (unit tests)
    let mut h = Sha256::new();
    for rel in env!("OW_UI_FILES").split(',').filter(|s| !s.is_empty()) {
        let Some(asset) = app.asset_resolver().get(rel.to_string()) else { return false };
        h.update(rel.as_bytes()); h.update([0u8]); h.update(&asset.bytes); h.update([0u8]);
    }
    hex::encode(h.finalize()) == expected
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            handle_links(app, argv.into_iter().filter(|a| a.starts_with("openwises://")).collect());
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // Debug builds: the GUI e2e run sets the window size (e.g. 1440x900).
            #[cfg(debug_assertions)]
            if let Some((w, h)) = std::env::var("OPENWISES_E2E_WINDOW").ok().and_then(|v| { let (a, b) = v.split_once('x')?; Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?)) }) {
                if let Some(win) = app.get_webview_window("main") { let _ = win.set_size(tauri::LogicalSize::new(w, h)); }
            }
            let data_dir = app.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("openwises-desktop"));
            std::fs::create_dir_all(&data_dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700));
            }
            // 0.3.19: 测试模式 is gone; its leftover switch file is removed quietly.
            let _ = std::fs::remove_file(data_dir.join("test-mode.json"));
            let saved = std::fs::read_to_string(data_dir.join("lang")).ok();
            let system = std::env::var("LANG").unwrap_or_default();
            let lang = match saved.as_deref().map(str::trim) {
                Some(l @ ("zh" | "en" | "vi" | "fr" | "de" | "es" | "id" | "th")) => l.to_string(),
                _ => pick_lang(&sys_locale(&system)),
            };
            {
                // Windows: remove a leftover 0.1.x install once (no-op elsewhere).
                let dir = data_dir.clone();
                std::thread::spawn(move || legacy::run(&dir));
            }
            // 0.3.19: the window comes back where it was (the e2e window size wins in debug runs).
            if std::env::var_os("OPENWISES_E2E_WINDOW").is_none() {
                if let Some(win) = app.get_webview_window("main") { winstate::restore(&win, &data_dir); }
            }
            // 0.3.20: start-up self-check of the embedded UI against the build-time hash.
            let integrity_ok = integrity_check(app.handle());
            if !integrity_ok { eprintln!("integrity: embedded UI does not match this build"); }
            INTEGRITY_OK.store(integrity_ok, std::sync::atomic::Ordering::SeqCst);
            let state = AppState::new(data_dir, lang);
            if let Some(t) = auth::load_tokens(&state) {
                *state.tokens.blocking_lock() = Some(t);
            }
            app.manage(state.clone());
            app.manage(chat::ChatState::default());
            sync::start(app.handle(), &state);
            updater::start(app.handle());
            clients::start(state.clone());
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                #[cfg(any(target_os = "linux", windows))]
                let _ = app.deep_link().register_all();
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |e| handle_links(&handle, e.urls().into_iter().map(|u| u.to_string()).collect()));
                // Started by a link (first instance): handle it once the state exists.
                let mut first: Vec<String> = app.deep_link().get_current().ok().flatten().unwrap_or_default().into_iter().map(|u| u.to_string()).collect();
                first.extend(std::env::args().skip(1).filter(|a| a.starts_with("openwises://")));
                first.sort();
                first.dedup();
                if !first.is_empty() {
                    handle_links(app.handle(), first);
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if std::env::var_os("OPENWISES_E2E_WINDOW").is_none() && window.label() == "main" {
                match event {
                    tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => winstate::save(window, &window.state::<Arc<AppState>>().data_dir, false),
                    tauri::WindowEvent::CloseRequested { .. } => winstate::save(window, &window.state::<Arc<AppState>>().data_dir, true),
                    _ => {}
                }
            }
            // 0.3.64 (Kris: spinning beach ball on close/quit): the main window hides at once; holder tabs, shared
            // connections and the node copies are ended off the main thread within QUIT_BUDGET, then the app exits.
            if window.label() == "main" {
                match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => { api.prevent_close(); begin_quit(window.app_handle()); }
                    tauri::WindowEvent::Destroyed => begin_quit(window.app_handle()),
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            desk::desk_info,
            node_host::local_node,
            node_host::docker_open,
            node_host::docker_download,
            desk::desk_enable,
            desk::desk_disable,
            desk::desk_stop,
            desk::desk_mode,
            desk::desk_answer,
            desk::desk_take,
            #[cfg(debug_assertions)]
            tunnel::e2e_drop_links,
            #[cfg(debug_assertions)]
            tunnel::e2e_route_bump,
            sync::sync_rounds,
            desk::desk_resume,
            desk::desk_end,
            desk::desk_list,
            desk::desk_perms,
            desk::desk_open_perm,
            desk::desk_restart,
            desk::desk_fake_set,
            nodes::app_info,
            copies::mac_copies,
            copies::reveal_copy,
            seatfwd::seat_auth_open,
            local_agent::local_agent_status,
            local_agent::local_agent_install,
            seatfwd::seat_preview,
            seatfwd::seat_preview_close,
            nodes::set_lang,
            nodes::subscriptions_list,
            nodes::prefs_get,
            term::term_pool_state,
            nodes::prefs_put,
            nodes::nodes_list,
            nodes::open_link,
            nodes::web_handoff,
            nodes::account_lang_set,
            clip::clip_write,
            prepurchase::prepurchase_check,
            owner::owner_local_url,
            owner::owner_open_local,
            owner::owner_upstream,
            owner::owner_auth_start,
            owner::owner_auth_finish,
            owner::owner_auth_cancel,
            owner::owner_remove,
            owner::owner_events,
            clip::clip_read,
            nodes::pending_orders,
            nodes::ui_log,
            nodes::take_pending_node,
            nodes::resolve_node,
            auth::auth_status,
            auth::auth_sign_in,
            auth::auth_cancel,
            auth::auth_sign_out,
            workspace::ws_connect,
            workspace::ws_forget_host,
            workspace::ws_disconnect,
            workspace::key_create,
            workspace::key_register,
            workspace::key_prepare,
            workspace::seat_rename,
            workspace::workspace_hygiene,
            files::files_list,
            files::files_delete,
            files::files_rename,
            files::files_mkdir,
            files::files_trash,
            files::files_plan,
            files::files_transfer,
            files::files_confirm,
            vscode::vscode_open,
            nodes::take_pending_vscode,
            files::files_upload,
            files::files_download,
            files::files_upload_bytes,
            files::files_pick_upload,
            files::files_pick_dest,
            term::term_open,
            tunnel::route_info,
            term::agent_session_probe,
            workspace::key_reset,
            workspace::diag_run,
            workspace::diag_pref_get,
            workspace::diag_pref_set,
            workspace::perf_report,
            workspace::perf_sample,
            workspace::seat_error_report,
            workspace::tab_slow_report,
            workspace::chat_problem,
            workspace::diag_flush,
            preflight::preflight_run,
            preflight::centre_reason,
            node_host::node_host_check,
            node_host::node_host_install,
            node_host::node_host_uninstall,
            node_host::node_host_status,
            node_host::node_host_open_log,
            node_host::node_host_node,
            node_host::node_host_latest,
            node_host::sharer_status,
            node_host::sharer_api,
            node_host::open_node_admin,
            node_host::node_host_power,
            node_host::node_host_open_login_settings,
            node_host::node_host_log_text,
            chat::agent_sessions_get,
            chat::agent_sessions_put,
            term::term_write,
            term::term_resize,
            term::term_close,
            term::models_list,
            paste::paste_image,
            usage::usage_get,
            sync::sync_list,
            sync::sync_shared_key,
            sync::sync_choose,
            sync::sync_set_mode,
            sync::sync_remove,
            sync::sync_now,
            sync::sync_resolve,
            sync::sync_file_states,
            folder_crypt::crypt_enable,
            folder_crypt::crypt_disable,
            folder_crypt::crypt_prepare,
            folder_crypt::crypt_cancel,
            folder_crypt::crypt_import,
            projects::project_remove_info,
            projects::project_remove,
            projects::sync_live_start,
            projects::sync_live_end,
            projects::trash_list,
            projects::trash_restore, projects::sync_live_detach, projects::restore_pull_local,
            projects::project_reveal,
            updater::update_status,
            updater::update_check,
            updater::update_install,
            chat::chat_open,
            chat::chat_sync,
            chat::chat_list,
            chat::chat_get,
            chat::chat_new,
            chat::chat_update,
            chat::chat_delete,
            chat::chat_attachment,
            chat::chat_export,
            chat::chat_settings,
            chat::chat_cloud_get,
            paste::drop_file,
            term::agent_transcript_pull,
            workspace::input_diag_report,
            term::agent_transcript_push,
            chat::chat_cloud_set,
            local_files::local_list,
            chat::chat_models,
            chat::chat_send,
            chat::chat_stop,
            chat::chat_regenerate,
            chat::chat_edit_last,
            chat::chat_close,
            chat::chat_open_link,
            chat::memory_list,
            chat::memory_set,
            chat::memory_proposal,
            chat::chat_key_request,
            chat::chat_key_poll,
            chat::chat_key_pending,
            chat::chat_key_decide,
            chat::chat_key_reset,
        ])
        .build(tauri::generate_context!())
        .expect("error while running OpenWises Desktop")
        .run(|app, ev| match ev {
            // Quit from the menu / Cmd+Q / the system: same path as closing the window (hide, teardown off the
            // main thread, then exit). The exit that teardown asks for carries a code and passes.
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                if code.is_none() && !TEARDOWN_DONE.load(std::sync::atomic::Ordering::SeqCst) { api.prevent_exit(); begin_quit(app); }
            }
            // Any other way out (never seen): the same bounded teardown, at most QUIT_BUDGET.
            tauri::RunEvent::Exit => {
                if !TEARDOWN_DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    if let Some(st) = app.try_state::<Arc<AppState>>() { quit_teardown(st.inner().clone(), QUIT_BUDGET); }
                }
            }
            _ => {}
        });
}

/// 0.3.64: the whole quit teardown is bounded by this (Kris: beach ball on quit, up to ~10 s before: 3.5 s holder
/// wait on the main thread at window destroy + 6 s node-copy purge at exit). What is not done by then is safe to
/// drop: remote sessions persist on the node, holders end there by themselves, leftover node copies are deleted on
/// the next connect (projects::purge_idle_live).
pub(crate) const QUIT_BUDGET: std::time::Duration = std::time::Duration::from_millis(1500);
static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TEARDOWN_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Hides every window now and runs the teardown on its own thread, then exits. Idempotent.
fn begin_quit(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering::SeqCst;
    if QUITTING.swap(true, SeqCst) { return; }
    for w in app.webview_windows().values() { let _ = w.hide(); }
    let worker = app.clone();
    let spawned = std::thread::Builder::new().name("quit-teardown".into()).spawn(move || {
        if let Some(st) = worker.try_state::<Arc<AppState>>() { quit_teardown(st.inner().clone(), QUIT_BUDGET); }
        TEARDOWN_DONE.store(true, SeqCst);
        worker.exit(0);
    });
    if spawned.is_err() { TEARDOWN_DONE.store(true, SeqCst); app.exit(0); }
}

/// Tabs (holders get half the budget to confirm their close on the node), shared connections, then the node copies
/// of local-first folders with what is left of the budget. Never on the main thread except the Exit fallback.
pub(crate) fn quit_teardown(st: Arc<AppState>, budget: std::time::Duration) {
    let t = std::time::Instant::now();
    st.terms.close_all_within(budget / 2);
    let rest = budget.saturating_sub(t.elapsed());
    if !rest.is_zero() {
        let s2 = st.clone();
        tauri::async_runtime::block_on(async move { let _ = tokio::time::timeout(rest, crate::projects::purge_on_exit(&s2)).await; });
    }
    eprintln!("quit: teardown done in {} ms", t.elapsed().as_millis());
}

/// The system language; the UI can change it later.
fn sys_locale(env_lang: &str) -> String {
    if !env_lang.is_empty() {
        return env_lang.to_string();
    }
    #[cfg(windows)]
    {
        // GetUserDefaultLocaleName is not needed: the UI reads navigator.language too.
        return std::env::var("OPENWISES_LANG").unwrap_or_default();
    }
    #[allow(unreachable_code)]
    String::new()
}

/// `openwises-desktop --stdio-bridge <port>`: copy stdin to 127.0.0.1:<port> and
/// that socket to stdout until either side closes (ssh ProxyCommand).
pub fn stdio_bridge_main(args: &[String]) -> i32 {
    use std::io::{Read, Write};
    let Some(port) = args.first().and_then(|p| p.parse::<u16>().ok()) else { return 2 };
    let Ok(sock) = std::net::TcpStream::connect(("127.0.0.1", port)) else { return 1 };
    let _ = sock.set_nodelay(true);
    let Ok(mut up) = sock.try_clone() else { return 1 };
    let mut down = sock;
    let t = std::thread::spawn(move || {
        let mut out = std::io::stdout();
        let mut buf = [0u8; 32 * 1024];
        loop {
            match down.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => { if out.write_all(&buf[..n]).is_err() || out.flush().is_err() { break; } }
            }
        }
    });
    let mut inp = std::io::stdin();
    let mut buf = [0u8; 32 * 1024];
    loop {
        match inp.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => { if up.write_all(&buf[..n]).is_err() { break; } }
        }
    }
    let _ = up.shutdown(std::net::Shutdown::Write);
    let _ = t.join();
    0
}

/// Release-gate self-test for test machines (no centre, no sign-in):
/// `keygen <dir>` writes a native key into <dir> and prints the public line;
/// `run <dir> <host> <port> <user>` checks, through an in-process TCP relay like
/// the node channel: the native host-key read, the system ssh with the app's
/// child environment, and the stdio-bridge ProxyCommand. Prints JSON, exit 0 if all pass.
/// Self-test child with stdin closed (ssh.exe otherwise waits on an inherited
/// console/pipe) and a hard time limit; a hang is reported as such, never waited out.
fn bounded(cmd: &mut std::process::Command, secs: u64) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    // A closed pipe, not NUL: Win32-OpenSSH never returns when stdin is the NUL device.
    // Like the app's own ssh children (workspace::run_tool): no console window.
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    drop(child.stdin.take());
    let id = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let _ = tx.send(child.wait_with_output()); });
    match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
        Ok(r) => r,
        Err(_) => {
            #[cfg(windows)]
            { let _ = std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &id.to_string()]).output(); }
            #[cfg(unix)]
            { let _ = std::process::Command::new("kill").args(["-9", &id.to_string()]).output(); }
            let tail = rx.recv_timeout(std::time::Duration::from_secs(5)).ok().and_then(|r| r.ok())
                .map(|o| String::from_utf8_lossy(&o.stderr).lines().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" | ")).unwrap_or_default();
            Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("no answer within {secs} s (killed); last stderr: {tail}")))
        }
    }
}

pub fn selftest_main(args: &[String]) -> i32 {
    use ow_core::ssh;
    use std::io::Write;
    match args.first().map(String::as_str) {
        // Release gate: `--selftest clipboard <text>` writes the text through the OS clipboard
        // and reads it back (the VM test then checks it with Get-Clipboard too).
        Some("clipboard") => {
            let text = args.get(1).cloned().unwrap_or_else(|| "openwises-clip-selftest".into());
            if let Err(e) = clip::write(&text) { println!("clipboard write failed: {e}"); return 1; }
            match clip::read() { Ok(t) if t == text => { println!("clipboard ok"); 0 } Ok(t) => { println!("clipboard mismatch: {} chars", t.len()); 1 } Err(e) => { println!("clipboard read failed: {e}"); 1 } }
        }
        // 0.3.31 本机操作 VM gate: `--selftest desk [type <text>] [key <keys>] [click <x> <y>]` drives
        // the real backend in the interactive session and prints one JSON line.
        Some("desk") => {
            let Some(b) = desk::backend::get() else { println!("{{\"supported\":false}}"); return 1 };
            let mut out = serde_json::Map::new();
            let (sw, sh) = b.screen().unwrap_or((0, 0));
            out.insert("screen".into(), serde_json::json!([sw, sh]));
            match b.capture() {
                Ok(c) => { let (w, h) = desk::policy::shot_size(c.input_w, c.input_h); let png = desk::backend::encode(&c, w, h).map(|p| p.len()).unwrap_or(0); out.insert("shot".into(), serde_json::json!({"w": w, "h": h, "png_bytes": png})); }
                Err(e) => { out.insert("shot_error".into(), e.into()); }
            }
            let f = b.front();
            out.insert("front".into(), serde_json::json!({"app": f.app, "title": f.title, "blocked": desk::policy::blocked(&f.app, &f.title)}));
            out.insert("secure".into(), b.secure_input().into());
            out.insert("locked".into(), b.locked().into());
            let mut i = 1;
            let mut acts = Vec::new();
            while i < args.len() {
                let r = match args[i].as_str() {
                    "type" => { i += 1; b.type_text(args.get(i).map(String::as_str).unwrap_or("")) }
                    "key" => { i += 1; b.key(args.get(i).map(String::as_str).unwrap_or("")) }
                    "click" => { let x = args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(0); let y = args.get(i + 2).and_then(|v| v.parse().ok()).unwrap_or(0); i += 2; b.click(x, y, "left", false) }
                    "sleep" => { i += 1; std::thread::sleep(std::time::Duration::from_millis(args.get(i).and_then(|v| v.parse().ok()).unwrap_or(300))); Ok(()) }
                    _ => Err("unknown step".into()),
                };
                acts.push(match r { Ok(()) => "ok".to_string(), Err(e) => e });
                i += 1;
            }
            out.insert("actions".into(), acts.into());
            println!("{}", serde_json::Value::Object(out));
            0
        }
        Some("keygen") => {
            let Some(dir) = args.get(1) else { return 2 };
            let dir = std::path::Path::new(dir);
            let _ = std::fs::create_dir_all(dir);
            let (pem, line) = ssh::new_ed25519_openssh("openwises-selftest");
            let key = dir.join("id_selftest");
            let _ = std::fs::remove_file(&key);
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create_new(true);
            #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
            if o.open(&key).and_then(|mut f| f.write_all(pem.as_bytes())).is_err() { return 1; }
            #[cfg(windows)]
            {
                let sid = std::process::Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).output().ok()
                    .and_then(|o| workspace::parse_whoami_sid(&String::from_utf8_lossy(&o.stdout)));
                if let Some(who) = sid.or_else(|| std::env::var("USERNAME").ok()) {
                    let _ = std::process::Command::new("icacls").arg(&key).args(["/inheritance:r", "/grant:r", &format!("{who}:F"), "/grant:r", "*S-1-5-18:F"]).output();
                }
            }
            println!("{line}");
            0
        }
        Some("run") => {
            let (Some(dir), Some(host), Some(port), Some(user)) = (args.get(1), args.get(2), args.get(3).and_then(|p| p.parse::<u16>().ok()), args.get(4)) else { return 2 };
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async move {
                let mut results: Vec<(String, bool, String)> = Vec::new();
                // In-process relay: 127.0.0.1:<r> -> host:port (stands in for the node channel bridge).
                let ln = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
                let relay = ln.local_addr().unwrap().port();
                let target = format!("{host}:{port}");
                tokio::spawn(async move {
                    while let Ok((mut a, _)) = ln.accept().await {
                        let t = target.clone();
                        tokio::spawn(async move { if let Ok(mut b) = tokio::net::TcpStream::connect(t).await { let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await; } });
                    }
                });
                let t0 = std::time::Instant::now();
                let addr = format!("127.0.0.1:{relay}");
                let hk = tokio::task::spawn_blocking(move || ssh::native_host_key(&addr, std::time::Duration::from_secs(20))).await.unwrap();
                results.push(("native host key via relay".into(), hk.is_ok(), match &hk { Ok(k) => format!("{} {} in {} ms", k.key_type, k.fingerprint, t0.elapsed().as_millis()), Err(e) => e.clone() }));
                // The built-in client (the Windows default): pinned key, key login, exec,
                // through the relay like the node channel.
                let key = std::path::Path::new(dir).join("id_selftest");
                let kh = std::path::Path::new(dir).join("known_hosts");
                if let Ok(k) = &hk { let _ = std::fs::write(&kh, format!("[127.0.0.1]:{relay} {} {}\n", k.key_type, k.blob)); }
                let target = nssh::Target { host: "127.0.0.1".into(), port: relay, user: user.clone(), key_file: key.clone(), known_hosts: kh.clone(), known_name: format!("[127.0.0.1]:{relay}") };
                let t5 = std::time::Instant::now();
                let native = match nssh::connect(&target, std::time::Duration::from_secs(20)).await {
                    Ok(s) => { let o = tokio::time::timeout(std::time::Duration::from_secs(20), nssh::exec(&s, "echo openwises-selftest-ok", None, 65536)).await; nssh::close(s).await;
                        match o { Ok(Ok(o)) => (String::from_utf8_lossy(&o.stdout).contains("openwises-selftest-ok"), format!("exit {:?} in {} ms", o.code, t5.elapsed().as_millis())), Ok(Err(e)) => (false, e.to_string()), Err(_) => (false, "exec: no answer within 20 s".into()) } }
                    Err(e) => (false, e.to_string()),
                };
                results.push(("built-in ssh via relay".into(), native.0, native.1));
                // Terminal: a PTY channel (what Claude/Codex tabs use), resize included.
                let t7 = std::time::Instant::now();
                let pty = async {
                    let s = nssh::connect(&target, std::time::Duration::from_secs(20)).await.map_err(|e| e.to_string())?;
                    let buf = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
                    let (b2, (done_tx, done_rx)) = (buf.clone(), tokio::sync::oneshot::channel::<Option<u32>>());
                    let tx = nssh::pty(s, "echo pty-ok", 100, 30, move |d| { b2.lock().unwrap().extend_from_slice(d); true }, move |c| { let _ = done_tx.send(c); }).await.map_err(|e| e.to_string())?;
                    let _ = tx.send(nssh::PtyIn::Resize(120, 40));
                    let code = tokio::time::timeout(std::time::Duration::from_secs(20), done_rx).await.map_err(|_| "no exit within 20 s".to_string())?.ok().flatten();
                    let text = String::from_utf8_lossy(&buf.lock().unwrap()).to_string();
                    Ok::<(bool, String), String>((text.contains("pty-ok") && !text.contains("not recognized") && code == Some(0), format!("exit {code:?} in {} ms: {}", t7.elapsed().as_millis(), text.trim())))
                }.await;
                results.push(("built-in ssh terminal (PTY)".into(), pty.as_ref().is_ok_and(|r| r.0), match pty { Ok(r) => r.1, Err(e) => e }));
                // A wrong pinned key must be refused.
                let bad = std::path::Path::new(dir).join("known_hosts_wrong");
                let _ = std::fs::write(&bad, format!("[127.0.0.1]:{relay} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n"));
                let refused = nssh::connect(&nssh::Target { known_hosts: bad, ..target.clone() }, std::time::Duration::from_secs(20)).await;
                results.push(("built-in ssh refuses a wrong host key".into(), matches!(&refused, Err(e) if e.step == "hostkey"), match refused { Ok(_) => "connected (BAD)".into(), Err(e) => e.to_string() }));
                // The `--native-ssh` child (folder sync, forwards) through the relay.
                let exe = std::env::current_exe().unwrap();
                let t6 = std::time::Instant::now();
                let o = bounded(std::process::Command::new(&exe).args(["--native-ssh", "-T", "-o", &format!("UserKnownHostsFile={}", kh.display()), "-i", &key.display().to_string(), "-p", &relay.to_string(), "-l", user, "--", "127.0.0.1", "echo openwises-selftest-ok"]), 45);
                let ok = o.as_ref().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("openwises-selftest-ok"));
                results.push(("built-in ssh child (--native-ssh)".into(), ok, o.map(|o| format!("exit {:?} in {} ms; stderr: {}", o.status.code(), t6.elapsed().as_millis(), tail(&o.stderr))).unwrap_or_else(|e| e.to_string())));
                // The system ssh is only a fallback now: reported, not required.
                let n0 = results.len();
                let Some(sshbin) = ssh::find_tool("ssh") else {
                    results.push(("info: system ssh".into(), true, "not installed (not needed)".into()));
                    return print_results(&results);
                };
                let v = bounded(std::process::Command::new(&sshbin).arg("-V").env_clear().envs(ssh::child_env()), 20);
                results.push(("ssh -V (app environment)".into(), v.is_ok(), v.map(|o| String::from_utf8_lossy(&o.stderr).trim().to_string()).unwrap_or_else(|e| e.to_string())));
                let key = std::path::Path::new(dir).join("id_selftest");
                let kh = std::path::Path::new(dir).join("known_hosts");
                if let Ok(k) = &hk { let _ = std::fs::write(&kh, format!("[127.0.0.1]:{relay} {} {}\n", k.key_type, k.blob)); }
                let base = |extra: &[String]| -> Vec<String> {
                    let mut a: Vec<String> = vec!["-v".into(), "-T".into(), "-o".into(), "BatchMode=yes".into(), "-o".into(), "StrictHostKeyChecking=yes".into(),
                        "-o".into(), format!("UserKnownHostsFile=\"{}\"", kh.display()), "-o".into(), "GlobalKnownHostsFile=none".into(), "-o".into(), "IdentitiesOnly=yes".into(),
                        "-o".into(), "ConnectTimeout=15".into()];
                    a.extend(extra.iter().cloned());
                    a.extend(["-i".into(), key.display().to_string(), "-p".into(), relay.to_string(), "-l".into(), user.clone(), "--".into(), "127.0.0.1".into(), "echo openwises-selftest-ok".into()]);
                    a
                };
                let t1 = std::time::Instant::now();
                let o = bounded(std::process::Command::new(&sshbin).args(base(&[])).env_clear().envs(ssh::child_env()), 45);
                let ok = o.as_ref().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("openwises-selftest-ok"));
                results.push(("ssh through local port".into(), ok, o.map(|o| format!("exit {:?} in {} ms; stderr: {}", o.status.code(), t1.elapsed().as_millis(), tail(&o.stderr))).unwrap_or_else(|e| e.to_string())));
                // Diagnosis variants: inherited environment, and the direct port without the relay.
                let t3 = std::time::Instant::now();
                let o = bounded(std::process::Command::new(&sshbin).args(base(&[])), 30);
                let ok = o.as_ref().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("openwises-selftest-ok"));
                results.push(("diag: local port, inherited environment".into(), ok, o.map(|o| format!("exit {:?} in {} ms; stderr: {}", o.status.code(), t3.elapsed().as_millis(), tail(&o.stderr))).unwrap_or_else(|e| e.to_string())));
                // Straight to the target port (no relay), app environment.
                let direct: Vec<String> = base(&[]).into_iter().map(|a| if a == relay.to_string() { port.to_string() } else { a }).map(|a| if a.starts_with("StrictHostKeyChecking=") { "StrictHostKeyChecking=no".into() } else { a }).collect();
                let t4 = std::time::Instant::now();
                let o = bounded(std::process::Command::new(&sshbin).args(&direct).env_clear().envs(ssh::child_env()), 30);
                let ok = o.as_ref().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("openwises-selftest-ok"));
                results.push(("diag: target port directly, no relay".into(), ok, o.map(|o| format!("exit {:?} in {} ms; stderr: {}", o.status.code(), t4.elapsed().as_millis(), tail(&o.stderr))).unwrap_or_else(|e| e.to_string())));
                let exe = std::env::current_exe().unwrap();
                let pc = ssh::stdio_bridge_command(&exe).unwrap_or_default();
                let t2 = std::time::Instant::now();
                let o = bounded(std::process::Command::new(&sshbin).args(base(&["-o".into(), format!("ProxyCommand={pc} %p")])).env_clear().envs(ssh::child_env()), 45);
                let ok = o.as_ref().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("openwises-selftest-ok"));
                results.push(("ssh through stdio bridge".into(), ok, o.map(|o| format!("exit {:?} in {} ms; stderr: {}", o.status.code(), t2.elapsed().as_millis(), tail(&o.stderr))).unwrap_or_else(|e| e.to_string())));
                for r in results.iter_mut().skip(n0) { r.2 = format!("{}: {}", if r.1 { "works" } else { "fails" }, r.2); r.0 = format!("info (system ssh fallback): {}", r.0); r.1 = true; }
                print_results(&results)
            })
        }
        _ => 2,
    }
}

fn tail(b: &[u8]) -> String { String::from_utf8_lossy(b).lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" | ") }

fn print_results(results: &[(String, bool, String)]) -> i32 {
    let all = results.iter().all(|r| r.1);
    let items: Vec<serde_json::Value> = results.iter().map(|(n, ok, d)| serde_json::json!({ "check": n, "ok": ok, "detail": d })).collect();
    println!("{}", serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS, "ok": all, "checks": items }));
    if all { 0 } else { 1 }
}
