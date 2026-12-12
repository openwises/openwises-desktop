//! Usage bar data for one subscription.
use crate::nodes::fetch_subscriptions;
use crate::state::{AppState, CmdError, CmdResult};
use crate::workspace::ssh_run;
use ow_core::ssh::USAGE_COMMAND;
use ow_core::usage::{from_subscription, merge_node_usage, UsageBar};
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

#[tauri::command]
pub async fn usage_get(state: State<'_, Arc<AppState>>, sub_id: String) -> CmdResult<UsageBar> {
    let lang = state.lang();
    let (at, cached) = state.subscriptions.lock().unwrap().clone();
    let list = if ow_core::now_secs() - at > 60 || !cached.iter().any(|s| s.id == sub_id) { fetch_subscriptions(&state).await? } else { cached };
    let sub = list.into_iter().find(|s| s.id == sub_id).ok_or_else(|| CmdError::text("not_found", &lang, "找不到这项订阅。", "Subscription not found."))?;
    let mut bar = from_subscription(&sub);
    // Fresher numbers and reset times from the node, when connected.
    if let Ok(conn) = state.conn(&sub_id) {
        if let Ok(out) = ssh_run(&state, &conn, USAGE_COMMAND, None, Duration::from_secs(15)).await {
            if out.code == Some(0) {
                merge_node_usage(&mut bar, &out.stdout);
            }
        }
    }
    Ok(bar)
}
