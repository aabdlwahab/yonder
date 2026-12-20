//! Agents that run on the Yonder hub instead of in the app.
//!
//! The hub (`crates/yonder_hub`) owns threads on the machines it serves so they
//! keep running with the laptop shut. It relays ACP, so the app talks to it the
//! same way it talks to an agent process, just over a websocket.

use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;

use acp_thread::AgentConnection;
use agent_client_protocol::v2::schema as acp_v2;
use anyhow::{Context as _, Result};
use async_tungstenite::tungstenite::Message;
use collections::HashSet;
use fs::Fs;
use futures::{SinkExt as _, StreamExt as _};
use gpui::{App, Entity, Task};
use project::{Project, agent_server_store::AgentId};
use settings::{AgentConfigOptionValue, RegisterSetting, Settings};

use crate::{AcpV2Connection, AgentServer, AgentServerDelegate, CustomAgentServer};

#[derive(Clone, Debug, Default, PartialEq, RegisterSetting)]
pub struct HubSettings {
    /// `host:port` of the hub, when one is configured.
    pub address: Option<String>,
    pub enabled: bool,
    /// The machine to reach the hub through over SSH, when one is set and
    /// found in `ssh_connections`.
    pub ssh: Option<settings::SshConnection>,
}

impl Settings for HubSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        let hub = content.remote.hub.clone().unwrap_or_default();
        let address = hub.address.filter(|address| !address.trim().is_empty());
        let ssh = hub
            .ssh_machine
            .filter(|machine| !machine.trim().is_empty())
            .and_then(|machine| {
                let connections = content
                    .remote
                    .ssh_connections
                    .as_deref()
                    .unwrap_or_default();
                let found = ssh_machine(connections, machine.trim()).cloned();
                if found.is_none() {
                    log::warn!("hub.ssh_machine {machine:?} isn't in ssh_connections");
                }
                found
            });
        Self {
            enabled: address.is_some() && hub.enabled.unwrap_or(true),
            address,
            ssh,
        }
    }
}

/// The `ssh_connections` entry named `machine`, by nickname or host.
fn ssh_machine<'a>(
    connections: &'a [settings::SshConnection],
    machine: &str,
) -> Option<&'a settings::SshConnection> {
    connections
        .iter()
        .find(|connection| connection.nickname.as_deref() == Some(machine))
        .or_else(|| {
            connections
                .iter()
                .find(|connection| connection.host == machine)
        })
}

/// How to open a connection to the hub right now: directly, or through an SSH
/// tunnel to the hub's machine on the network chosen for it. Build one just
/// before connecting so it follows the current network choice.
#[derive(Clone)]
pub struct HubDialer {
    address: String,
    through: Option<Through>,
}

#[derive(Clone)]
struct Through {
    options: remote::SshConnectionOptions,
    route: Option<String>,
    executor: gpui::BackgroundExecutor,
}

/// The one tunnel all hub connections share, and what it was opened for.
struct OpenTunnel {
    key: String,
    tunnel: remote::SshTunnel,
}

static TUNNEL: std::sync::LazyLock<smol::lock::Mutex<Option<OpenTunnel>>> =
    std::sync::LazyLock::new(|| smol::lock::Mutex::new(None));

