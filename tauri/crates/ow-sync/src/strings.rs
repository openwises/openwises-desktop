//! User-facing text for folder sync (zh / en).

use crate::engine::Status;
use crate::now_ms;

pub type Table = &'static [(&'static str, &'static str)];

pub static ZH: Table = &[
    ("title", "文件夹同步"),
    ("chooseFolder", "选择文件夹"),
    ("changeFolder", "更换文件夹"),
    ("cloudFolder", "云端位置"),
    ("sshHost", "云端连接（SSH）"),
    ("modeLabel", "同步方式"),
    ("mode.sync", "本地与云端实时同步"),
    ("mode.local", "仅本地"),
    ("mode.cloud", "仅云端"),
    ("modeHint.sync", "两边任意一边修改，几秒内同步到另一边。"),
    ("modeHint.local", "文件只保存在本机，不上传。"),
    ("modeHint.cloud", "文件只在云端，直接在云端打开编辑。"),
    ("openInCloud", "在云端打开"),
    ("syncNow", "立即同步"),
    ("remove", "停止同步此文件夹"),
    ("noFolder", "还没有选择文件夹"),
    ("status.synced.now", "已同步 · 刚刚"),
    ("status.synced.min", "已同步 · {n} 分钟前"),
    ("status.synced.hour", "已同步 · {n} 小时前"),
    ("status.syncing", "正在同步…"),
    ("status.connecting", "正在连接云端…"),
    ("status.conflict", "有 {n} 个冲突，点此处理"),
    ("status.offline", "已离线，正在重连…"),
    ("status.auth", "无法连接：请检查 SSH 密钥设置"),
    ("status.hostkey", "云端主机密钥已变化，已暂停同步，请先核实"),
    ("status.nopython", "云端缺少 python3，无法同步"),
    ("status.localMissing", "找不到本地文件夹，已暂停同步"),
    ("status.locked", "这个文件夹已加密，输入恢复码后开始同步"),
    ("status.emptied", "{side}文件夹突然变空，为防误删已暂停同步"),
    ("status.error", "同步出错：{msg}"),
    ("status.partial", "部分文件未能同步：{msg}"),
    ("status.stopped", "未同步"),
    ("status.local", "仅本地 · 不同步"),
    ("status.cloud", "仅云端 · 不同步"),
    ("side.local", "本地"),
    ("side.cloud", "云端"),
    ("large", "{n} 个大文件未同步（超过 {mb} MB）"),
    ("conflictsTitle", "冲突"),
    ("conflictBody", "本地和云端都改了这个文件，未覆盖任何一边。"),
    ("conflictTypeBody", "一边是文件、一边是文件夹，未覆盖任何一边。"),
    ("keepLocal", "保留本地"),
    ("keepCloud", "保留云端"),
    ("keepBoth", "都保留"),
    ("keepBothHint", "云端版本另存为“{name}”"),
    ("confirmRemove", "停止同步后，本地和云端的文件都保留不动。"),
    ("useKeepBoth", "文件夹不能被覆盖，请选“都保留”。"),
];

pub static EN: Table = &[
    ("title", "Folder sync"),
    ("chooseFolder", "Choose folder"),
    ("changeFolder", "Change folder"),
    ("cloudFolder", "Cloud location"),
    ("sshHost", "Cloud connection (SSH)"),
    ("modeLabel", "Sync mode"),
    ("mode.sync", "Sync local and cloud in real time"),
    ("mode.local", "Local only"),
    ("mode.cloud", "Cloud only"),
    ("modeHint.sync", "A change on either side reaches the other within seconds."),
    ("modeHint.local", "Files stay on this computer and are not uploaded."),
    ("modeHint.cloud", "Files live only in the cloud; open and edit them there."),
    ("openInCloud", "Open in cloud"),
    ("syncNow", "Sync now"),
    ("remove", "Stop syncing this folder"),
    ("noFolder", "No folder chosen yet"),
    ("status.synced.now", "Synced · just now"),
    ("status.synced.min", "Synced · {n} min ago"),
    ("status.synced.hour", "Synced · {n} h ago"),
    ("status.syncing", "Syncing…"),
    ("status.connecting", "Connecting to cloud…"),
    ("status.conflict", "{n} conflict(s) — click to resolve"),
    ("status.offline", "Offline — reconnecting…"),
    ("status.auth", "Can't connect: check your SSH key settings"),
    ("status.hostkey", "Cloud host key changed — sync paused until you verify it"),
    ("status.nopython", "python3 is missing in the cloud workspace"),
    ("status.localMissing", "Local folder not found — sync paused"),
    ("status.locked", "This folder is encrypted — enter the recovery code to sync"),
    ("status.emptied", "The {side} folder suddenly became empty — sync paused to prevent mass deletion"),
    ("status.error", "Sync error: {msg}"),
    ("status.partial", "Some files could not sync: {msg}"),
    ("status.stopped", "Not syncing"),
    ("status.local", "Local only · not syncing"),
    ("status.cloud", "Cloud only · not syncing"),
    ("side.local", "local"),
    ("side.cloud", "cloud"),
    ("large", "{n} large file(s) not synced (over {mb} MB)"),
    ("conflictsTitle", "Conflicts"),
    ("conflictBody", "Both local and cloud changed this file. Neither side was overwritten."),
    ("conflictTypeBody", "One side has a file, the other a folder. Neither side was overwritten."),
    ("keepLocal", "Keep local"),
    ("keepCloud", "Keep cloud"),
    ("keepBoth", "Keep both"),
    ("keepBothHint", "The cloud version is saved as \"{name}\""),
    ("confirmRemove", "After you stop syncing, files stay as they are on both sides."),
    ("useKeepBoth", "A folder cannot be replaced. Choose \"Keep both\"."),
];

