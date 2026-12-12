//! The system clipboard through the OS (0.3.16): copy and paste in conversations never
//! depend on the web clipboard API, which WebView2 can refuse without telling us.
//! One clipboard handle lives for the whole run (on X11 the copied text stays available
//! only while its owner is alive).
use std::sync::{Mutex, OnceLock};

static CB: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();

fn with<T>(f: impl Fn(&mut arboard::Clipboard) -> Result<T, arboard::Error>) -> Result<T, String> {
    let m = CB.get_or_init(|| Mutex::new(None));
    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
    // One retry with a fresh handle (another program may have held the clipboard briefly).
    for attempt in 0..2 {
        if g.is_none() {
            match arboard::Clipboard::new() { Ok(c) => *g = Some(c), Err(e) => { if attempt == 1 { return Err(e.to_string()); } continue; } }
        }
        match f(g.as_mut().expect("clipboard")) {
            Ok(v) => return Ok(v),
            Err(e) => { *g = None; if attempt == 1 { return Err(e.to_string()); } std::thread::sleep(std::time::Duration::from_millis(60)); }
        }
    }
    Err("clipboard".into())
}

pub fn write(text: &str) -> Result<(), String> { with(|c| c.set_text(text.to_string())) }
pub fn read() -> Result<String, String> { with(|c| c.get_text()) }

/// 复制: the text from the conversation into the system clipboard.
#[tauri::command]
pub fn clip_write(text: String) -> Result<(), String> {
    if text.len() > 8 * 1024 * 1024 { return Err("too_large".into()); }
    write(&text)
}

/// 粘贴 (menu): the system clipboard's text.
#[tauri::command]
pub fn clip_read() -> Result<String, String> { read() }