impl HubDialer {
    pub fn new(address: &str, cx: &App) -> Self {
        let through = HubSettings::get_global(cx).ssh.clone().map(|connection| {
            let options = remote::SshConnectionOptions::from(connection);
            let route = cx
                .try_global::<remote::SshRoutes>()
                .and_then(|routes| routes.route_for(&options))
                .map(str::to_owned);
            Through {
                options,
                route,
                executor: cx.background_executor().clone(),
            }
        });
        Self {
            address: address.to_string(),
            through,
        }
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    /// Opens a TCP stream to the hub.
    pub async fn connect(&self) -> Result<smol::net::TcpStream> {
        let Some(through) = &self.through else {
            return smol::net::TcpStream::connect(&self.address)
                .await
                .with_context(|| format!("connecting to the Yonder hub at {}", self.address));
        };
        let key = format!(
            "{} {} {}",
            through.options.connection_string(),
            through.route.as_deref().unwrap_or("auto"),
            self.address
        );
        // A tunnel that stopped, or was opened for another network, is
        // replaced; a connect that fails on a running tunnel gets one retry
        // on a new tunnel, since the network may have changed under it.
        for attempt in 0..2 {
            let port = {
                let mut open = TUNNEL.lock().await;
                let reusable = open.as_mut().is_some_and(|open| {
                    attempt == 0 && open.key == key && open.tunnel.is_running()
                });
                if !reusable {
                    *open = None;
                    let tunnel = remote::open_ssh_tunnel(
                        &through.options,
                        through.route.as_deref(),
                        &self.address,
                        &through.executor,
                    )
                    .await
                    .with_context(|| {
                        format!(
                            "opening an SSH tunnel to the Yonder hub through {}",
                            through.options.connection_string()
                        )
                    })?;
                    *open = Some(OpenTunnel {
                        key: key.clone(),
                        tunnel,
                    });
                }
                open.as_ref().map(|open| open.tunnel.port())
            };
            let Some(port) = port else { continue };
            match smol::net::TcpStream::connect(("127.0.0.1", port)).await {
                Ok(stream) => return Ok(stream),
                Err(error) if attempt == 0 => {
                    log::info!("hub tunnel on port {port} failed ({error}); opening a new one");
                }
                Err(error) => {
                    return Err(error)
                        .context("connecting to the Yonder hub through its SSH tunnel");
                }
            }
        }
        anyhow::bail!("couldn't reach the Yonder hub through SSH")
    }
}

/// Dispatch's saved conversations open from the hub as threads of this agent
/// on this machine; no real agent or machine is behind them.
pub const DISPATCH_AGENT_ID: &str = "dispatch";
pub const DISPATCH_MACHINE: &str = "hub";
/// Lists Dispatch's saved conversations on the hub's `/hub` endpoint.
pub const DISPATCH_CONVERSATIONS_METHOD: &str = "_yonder/dispatch/conversations";
/// Starts a شعبنهالي explanation of a thread's latest output.
pub const EXPLAIN_METHOD: &str = "_yonder/dispatch/explain";
/// Sends or drops a message شعبنهالي prepared for its thread.
pub const PROPOSAL_METHOD: &str = "_yonder/dispatch/proposal";
/// Starts a voice call over a hub connection; see [`hub_voice`].
pub const VOICE_START_METHOD: &str = "_yonder/dispatch/voice/start";
/// How the hub sends a voice call's updates.
pub const VOICE_UPDATE: &str = "_yonder/dispatch/voice/update";
/// Saved شعبنهالي explanations have ids that start with this.
pub const EXPLAIN_CONVERSATION_PREFIX: &str = "dispatch-explain-";

pub fn is_dispatch(agent_id: &AgentId) -> bool {
    agent_id.as_ref() == DISPATCH_AGENT_ID
}

/// Where a thread's agent runs when it runs on the hub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubRoute {
    pub address: String,
    pub token: String,
    /// The machine's name as the hub knows it, e.g. `gpu-07`.
    pub machine: String,
}

impl HubRoute {
    pub fn url(&self, path: &str) -> String {
        format!("ws://{}{path}?token={}", self.address, self.token)
    }

    pub fn agent_path(&self, agent_id: &AgentId) -> String {
        format!(
            "/acp/{}/{}",
            self.machine,
            agent_id.as_ref().replace('%', "%25").replace('@', "%40")
        )
    }
}

/// An agent reached through the hub. Settings-based behaviour (icon, default
/// mode, favourites) comes from the agent's usual server; only the connection
/// goes to the hub.
pub struct HubAgentServer {
    inner: CustomAgentServer,
    route: HubRoute,
}

impl HubAgentServer {
    pub fn new(agent_id: AgentId, route: HubRoute) -> Self {
        Self {
            inner: CustomAgentServer::new(agent_id),
            route,
        }
    }

    pub fn route(&self) -> &HubRoute {
        &self.route
    }
}

impl AgentServer for HubAgentServer {
    fn logo(&self) -> ui::IconName {
        if is_dispatch(&self.inner.agent_id()) {
            return ui::IconName::Sparkle;
        }
        self.inner.logo()
    }