/// Both tables, by language code.
pub static STRINGS: [(&str, Table); 2] = [("zh", ZH), ("en", EN)];

pub fn pick_lang(locale: &str) -> &'static str {
    if locale.to_lowercase().starts_with("zh") {
        "zh"
    } else {
        "en"
    }
}

pub fn table(lang: &str) -> Table {
    if lang == "zh" {
        ZH
    } else {
        EN
    }
}

fn lookup(t: Table, key: &str) -> Option<&'static str> {
    t.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Text for `key` with `{name}` placeholders filled from `vars` (missing -> "").
pub fn t(lang: &str, key: &str, vars: &[(&str, String)]) -> String {
    let s = lookup(table(lang), key).or_else(|| lookup(EN, key)).unwrap_or(key);
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) if !after[..j].is_empty() && after[..j].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                let name = &after[..j];
                if let Some((_, v)) = vars.iter().find(|(k, _)| *k == name) {
                    out.push_str(v);
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The one status line. `mode` is "sync" | "local" | "cloud".
pub fn status_line(lang: &str, status: Option<&Status>, mode: &str, now: Option<i64>) -> String {
    if mode == "local" {
        return t(lang, "status.local", &[]);
    }
    if mode == "cloud" {
        return t(lang, "status.cloud", &[]);
    }
    let stopped = Status::new("stopped");
    let s = status.unwrap_or(&stopped);
    let code = s.error.as_ref().map(|e| e.code.as_str()).unwrap_or("");
    let msg = s.error.as_ref().map(|e| e.message.clone()).unwrap_or_default();
    match s.state.as_str() {
        "connecting" => t(lang, "status.connecting", &[]),
        "syncing" => t(lang, "status.syncing", &[]),
        "conflict" => t(lang, "status.conflict", &[("n", s.conflicts.len().to_string())]),
        "offline" => match code {
            "AUTH" => t(lang, "status.auth", &[]),
            "HOSTKEY" => t(lang, "status.hostkey", &[]),
            "NO_PYTHON" => t(lang, "status.nopython", &[]),
            _ => t(lang, "status.offline", &[]),
        },
        "error" => match code {
            "LOCAL_MISSING" => t(lang, "status.localMissing", &[]),
            "LOCKED" => t(lang, "status.locked", &[]),
            "LOCAL_EMPTIED" => t(lang, "status.emptied", &[("side", t(lang, "side.local", &[]))]),
            "CLOUD_EMPTIED" => t(lang, "status.emptied", &[("side", t(lang, "side.cloud", &[]))]),
            _ => t(lang, "status.error", &[("msg", msg)]),
        },
        "synced" => {
            if code == "PARTIAL" {
                return t(lang, "status.partial", &[("msg", msg)]);
            }
            let now = now.unwrap_or_else(now_ms);
            let mins = (now - s.last_synced_at.unwrap_or(now)).div_euclid(60000);
            if mins < 1 {
                t(lang, "status.synced.now", &[])
            } else if mins < 60 {
                t(lang, "status.synced.min", &[("n", mins.to_string())])
            } else {
                t(lang, "status.synced.hour", &[("n", (mins / 60).to_string())])
            }
        }
        _ => t(lang, "status.stopped", &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{ConflictView, ErrorInfo};

    fn st(state: &str) -> Status {
        Status::new(state)
    }

    #[test]
    fn status_line_text() {
        let now = now_ms();
        let mut s = st("synced");
        s.last_synced_at = Some(now);
        assert_eq!(status_line("zh", Some(&s), "sync", Some(now)), "已同步 · 刚刚");
        s.last_synced_at = Some(now - 5 * 60000);
        assert_eq!(status_line("en", Some(&s), "sync", Some(now)), "Synced · 5 min ago");
        let mut c = st("conflict");
        c.conflicts.push(ConflictView { path: "a".into(), local: crate::engine::Brief { t: "f".into(), s: None }, remote: crate::engine::Brief { t: "f".into(), s: None }, kind: "both-modified".into() });
        assert_eq!(status_line("zh", Some(&c), "sync", None), "有 1 个冲突，点此处理");
        let mut o = st("offline");
        o.error = Some(ErrorInfo::new("OFFLINE", ""));
        assert_eq!(status_line("zh", Some(&o), "sync", None), "已离线，正在重连…");
        o.error = Some(ErrorInfo::new("HOSTKEY", ""));
        assert_eq!(status_line("zh", Some(&o), "sync", None), "云端主机密钥已变化，已暂停同步，请先核实");
        assert_eq!(status_line("zh", None, "local", None), "仅本地 · 不同步");
        let mut zk: Vec<&str> = ZH.iter().map(|(k, _)| *k).collect();
        let mut ek: Vec<&str> = EN.iter().map(|(k, _)| *k).collect();
        zk.sort();
        ek.sort();
        assert_eq!(zk, ek);
    }

    #[test]
    fn placeholders() {
        assert_eq!(t("en", "large", &[("n", "2".into()), ("mb", "50".into())]), "2 large file(s) not synced (over 50 MB)");
        assert_eq!(t("zh", "status.error", &[]), "同步出错：");
        assert_eq!(pick_lang("zh-CN"), "zh");
        assert_eq!(pick_lang("en-US"), "en");
    }
}
