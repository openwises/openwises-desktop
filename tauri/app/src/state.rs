//! Shared app state and the error type every command returns.
use ow_core::api::{ApiClient, ApiError, Subscription};
use ow_core::oauth::{AuthError, OAuthClient, Tokens};
use ow_core::ssh::Endpoint;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::Mutex;

pub const CENTRE: &str = "https://openwises.com";

/// Error shown to the user: a stable code and a message in the app language.
#[derive(Debug, Clone, Serialize)]
pub struct CmdError {
    pub code: String,
    pub message: String,
}

impl CmdError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        CmdError { code: code.into(), message: message.into() }
    }
    pub fn text(code: &str, lang: &str, zh: &str, en: &str) -> Self {
        Self::new(code, if lang == "zh" { zh } else { en })
    }
    pub fn api(e: &ApiError, lang: &str) -> Self {
        Self::new(&e.code, e.message(lang))
    }
    pub fn auth(e: &AuthError, lang: &str) -> Self {
        Self::new(&e.code, e.message(lang))
    }
}

pub type CmdResult<T> = Result<T, CmdError>;

/// A cloud workspace that passed its connection check.
#[derive(Clone, Debug)]
pub struct Conn {
    pub endpoint: Endpoint,
    pub key_file: PathBuf,
    /// 0.3.47: "<node instance id>:<account id>" when ~/workspace is the account workspace
    /// (node 1.0.29): every seat of the account on the node reaches the same files.
    pub shared: Option<String>,
}

pub struct AppState {
    pub http: reqwest::Client,
    pub centre: url::Url,
    pub oauth: OAuthClient,
    pub api: ApiClient,
    pub data_dir: PathBuf,
    pub lang: StdMutex<String>,
    pub tokens: Mutex<Option<Tokens>>,
    /// Cancels a running sign-in (the user closed the browser tab).
    pub sign_in_cancel: StdMutex<Option<tokio::sync::oneshot::Sender<()>>>,
    /// `openwises://oauth?...` links arrive here while a sign-in waits.
    pub deep_link_tx: tokio::sync::broadcast::Sender<String>,
    pub subscriptions: StdMutex<(i64, Vec<Subscription>)>,
    pub conns: StdMutex<HashMap<String, Conn>>,
    workspace_epochs: StdMutex<HashMap<String, String>>,
    /// Local node-channel listeners (tunnel.rs), one per subscription.
    pub tunnels: crate::tunnel::Tunnels,
    /// Node host from an `openwises://connect` link, waiting for the window.
    pub pending_node: StdMutex<Option<String>>,
    /// The pending node link asked for VS Code (open=vscode).
    pub pending_vscode: StdMutex<bool>,
    pub terms: crate::term::Terms,
    pub sync: StdMutex<Option<ow_sync::FolderSyncService>>,
    pub folder_keys: Arc<crate::folder_crypt::FolderKeys>,
}

impl AppState {
    pub fn new(data_dir: PathBuf, lang: String) -> Arc<Self> {
        // Debug builds may point at a local test centre; release builds always use the real one.
        let test_centre = if cfg!(debug_assertions) { std::env::var("OPENWISES_CENTRE").ok().filter(|v| v.starts_with("http://127.0.0.1:")) } else { None };
        let centre = url::Url::parse(&test_centre.unwrap_or_else(|| CENTRE.to_string())).expect("centre url");
        let http = crate::tunnel::http_builder()
            .user_agent(concat!("OpenWisesDesktop/", env!("CARGO_PKG_VERSION")))
            .timeout(std::time::Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("http client");
        let (deep_link_tx, _) = tokio::sync::broadcast::channel(4);
        Arc::new(AppState {
            oauth: OAuthClient::new(centre.clone(), http.clone()),
            api: ApiClient::new(centre.clone(), http.clone()),
            http,
            centre,
            folder_keys: crate::folder_crypt::FolderKeys::new(&data_dir),
            data_dir,
            lang: StdMutex::new(lang),
            tokens: Mutex::new(None),
            sign_in_cancel: StdMutex::new(None),
            deep_link_tx,
            subscriptions: StdMutex::new((0, Vec::new())),
            conns: StdMutex::new(HashMap::new()),
            workspace_epochs: StdMutex::new(HashMap::new()),
            tunnels: Default::default(),
            pending_node: StdMutex::new(None),
            pending_vscode: StdMutex::new(false),
            terms: crate::term::Terms::default(),
            sync: StdMutex::new(None),
        })
    }

    pub fn lang(&self) -> String {
        self.lang.lock().unwrap().clone()
    }

    pub fn known_hosts_file(&self) -> PathBuf {
        self.data_dir.join("ssh_known_hosts")
    }

    pub fn conn(&self, sub_id: &str) -> CmdResult<Conn> {
        self.conns.lock().unwrap().get(sub_id).cloned().ok_or_else(|| {
            CmdError::text("not_connected", &self.lang(), "还没连上这个节点，点下方按钮重试。", "Not connected to this node yet. Use the button below to try again.")
        })
    }

    pub fn begin_connection(&self, sub_id: &str) -> String {
        let epoch = uuid::Uuid::new_v4().to_string();
        let mut epochs = self.workspace_epochs.lock().unwrap();
        epochs.insert(sub_id.to_string(), epoch.clone());
        self.conns.lock().unwrap().remove(sub_id);
        epoch
    }

    pub fn connection_epoch(&self, sub_id: &str) -> Option<String> {
        self.workspace_epochs.lock().unwrap().get(sub_id).cloned()
    }

    pub fn finish_connection(&self, sub_id: &str, epoch: &str, conn: Conn) -> bool {
        let epochs = self.workspace_epochs.lock().unwrap();
        if epochs.get(sub_id).map(String::as_str) != Some(epoch) { return false; }
        self.conns.lock().unwrap().insert(sub_id.to_string(), conn);
        true
    }

    pub fn cancel_connection(&self, sub_id: &str) {
        let mut epochs = self.workspace_epochs.lock().unwrap();
        epochs.remove(sub_id);
        self.conns.lock().unwrap().remove(sub_id);
    }

    pub fn cancel_connections(&self) {
        let mut epochs = self.workspace_epochs.lock().unwrap();
        epochs.clear();
        self.conns.lock().unwrap().clear();
    }
}

pub fn pick_lang(locale: &str) -> String {
    if locale.to_ascii_lowercase().starts_with("zh") {
        "zh".into()
    } else {
        "en".into()
    }
}