    fn agent_id(&self) -> AgentId {
        self.inner.agent_id()
    }

    fn connect(
        &self,
        delegate: AgentServerDelegate,
        _project: Entity<Project>,
        cx: &mut App,
    ) -> Task<Result<Rc<dyn AgentConnection>>> {
        let agent_id = self.agent_id();
        let route = self.route.clone();
        let store = delegate.store.downgrade();
        let dialer = HubDialer::new(&route.address, cx);
        cx.spawn(async move |cx| {
            let url = route.url(&route.agent_path(&agent_id));
            let stream = dialer.connect().await?;
            let (socket, _) = async_tungstenite::client_async(url, stream)
                .await
                .context("opening the Yonder hub connection")?;
            let (sink, stream) = socket.split();
            let incoming = stream
                .take_while(|message| {
                    futures::future::ready(!matches!(message, Ok(Message::Close(_))))
                })
                .filter_map(|message| {
                    futures::future::ready(match message {
                        Ok(Message::Text(text)) => Some(Ok(text.to_string())),
                        Ok(_) => None,
                        Err(error) => Some(Err(std::io::Error::other(error))),
                    })
                })
                .boxed();
            let outgoing = sink
                .with(|line: String| {
                    futures::future::ready(Ok::<_, async_tungstenite::tungstenite::Error>(
                        Message::text(line),
                    ))
                })
                .sink_map_err(std::io::Error::other);
            let connection =
                AcpV2Connection::over_lines(agent_id, store, incoming, Box::pin(outgoing), cx)
                    .await?;
            Ok(Rc::new(connection) as Rc<dyn AgentConnection>)
        })
    }

    fn into_any(self: Rc<Self>) -> Rc<dyn Any> {
        self
    }

    fn default_mode(&self, cx: &App) -> Option<acp_v2::SessionConfigValueId> {
        self.inner.default_mode(cx)
    }

    fn set_default_mode(
        &self,
        mode_id: Option<acp_v2::SessionConfigValueId>,
        fs: Arc<dyn Fs>,
        cx: &mut App,
    ) {
        self.inner.set_default_mode(mode_id, fs, cx)
    }

    fn default_config_option(&self, config_id: &str, cx: &App) -> Option<AgentConfigOptionValue> {
        self.inner.default_config_option(config_id, cx)
    }

    fn set_default_config_option(
        &self,
        config_id: &str,
        value: Option<AgentConfigOptionValue>,
        fs: Arc<dyn Fs>,
        cx: &mut App,
    ) {
        self.inner
            .set_default_config_option(config_id, value, fs, cx)
    }

    fn favorite_config_option_value_ids(
        &self,
        config_id: &acp_v2::SessionConfigId,
        cx: &mut App,
    ) -> HashSet<acp_v2::SessionConfigValueId> {
        self.inner.favorite_config_option_value_ids(config_id, cx)
    }

    fn toggle_favorite_config_option_value(
        &self,
        config_id: acp_v2::SessionConfigId,
        value_id: acp_v2::SessionConfigValueId,
        should_be_favorite: bool,
        fs: Arc<dyn Fs>,
        cx: &App,
    ) {
        self.inner.toggle_favorite_config_option_value(
            config_id,
            value_id,
            should_be_favorite,
            fs,
            cx,
        )
    }
}

/// How the app's link to the hub is doing, for Settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum HubStatus {
    #[default]
    Off,
    Connecting,
    NoToken,
    Connected {
        machines: Vec<String>,
        sessions: usize,
    },
    Failed(gpui::SharedString),
}

/// The hub status the app shares with Settings, and a way to check again.
#[derive(Default)]
pub struct HubBoard {
    status: HubStatus,
    refresh: Option<Rc<dyn Fn(&mut App)>>,
}

impl gpui::Global for HubBoard {}

impl HubBoard {
    pub fn status(cx: &App) -> HubStatus {
        cx.try_global::<Self>()
            .map(|board| board.status.clone())
            .unwrap_or_default()
    }

    pub fn set_status(status: HubStatus, cx: &mut App) {
        cx.default_global::<Self>().status = status;
        cx.refresh_windows();
    }

    pub fn set_refresh(refresh: impl Fn(&mut App) + 'static, cx: &mut App) {
        cx.default_global::<Self>().refresh = Some(Rc::new(refresh));
    }

    /// Connects to the hub again, e.g. after its address or token changed.
    pub fn refresh(cx: &mut App) {
        if let Some(refresh) = cx
            .try_global::<Self>()
            .and_then(|board| board.refresh.clone())
        {
            refresh(cx);
        }
    }
}

/// The machine a remote project is on, by the name the hub knows it under:
/// the SSH nickname when there is one, else the host.
pub fn machine_name(options: &remote::RemoteConnectionOptions) -> Option<String> {
    match options {
        remote::RemoteConnectionOptions::Ssh(ssh) => {
            Some(ssh.nickname.clone().unwrap_or_else(|| ssh.host.to_string()))
        }
        _ => None,
    }
}

/// Whether a project on `machine` runs its agents on the hub, and how.
pub fn route_for(
    settings: &HubSettings,
    token: Option<&str>,
    served: &[String],
    machine: Option<&str>,
) -> Option<HubRoute> {
    if !settings.enabled {
        return None;
    }
    let address = settings.address.clone()?;
    let token = token.filter(|token| !token.is_empty())?;
    let machine = machine?;
    served.iter().any(|name| name == machine).then(|| HubRoute {
        address,
        token: token.to_string(),
        machine: machine.to_string(),
    })
}

/// Where the hub's token is kept, as people know it on this system: the
/// macOS Keychain, or the Secret Service keyring on Linux.
pub const TOKEN_STORE_NAME: &str = if cfg!(target_os = "macos") {
    "Keychain"
} else {
    "keyring"
};

fn keychain_url(address: &str) -> String {
    format!("yonder-hub://{address}")
}

pub async fn read_hub_token(address: &str, cx: &gpui::AsyncApp) -> Result<Option<String>> {
    let provider = cx.update(|cx| zed_credentials_provider::global(cx));
    Ok(provider
        .read_credentials(&keychain_url(address), cx)
        .await?
        .and_then(|(_, token)| String::from_utf8(token).ok())
        .filter(|token| !token.is_empty()))
}

pub async fn write_hub_token(address: &str, token: &str, cx: &gpui::AsyncApp) -> Result<()> {
    let provider = cx.update(|cx| zed_credentials_provider::global(cx));
    provider
        .write_credentials(&keychain_url(address), "token", token.as_bytes(), cx)
        .await
}

/// Calls hub-wide methods (`_yonder/hub/*`) in order and returns their results.
pub async fn call_hub(
    dialer: &HubDialer,
    token: &str,
    calls: Vec<(&str, serde_json::Value)>,
) -> Result<Vec<serde_json::Value>> {
    let route = HubRoute {
        address: dialer.address().to_string(),
        token: token.to_string(),
        machine: String::new(),
    };
    let stream = dialer.connect().await?;
    let (mut socket, _) = async_tungstenite::client_async(route.url("/hub"), stream)
        .await
        .context("opening the Yonder hub connection")?;
    let mut results = Vec::new();
    let calls =
        std::iter::once(("initialize", serde_json::json!({ "protocolVersion": 2 }))).chain(calls);
    for (index, (method, params)) in calls.enumerate() {
        let id = format!("app-{index}");
        socket
            .send(Message::text(
                serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
                    .to_string(),
            ))
            .await?;
        loop {
            let message = match socket.next().await {
                Some(Ok(Message::Text(text))) => serde_json::from_str::<serde_json::Value>(&text)?,
                Some(Ok(_)) => continue,
                Some(Err(error)) => return Err(error.into()),
                None => anyhow::bail!("the hub closed the connection"),
            };
            if message.get("id").and_then(serde_json::Value::as_str) != Some(id.as_str()) {
                continue;
            }
            if let Some(error) = message.get("error") {
                anyhow::bail!(
                    "{method}: {}",
                    error
                        .get("message")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("error")
                );
            }
            if index > 0 {
                results.push(message.get("result").cloned().unwrap_or_default());
            }
            break;
        }
    }
    socket.close(None).await.ok();
    Ok(results)
}

/// Starts a voice call through the hub and passes on the call's updates: the
/// WebRTC answer (`{"type": "answer", "sdp"}`), errors and its end. The call
/// lasts as long as this future runs; dropping it hangs up.
pub async fn hub_voice(
    dialer: HubDialer,
    token: String,
    offer: String,
    explain: Option<String>,
    updates: futures::channel::mpsc::UnboundedSender<serde_json::Value>,
) -> Result<()> {
    let route = HubRoute {
        address: dialer.address().to_string(),
        token,
        machine: String::new(),
    };
    let stream = dialer.connect().await?;
    let (mut socket, _) = async_tungstenite::client_async(route.url("/hub"), stream)
        .await
        .context("opening the Yonder hub connection")?;
    let calls = [
        ("initialize", serde_json::json!({ "protocolVersion": 2 })),
        (
            VOICE_START_METHOD,
            serde_json::json!({ "sdp": offer, "explain": explain }),
        ),
    ];
    for (index, (method, params)) in calls.into_iter().enumerate() {
        socket
            .send(Message::text(
                serde_json::json!({ "jsonrpc": "2.0", "id": index, "method": method, "params": params })
                    .to_string(),
            ))
            .await?;
    }
    while let Some(message) = socket.next().await {
        let Message::Text(text) = message? else {
            continue;
        };
        let message: serde_json::Value = serde_json::from_str(&text)?;
        if let Some(error) = message.get("error") {
            let text = error
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("The hub refused the call");
            updates
                .unbounded_send(serde_json::json!({ "type": "error", "message": text }))
                .ok();
            return Ok(());
        }
        if message.get("method").and_then(serde_json::Value::as_str) == Some(VOICE_UPDATE)
            && let Some(update) = message.get("params")
            && updates.unbounded_send(update.clone()).is_err()
        {
            break;
        }
    }
    updates
        .unbounded_send(serde_json::json!({ "type": "closed" }))
        .ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub(enabled: bool) -> HubSettings {
        HubSettings {
            address: Some("100.80.18.21:7766".into()),
            enabled,
            ssh: None,
        }
    }

    #[test]
    fn the_hub_machine_is_found_by_nickname_then_host() {
        let connection = |host: &str, nickname: Option<&str>| settings::SshConnection {
            host: host.to_string(),
            nickname: nickname.map(str::to_string),
            ..Default::default()
        };
        let connections = vec![
            connection("172.17.21.106", Some("gpu-06")),
            connection("172.17.21.107", Some("gpu-07")),
        ];
        assert_eq!(
            ssh_machine(&connections, "gpu-06").map(|found| found.host.as_str()),
            Some("172.17.21.106")
        );
        assert_eq!(
            ssh_machine(&connections, "172.17.21.107").map(|found| found.host.as_str()),
            Some("172.17.21.107")
        );
        assert!(ssh_machine(&connections, "gpu-08").is_none());
    }

    #[test]
    fn only_served_remote_machines_go_to_the_hub() {
        let served = vec!["gpu-06".to_string(), "gpu-07".to_string()];
        let route = route_for(&hub(true), Some("t"), &served, Some("gpu-07")).unwrap();
        assert_eq!(route.machine, "gpu-07");
        assert_eq!(route.address, "100.80.18.21:7766");
        assert!(route_for(&hub(true), Some("t"), &served, Some("laptop-vm")).is_none());
        assert!(
            route_for(&hub(true), Some("t"), &served, None).is_none(),
            "local project"
        );
        assert!(route_for(&hub(false), Some("t"), &served, Some("gpu-07")).is_none());
        assert!(
            route_for(&hub(true), None, &served, Some("gpu-07")).is_none(),
            "no token"
        );
    }

    #[test]
    fn agent_paths_encode_account_names() {
        let route = HubRoute {
            address: "100.80.18.21:7766".into(),
            token: "t".into(),
            machine: "gpu-07".into(),
        };
        assert_eq!(
            route.agent_path(&AgentId("claude-acp@personal".into())),
            "/acp/gpu-07/claude-acp%40personal"
        );
        assert_eq!(route.url("/hub"), "ws://100.80.18.21:7766/hub?token=t");
    }
}
