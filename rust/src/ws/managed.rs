//! WebSocket reconnection with backoff and subscription replay.
//! [`ManagedWebsocket`] owns the raw socket in a background task and is `Send + Sync`.

use std::collections::HashSet;
use std::time::Duration;

use bon::bon;
use futures::channel::{mpsc, oneshot};
use futures::future::{self, Either, pending};
use futures::{FutureExt, StreamExt};
use futures_timer::Delay;
use thiserror::Error;
use tracing::{debug, info, warn};
use web_time::Instant;

use super::client::{WebsocketConfig, WebsocketHandle};
use super::models::ServerMessage;
use super::topics::Topic;
use crate::auth::AuthTokenCache;
use crate::errors::WSErrors;
use crate::types::{ClientMessage, OrderParams, RequestId};
use crate::{Client, SignedTransaction, Transaction};

/// Errors from [`ManagedWebsocket`] operations.
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum ManagedWsError {
    /// The background task has stopped (disconnected or the handle was dropped).
    #[error("managed websocket is stopped")]
    Stopped,
    /// The command channel is full: the background task is stuck or the caller is flooding it.
    #[error("managed websocket command channel is full")]
    Busy,
}

#[derive(Debug, Error)]
enum ReconnectError {
    #[error("managed websocket handle dropped")]
    HandleDropped,
    #[error("exhausted {0} reconnect attempts")]
    RetriesExhausted(u32),
    #[error("subscription replay failed: {0}")]
    ReplayFailed(#[source] WSErrors),
}

/// Events delivered to the user from the managed WebSocket.
#[non_exhaustive]
#[derive(Debug)]
pub enum WsEvent {
    /// A message from the server.
    Message(Box<ServerMessage>),
    /// The connection was lost and a reconnect is in progress.
    /// Subscriptions will be replayed automatically.
    Reconnecting,
    /// Reconnected and replayed active subscriptions.
    Reconnected,
    /// Dropped this many events because the consumer fell behind `channel_capacity`.
    Lagged(u64),
    /// The connection was permanently lost after exhausting retries.
    Disconnected(String),
}

// Floor so a zero `initial_backoff` can't double to zero forever and spin.
const MIN_BACKOFF: Duration = Duration::from_millis(10);

// Commands are low-rate; a full queue surfaces `ManagedWsError::Busy` rather than buffering.
const CMD_CHANNEL_CAPACITY: usize = 256;

/// Configuration for managed WebSocket reconnection behavior.
///
/// # Example
///
/// ```ignore
/// use bullet_rust_sdk::ManagedWsConfig;
/// use std::time::Duration;
///
/// let config = ManagedWsConfig::builder()
///     .max_retries(10)
///     .initial_backoff(Duration::from_millis(500))
///     .build();
/// ```
#[derive(bon::Builder, Clone, Debug)]
pub struct ManagedWsConfig {
    /// Initial delay before the first reconnect attempt.
    ///
    /// Default: 1 second
    #[builder(default = Duration::from_secs(1))]
    pub initial_backoff: Duration,

    /// Maximum delay between reconnect attempts.
    ///
    /// Default: 30 seconds
    #[builder(default = Duration::from_secs(30))]
    pub max_backoff: Duration,

    /// Maximum number of consecutive reconnect attempts before giving up.
    /// `None` means retry forever.
    ///
    /// Default: `None` (infinite retries)
    pub max_retries: Option<u32>,

    /// Event channel buffer size. When full, new events are dropped (with a warning) to keep the
    /// connection alive.
    /// Default: 10_000
    #[builder(default = 10_000)]
    pub channel_capacity: usize,

    /// Underlying WebSocket connection config (e.g. handshake timeout, compression).
    pub ws_config: Option<WebsocketConfig>,

    /// Force a reconnect if no server message arrives within this window.
    ///
    /// Guards against zombie connections that stay open but stop sending. Any server message,
    /// including acks, resets the clock. `Duration::ZERO` disables it.
    ///
    /// Default: 60 seconds
    #[builder(default = Duration::from_secs(60))]
    pub idle_timeout: Duration,

    /// Send an application-level ping after this much silence to reset idle detection.
    ///
    /// Keeps quiet connections from tripping [`idle_timeout`](Self::idle_timeout).
    /// `Duration::ZERO` disables it.
    ///
    /// Default: 25 seconds
    #[builder(default = Duration::from_secs(25))]
    pub heartbeat_interval: Duration,

    /// Uptime after which the next disconnect restarts from
    /// [`initial_backoff`](Self::initial_backoff). Without it, a server that accepts then drops
    /// would be retried at `initial_backoff` forever.
    ///
    /// Default: 30 seconds
    #[builder(default = Duration::from_secs(30))]
    pub backoff_reset_after: Duration,
}

impl Default for ManagedWsConfig {
    fn default() -> Self {
        Self::builder().build()
    }
}

// Serialized topics let WASM callers skip a typed `Topic` round-trip.
enum WsCommand {
    Subscribe(Vec<String>, Option<RequestId>),
    Unsubscribe(Vec<String>, Option<RequestId>),
    Send(ClientMessage),
}

/// Cloneable command handle for a [`ManagedWebsocket`].
///
/// `Clone + Send + Sync` — share across tasks without a `Mutex`.
#[derive(Clone)]
pub struct ManagedWsSender {
    cmd_tx: mpsc::Sender<WsCommand>,
}

impl ManagedWsSender {
    /// Returns `true` once the background task has stopped accepting commands.
    pub fn is_closed(&self) -> bool {
        self.cmd_tx.is_closed()
    }

    /// Subscribe to topics. The subscription is tracked and replayed on reconnect.
    ///
    /// Fire-and-forget; the server ack arrives as a [`WsEvent::Message`].
    pub fn subscribe(
        &self,
        topics: impl IntoIterator<Item = Topic>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        let params: Vec<String> = topics.into_iter().map(|t| t.to_string()).collect();
        self.try_send_cmd(WsCommand::Subscribe(params, id))
    }

    /// Subscribe using pre-serialized topic strings (e.g. `"BTC-USD@aggTrade"`).
    ///
    /// For binding layers (WASM/JS) that already hold string topics; prefer
    /// [`subscribe`](Self::subscribe) from Rust.
    pub fn subscribe_raw(
        &self,
        topics: impl IntoIterator<Item = String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        let params: Vec<String> = topics.into_iter().collect();
        self.try_send_cmd(WsCommand::Subscribe(params, id))
    }

    /// Send an application-level ping.
    ///
    /// The server answers with a `Pong`, which arrives as a
    /// [`WsEvent::Message`] and — unlike a protocol-level ping/pong, which is
    /// handled inside the transport and never surfaces here — resets the
    /// [`idle_timeout`](ManagedWsConfig::idle_timeout) clock. On a connection
    /// whose subscriptions only speak when something changes, this is the
    /// only way to tell a quiet server from a wedged one.
    pub fn ping(&self, id: Option<RequestId>) -> Result<(), ManagedWsError> {
        self.try_send_cmd(WsCommand::Send(ClientMessage::Ping { id }))
    }

    /// Unsubscribe from topics. Removes them from the replay list.
    pub fn unsubscribe(
        &self,
        topics: impl IntoIterator<Item = Topic>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        let params: Vec<String> = topics.into_iter().map(|t| t.to_string()).collect();
        self.try_send_cmd(WsCommand::Unsubscribe(params, id))
    }

    /// Raw-string counterpart of [`unsubscribe`](Self::unsubscribe).
    pub fn unsubscribe_raw(
        &self,
        topics: impl IntoIterator<Item = String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        let params: Vec<String> = topics.into_iter().collect();
        self.try_send_cmd(WsCommand::Unsubscribe(params, id))
    }

    /// Submit a base64-encoded signed transaction over WebSocket.
    pub fn submit(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.try_send_cmd(WsCommand::Send(ClientMessage::Submit {
            id,
            params: OrderParams { tx: tx.into() },
        }))
    }

    /// Submit a signed transaction over WebSocket, base64-encoding internally.
    pub fn submit_tx(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.submit(base64, id)
            .map_err(|e| WSErrors::WsError(e.to_string()))
    }

    /// Place an order via WebSocket.
    ///
    /// Legacy wrapper around `ORDER.PLACE`; prefer [`Self::submit`] or [`Self::submit_tx`].
    #[allow(deprecated)]
    pub fn order_place(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.try_send_cmd(WsCommand::Send(ClientMessage::OrderPlace {
            id,
            params: OrderParams { tx: tx.into() },
        }))
    }

    /// Cancel an order via WebSocket.
    ///
    /// Legacy wrapper around `ORDER.CANCEL`; prefer [`Self::submit`] or [`Self::submit_tx`].
    #[allow(deprecated)]
    pub fn order_cancel(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.try_send_cmd(WsCommand::Send(ClientMessage::OrderCancel {
            id,
            params: OrderParams { tx: tx.into() },
        }))
    }

    /// Amend an order via WebSocket.
    ///
    /// Legacy wrapper around `ORDER.AMEND`; prefer [`Self::submit`] or [`Self::submit_tx`].
    #[allow(deprecated)]
    pub fn order_amend(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.try_send_cmd(WsCommand::Send(ClientMessage::OrderAmend {
            id,
            params: OrderParams { tx: tx.into() },
        }))
    }

    /// Cancel all open orders for a market via WebSocket.
    ///
    /// Legacy wrapper around `ORDER.CANCEL_ALL`; prefer [`Self::submit`] or [`Self::submit_tx`].
    #[allow(deprecated)]
    pub fn order_cancel_all(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.try_send_cmd(WsCommand::Send(ClientMessage::OrderCancelAll {
            id,
            params: OrderParams { tx: tx.into() },
        }))
    }

    /// Place an order using a signed [`Transaction`]. Base64-encodes internally.
    ///
    /// Returns `SDKResult` rather than `ManagedWsError` because encoding can fail too.
    ///
    /// [`Transaction`]: crate::SignedTransaction
    pub fn place_order(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.order_place(base64, id)
            .map_err(|e| WSErrors::WsError(e.to_string()))
    }

    /// Cancel an order using a signed [`Transaction`]. Base64-encodes internally.
    ///
    /// [`Transaction`]: crate::SignedTransaction
    pub fn cancel_order(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.order_cancel(base64, id)
            .map_err(|e| WSErrors::WsError(e.to_string()))
    }

    /// Amend an order using a signed [`Transaction`]. Base64-encodes internally.
    ///
    /// [`Transaction`]: crate::SignedTransaction
    pub fn amend_order(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.order_amend(base64, id)
            .map_err(|e| WSErrors::WsError(e.to_string()))
    }

    /// Cancel all open orders using a signed [`Transaction`]. Base64-encodes internally.
    ///
    /// [`Transaction`]: crate::SignedTransaction
    pub fn cancel_all_orders(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.order_cancel_all(base64, id)
            .map_err(|e| WSErrors::WsError(e.to_string()))
    }

    fn try_send_cmd(&self, cmd: WsCommand) -> Result<(), ManagedWsError> {
        // `Sender::clone` is an Arc bump; lets `try_send` (needs `&mut`) work from `&self`.
        let mut tx = self.cmd_tx.clone();
        tx.try_send(cmd).map_err(|e| {
            if e.is_full() {
                ManagedWsError::Busy
            } else {
                ManagedWsError::Stopped
            }
        })
    }
}

/// Receive half of a split [`ManagedWebsocket`].
///
/// Dropping this handle or calling [`stop`](Self::stop) stops the background task.
pub struct ManagedWsReceiver {
    event_rx: mpsc::Receiver<WsEvent>,
    // Held, never sent on. Dropping signals shutdown to the background task.
    _shutdown_tx: oneshot::Sender<()>,
}

impl ManagedWsReceiver {
    /// Receive the next event from the WebSocket.
    ///
    /// Returns `None` when the background task has stopped.
    pub async fn recv(&mut self) -> Option<WsEvent> {
        self.event_rx.next().await
    }

    /// Stop the managed WebSocket and its background task.
    pub fn stop(self) {}
}

/// Auto-reconnecting WebSocket handle.
///
/// `Send + Sync` — safe to share across async tasks without a `Mutex`.
///
/// Subscribe/unsubscribe/order calls are fire-and-forget; server acks arrive as
/// [`WsEvent::Message`]. Dropping the handle or calling [`stop`](Self::stop) ends the background
/// task immediately, even mid-reconnect.
pub struct ManagedWebsocket {
    event_rx: mpsc::Receiver<WsEvent>,
    sender: ManagedWsSender,
    // Held, never sent on. Dropping signals shutdown to the background task.
    _shutdown_tx: oneshot::Sender<()>,
}

impl ManagedWebsocket {
    /// Connect with default backoff and automatic subscription replay.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        doc = "Uses [`tokio::spawn`] on native targets."
    )]
    #[cfg_attr(
        target_arch = "wasm32",
        doc = "Uses [`wasm_bindgen_futures::spawn_local`] on wasm targets."
    )]
    pub async fn connect(client: &Client) -> Result<ManagedWebsocket, WSErrors> {
        Self::connect_with(client, ManagedWsConfig::default()).await
    }

    /// Like [`connect`](Self::connect) but takes an explicit [`ManagedWsConfig`].
    pub async fn connect_with(
        client: &Client,
        config: ManagedWsConfig,
    ) -> Result<ManagedWebsocket, WSErrors> {
        let ws = client
            .connect_ws()
            .maybe_config(config.ws_config.clone())
            .call()
            .await?;

        let (event_tx, event_rx) = mpsc::channel(config.channel_capacity);
        let (cmd_tx, cmd_rx) = mpsc::channel(CMD_CHANNEL_CAPACITY);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        let inner = ManagedWsClient::from_client(client);

        spawn(async move {
            run_managed_ws(inner, ws, config, event_tx, cmd_rx, shutdown_rx).await;
        });

        Ok(ManagedWebsocket {
            event_rx,
            sender: ManagedWsSender { cmd_tx },
            _shutdown_tx: shutdown_tx,
        })
    }

    /// Split into a cloneable [`ManagedWsSender`] and single-consumer [`ManagedWsReceiver`].
    ///
    /// Dropping all senders does not stop the receiver; dropping the receiver stops the task.
    pub fn split(self) -> (ManagedWsSender, ManagedWsReceiver) {
        (
            self.sender,
            ManagedWsReceiver {
                event_rx: self.event_rx,
                _shutdown_tx: self._shutdown_tx,
            },
        )
    }

    /// Clone a [`ManagedWsSender`] without consuming this handle.
    pub fn sender(&self) -> ManagedWsSender {
        self.sender.clone()
    }

    /// Receive the next event from the WebSocket.
    ///
    /// Returns `None` when the background task has stopped (after permanent
    /// disconnection or [`stop`](Self::stop)).
    pub async fn recv(&mut self) -> Option<WsEvent> {
        self.event_rx.next().await
    }

    /// Subscribe to topics. The subscription is tracked and replayed on reconnect.
    ///
    /// Fire-and-forget; the server ack arrives as a [`WsEvent::Message`].
    pub fn subscribe(
        &self,
        topics: impl IntoIterator<Item = Topic>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.subscribe(topics, id)
    }

    /// Subscribe using pre-serialized topic strings (e.g. `"BTC-USD@aggTrade"`).
    ///
    /// For binding layers (WASM/JS) that already hold string topics; prefer
    /// [`subscribe`](Self::subscribe) from Rust.
    pub fn subscribe_raw(
        &self,
        topics: impl IntoIterator<Item = String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.subscribe_raw(topics, id)
    }

    /// Send an application-level ping.
    ///
    /// The server answers with a `Pong`, which arrives as a
    /// [`WsEvent::Message`] and — unlike a protocol-level ping/pong, which is
    /// handled inside the transport and never surfaces here — resets the
    /// [`idle_timeout`](ManagedWsConfig::idle_timeout) clock. On a connection
    /// whose subscriptions only speak when something changes, this is the
    /// only way to tell a quiet server from a wedged one.
    pub fn ping(&self, id: Option<RequestId>) -> Result<(), ManagedWsError> {
        self.sender.ping(id)
    }

    /// Unsubscribe from topics. Removes them from the replay list.
    pub fn unsubscribe(
        &self,
        topics: impl IntoIterator<Item = Topic>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.unsubscribe(topics, id)
    }

    /// Raw-string counterpart of [`unsubscribe`](Self::unsubscribe).
    pub fn unsubscribe_raw(
        &self,
        topics: impl IntoIterator<Item = String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.unsubscribe_raw(topics, id)
    }

    /// Submit a base64-encoded signed transaction over WebSocket.
    pub fn submit(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.submit(tx, id)
    }

    /// Submit a signed transaction over WebSocket, base64-encoding internally.
    pub fn submit_tx(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        self.sender.submit_tx(signed, id)
    }

    /// Place an order via WebSocket.
    ///
    /// Legacy wrapper around `ORDER.PLACE`; prefer [`Self::submit`] or [`Self::submit_tx`].
    pub fn order_place(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.order_place(tx, id)
    }

    /// Cancel an order via WebSocket.
    ///
    /// Legacy wrapper around `ORDER.CANCEL`; prefer [`Self::submit`] or [`Self::submit_tx`].
    pub fn order_cancel(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.order_cancel(tx, id)
    }

    /// Amend an order via WebSocket.
    ///
    /// Legacy wrapper around `ORDER.AMEND`; prefer [`Self::submit`] or [`Self::submit_tx`].
    pub fn order_amend(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.order_amend(tx, id)
    }

    /// Cancel all open orders for a market via WebSocket.
    ///
    /// Legacy wrapper around `ORDER.CANCEL_ALL`; prefer [`Self::submit`] or [`Self::submit_tx`].
    pub fn order_cancel_all(
        &self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> Result<(), ManagedWsError> {
        self.sender.order_cancel_all(tx, id)
    }

    /// Place an order using a signed [`Transaction`]. Base64-encodes internally.
    ///
    /// Returns `SDKResult` rather than `ManagedWsError` because encoding can fail too.
    ///
    /// [`Transaction`]: crate::SignedTransaction
    pub fn place_order(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        self.sender.place_order(signed, id)
    }

    /// Cancel an order using a signed [`Transaction`]. Base64-encodes internally.
    ///
    /// [`Transaction`]: crate::SignedTransaction
    pub fn cancel_order(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        self.sender.cancel_order(signed, id)
    }

    /// Amend an order using a signed [`Transaction`]. Base64-encodes internally.
    ///
    /// [`Transaction`]: crate::SignedTransaction
    pub fn amend_order(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        self.sender.amend_order(signed, id)
    }

    /// Cancel all open orders using a signed [`Transaction`]. Base64-encodes internally.
    ///
    /// [`Transaction`]: crate::SignedTransaction
    pub fn cancel_all_orders(
        &self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> Result<(), WSErrors> {
        self.sender.cancel_all_orders(signed, id)
    }

    /// Stop the managed WebSocket and its background task.
    ///
    /// The task exits at its next await point without draining pending commands; `recv()` then
    /// returns `None`.
    pub fn stop(self) {
        // Dropping `_shutdown_tx` closes the oneshot, bypassing the cmd queue.
    }
}

// Explicitly `Send + Sync` on all targets so callers can share it without a `Mutex`.

/// Convenience wrapper on [`Client`] that forwards to [`ManagedWebsocket::connect`].
#[bon]
impl Client {
    #[builder]
    pub async fn connect_ws_managed(
        &self,
        config: Option<ManagedWsConfig>,
    ) -> Result<ManagedWebsocket, WSErrors> {
        match config {
            Some(c) => ManagedWebsocket::connect_with(self, c).await,
            None => ManagedWebsocket::connect(self).await,
        }
    }
}

/// Minimal client data needed by the background task for reconnection.
struct ManagedWsClient {
    ws_client: reqwest::Client,
    ws_url: String,
    auth: Option<AuthTokenCache>,
}

impl ManagedWsClient {
    fn from_client(client: &Client) -> Self {
        Self {
            ws_client: client.ws_client.clone(),
            ws_url: client.ws_url().to_string(),
            auth: client.auth.clone(),
        }
    }

    async fn connect(
        &self,
        ws_config: &Option<WebsocketConfig>,
    ) -> Result<WebsocketHandle, WSErrors> {
        let config = ws_config.clone().unwrap_or_default();
        let auth_header = self.auth.as_ref().map(AuthTokenCache::header);
        WebsocketHandle::connect(
            &self.ws_client,
            &self.ws_url,
            &config,
            auth_header.as_deref(),
        )
        .await
    }
}

/// Spawn a background future on the target's executor.
///
/// Native uses [`tokio::spawn`] (`Send`); wasm uses [`wasm_bindgen_futures::spawn_local`].
#[cfg(not(target_arch = "wasm32"))]
fn spawn<F>(fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(fut);
}

#[cfg(target_arch = "wasm32")]
fn spawn<F>(fut: F)
where
    F: std::future::Future<Output = ()> + 'static,
{
    wasm_bindgen_futures::spawn_local(fut);
}

/// Persistent state carried across reconnect cycles.
///
/// Backoff persists across disconnects and resets only after a connection stays up for
/// `backoff_reset_after`, so accept-then-drop servers still get exponential relief.
struct ReconnectState {
    backoff: Duration,
    /// When the current connection was established; set by [`run_managed_ws`] on entry.
    connected_since: Option<Instant>,
}

/// Recovery events retained when the event channel is full so they flush as soon as space opens.
struct PendingEvents {
    reconnected: bool,
    dropped: u64,
}

enum FlushResult {
    Clear,
    Full,
    Closed,
}

impl PendingEvents {
    fn is_empty(&self) -> bool {
        !self.reconnected && self.dropped == 0
    }

    fn try_flush(&mut self, event_tx: &mut mpsc::Sender<WsEvent>) -> FlushResult {
        if self.reconnected {
            match event_tx.try_send(WsEvent::Reconnected) {
                Ok(()) => self.reconnected = false,
                Err(e) if e.is_full() => return FlushResult::Full,
                Err(_) => return FlushResult::Closed,
            }
        }
        if self.dropped > 0 {
            match event_tx.try_send(WsEvent::Lagged(self.dropped)) {
                Ok(()) => self.dropped = 0,
                Err(e) if e.is_full() => return FlushResult::Full,
                Err(_) => return FlushResult::Closed,
            }
        }
        FlushResult::Clear
    }
}

/// Background task that manages the WebSocket lifecycle.
async fn run_managed_ws(
    client: ManagedWsClient,
    mut ws: WebsocketHandle,
    config: ManagedWsConfig,
    mut event_tx: mpsc::Sender<WsEvent>,
    mut cmd_rx: mpsc::Receiver<WsCommand>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let mut active_topics: HashSet<String> = HashSet::new();
    let mut last_msg = Instant::now();
    let mut last_ping_sent: Option<Instant> = None;
    let mut pending_events = PendingEvents {
        reconnected: false,
        dropped: 0,
    };
    let mut cmd_closed = false;
    let mut state = ReconnectState {
        backoff: config.initial_backoff.max(MIN_BACKOFF),
        connected_since: Some(Instant::now()),
    };

    /// One completed branch of the per-iteration select.
    ///
    /// `Recv` is boxed: `ServerMessage` is ~340 bytes.
    enum Branch {
        Shutdown,
        EventReady(Result<(), mpsc::SendError>),
        Recv(Result<Box<ServerMessage>, WSErrors>),
        Cmd(Option<WsCommand>),
        Heartbeat,
        Idle,
    }

    loop {
        let idle_remaining = if config.idle_timeout.is_zero() {
            None
        } else {
            Some(config.idle_timeout.saturating_sub(last_msg.elapsed()))
        };
        let heartbeat_remaining = if config.heartbeat_interval.is_zero() || last_ping_sent.is_some()
        {
            None
        } else {
            Some(config.heartbeat_interval.saturating_sub(last_msg.elapsed()))
        };

        // Scoped so the fused futures borrowing `ws`/`cmd_rx`/`event_tx` drop before the match.
        let branch = {
            let event_ready_fut = if pending_events.is_empty() {
                Either::Right(pending::<Result<(), mpsc::SendError>>())
            } else {
                Either::Left(future::poll_fn(|cx| event_tx.poll_ready(cx)))
            }
            .fuse();
            let recv_fut = ws.recv().fuse();
            let cmd_fut = if cmd_closed {
                Either::Right(pending::<Option<WsCommand>>())
            } else {
                Either::Left(cmd_rx.next())
            }
            .fuse();
            let heartbeat_fut = match heartbeat_remaining {
                Some(d) => Either::Left(Delay::new(d)),
                None => Either::Right(pending::<()>()),
            }
            .fuse();
            let idle_fut = match idle_remaining {
                Some(d) => Either::Left(Delay::new(d)),
                None => Either::Right(pending::<()>()),
            }
            .fuse();
            futures::pin_mut!(event_ready_fut, recv_fut, cmd_fut, heartbeat_fut, idle_fut);

            futures::select! {
                _ = (&mut shutdown_rx).fuse() => Branch::Shutdown,
                r = event_ready_fut => Branch::EventReady(r),
                r = recv_fut => Branch::Recv(r.map(Box::new)),
                c = cmd_fut => Branch::Cmd(c),
                _ = heartbeat_fut => Branch::Heartbeat,
                _ = idle_fut => Branch::Idle,
            }
        };

        match branch {
            Branch::Shutdown => {
                debug!("shutdown signaled, stopping managed ws");
                return;
            }
            Branch::EventReady(Ok(())) => {
                if matches!(pending_events.try_flush(&mut event_tx), FlushResult::Closed) {
                    debug!("event receiver dropped, stopping managed ws");
                    return;
                }
            }
            Branch::EventReady(Err(_)) => {
                debug!("event receiver dropped, stopping managed ws");
                return;
            }
            Branch::Recv(Ok(msg)) => {
                // Server proved it's alive — reset the idle and heartbeat clocks.
                last_msg = Instant::now();
                last_ping_sent = None;
                match pending_events.try_flush(&mut event_tx) {
                    FlushResult::Clear => {}
                    FlushResult::Full => {
                        pending_events.dropped = pending_events.dropped.saturating_add(1);
                        continue;
                    }
                    FlushResult::Closed => {
                        debug!("event receiver dropped, stopping managed ws");
                        return;
                    }
                }
                match event_tx.try_send(WsEvent::Message(msg)) {
                    Ok(()) => {}
                    Err(e) if e.is_full() => {
                        warn!("event channel full, dropping message — consumer too slow");
                        pending_events.dropped = 1;
                    }
                    Err(_) => {
                        debug!("event receiver dropped, stopping managed ws");
                        return;
                    }
                }
            }
            Branch::Recv(Err(e)) => {
                match &e {
                    WSErrors::WsClosed { code, reason } => {
                        warn!(?code, %reason, "WebSocket disconnected, reconnecting");
                    }
                    WSErrors::WsStreamEnded => {
                        warn!("WebSocket stream ended, reconnecting");
                    }
                    _ => {
                        warn!(?e, "WebSocket error, reconnecting");
                    }
                }
                if do_reconnect(
                    &client,
                    &config,
                    &active_topics,
                    &mut event_tx,
                    &mut ws,
                    &mut shutdown_rx,
                    &mut state,
                    &mut pending_events,
                )
                .await
                {
                    return;
                }
                last_msg = Instant::now();
                last_ping_sent = None;
            }
            Branch::Heartbeat => match ws.send(ClientMessage::Ping { id: None }).await {
                Ok(()) => {
                    last_ping_sent = Some(Instant::now());
                }
                Err(e) => {
                    warn!(?e, "heartbeat ping send failed, reconnecting");
                    if do_reconnect(
                        &client,
                        &config,
                        &active_topics,
                        &mut event_tx,
                        &mut ws,
                        &mut shutdown_rx,
                        &mut state,
                        &mut pending_events,
                    )
                    .await
                    {
                        return;
                    }
                    last_msg = Instant::now();
                    last_ping_sent = None;
                }
            },
            Branch::Idle => {
                let elapsed = last_msg.elapsed();
                warn!(
                    ?elapsed,
                    "no server messages within idle timeout, forcing reconnect"
                );
                if do_reconnect(
                    &client,
                    &config,
                    &active_topics,
                    &mut event_tx,
                    &mut ws,
                    &mut shutdown_rx,
                    &mut state,
                    &mut pending_events,
                )
                .await
                {
                    return;
                }
                last_msg = Instant::now();
                last_ping_sent = None;
            }
            Branch::Cmd(Some(WsCommand::Subscribe(params, id))) => {
                // Skip already-subscribed topics: the server may reject duplicates, and the set
                // drives replay.
                let new_params: Vec<String> = params
                    .into_iter()
                    .filter(|p| active_topics.insert(p.clone()))
                    .collect();
                if new_params.is_empty() {
                    debug!("subscribe: all topics already active, skipping wire send");
                } else if let Err(e) = ws
                    .send(ClientMessage::Subscribe {
                        id,
                        params: new_params,
                    })
                    .await
                {
                    debug!(?e, "subscribe send failed, will replay after reconnect");
                }
            }
            Branch::Cmd(Some(WsCommand::Unsubscribe(params, id))) => {
                // Dedup: only send for topics we're actually subscribed to.
                let to_send: Vec<String> = params
                    .into_iter()
                    .filter(|p| active_topics.remove(p))
                    .collect();
                if to_send.is_empty() {
                    debug!("unsubscribe: no matching active topics, skipping wire send");
                } else if let Err(e) = ws
                    .send(ClientMessage::Unsubscribe {
                        id,
                        params: to_send,
                    })
                    .await
                {
                    debug!(?e, "unsubscribe send failed");
                }
            }
            Branch::Cmd(Some(WsCommand::Send(msg))) => {
                if let Err(e) = ws.send(msg.clone()).await {
                    warn!(?e, "failed to send order message, reconnecting");
                    if do_reconnect(
                        &client,
                        &config,
                        &active_topics,
                        &mut event_tx,
                        &mut ws,
                        &mut shutdown_rx,
                        &mut state,
                        &mut pending_events,
                    )
                    .await
                    {
                        return;
                    }
                    // Retry once; if it fails again, the next iteration reconnects.
                    if let Err(e) = ws.send(msg).await {
                        warn!(?e, "retry after reconnect also failed");
                    }
                    last_msg = Instant::now();
                    last_ping_sent = None;
                }
            }
            Branch::Cmd(None) => {
                debug!("all command senders dropped; continuing until receiver stops");
                cmd_closed = true;
            }
        }
    }
}

/// Handle reconnection. Returns `true` if the task should stop.
#[allow(clippy::too_many_arguments)]
async fn do_reconnect(
    client: &ManagedWsClient,
    config: &ManagedWsConfig,
    active_topics: &HashSet<String>,
    event_tx: &mut mpsc::Sender<WsEvent>,
    ws: &mut WebsocketHandle,
    shutdown_rx: &mut oneshot::Receiver<()>,
    state: &mut ReconnectState,
    pending_events: &mut PendingEvents,
) -> bool {
    if matches!(pending_events.try_flush(event_tx), FlushResult::Closed) {
        return true;
    }
    match event_tx.try_send(WsEvent::Reconnecting) {
        Ok(()) => {}
        Err(e) if e.is_full() => {}
        Err(_) => return true,
    }

    // Reset backoff only after a stable connection (see `ReconnectState`).
    if let Some(t) = state.connected_since
        && t.elapsed() >= config.backoff_reset_after
    {
        debug!(
            uptime = ?t.elapsed(),
            "previous connection was stable; resetting backoff"
        );
        state.backoff = config.initial_backoff.max(MIN_BACKOFF);
    }
    state.connected_since = None;

    match reconnect(client, config, active_topics, event_tx, shutdown_rx, state).await {
        Ok(new_ws) => {
            *ws = new_ws;
            state.connected_since = Some(Instant::now());
            info!("reconnected successfully");
            pending_events.reconnected = true;
            match pending_events.try_flush(event_tx) {
                FlushResult::Clear => false,
                FlushResult::Full => {
                    warn!("event channel full, deferring Reconnected event until queue has space");
                    false
                }
                FlushResult::Closed => true,
            }
        }
        Err(ReconnectError::HandleDropped) => true,
        Err(err) => {
            let _ = event_tx.try_send(WsEvent::Disconnected(err.to_string()));
            true
        }
    }
}

/// Reconnect with exponential backoff + jitter and replay subscriptions.
///
/// Watches `shutdown_rx` during sleeps and between attempts. `state.backoff` is mutated in place.
async fn reconnect(
    client: &ManagedWsClient,
    config: &ManagedWsConfig,
    active_topics: &HashSet<String>,
    event_tx: &mpsc::Sender<WsEvent>,
    shutdown_rx: &mut oneshot::Receiver<()>,
    state: &mut ReconnectState,
) -> Result<WebsocketHandle, ReconnectError> {
    let max_backoff = config.max_backoff.max(MIN_BACKOFF);
    let mut attempts = 0u32;

    loop {
        if shutdown_observed(shutdown_rx) || event_tx.is_closed() {
            return Err(ReconnectError::HandleDropped);
        }

        attempts = next_reconnect_attempt(attempts, config.max_retries)?;

        // Jitter: add 0..50% of backoff to avoid thundering herd.
        let bound = (state.backoff.as_millis() as u64 / 2)
            .checked_add(1)
            .expect("halved jitter bound fits");
        let jitter_ms = rand::random::<u64>()
            .checked_rem(bound)
            .expect("jitter bound is nonzero");
        let delay = state
            .backoff
            .checked_add(Duration::from_millis(jitter_ms))
            .expect("reconnect delay fits");

        info!(attempt = attempts, delay = ?delay, backoff = ?state.backoff, "attempting reconnect");

        match future::select(Delay::new(delay), &mut *shutdown_rx).await {
            Either::Left(_) => {}
            Either::Right(_) => return Err(ReconnectError::HandleDropped),
        }

        let connect_fut = client.connect(&config.ws_config);
        let connect_result = match future::select(Box::pin(connect_fut), &mut *shutdown_rx).await {
            Either::Left((r, _)) => r,
            Either::Right(_) => return Err(ReconnectError::HandleDropped),
        };

        match connect_result {
            Ok(mut ws) => {
                if !active_topics.is_empty() {
                    let params: Vec<String> = active_topics.iter().cloned().collect();
                    debug!(count = params.len(), "replaying subscriptions");
                    if let Err(e) = ws.send(ClientMessage::Subscribe { id: None, params }).await {
                        if matches!(&e, WSErrors::WsStreamEnded | WSErrors::WsClosed { .. }) {
                            warn!(?e, "replay send lost connection, retrying");
                            state.backoff = state
                                .backoff
                                .checked_mul(2)
                                .expect("reconnect backoff fits")
                                .min(max_backoff);
                            continue;
                        }
                        return Err(ReconnectError::ReplayFailed(e));
                    }
                }
                return Ok(ws);
            }
            Err(e) => {
                warn!(?e, attempt = attempts, "reconnect failed");
                state.backoff = state
                    .backoff
                    .checked_mul(2)
                    .expect("reconnect backoff fits")
                    .min(max_backoff);
            }
        }
    }
}

/// Returns `true` if shutdown has been signaled (sender sent, dropped, or the
/// receiver is otherwise resolved).
fn shutdown_observed(rx: &mut oneshot::Receiver<()>) -> bool {
    !matches!(rx.try_recv(), Ok(None))
}

fn next_reconnect_attempt(attempts: u32, max_retries: Option<u32>) -> Result<u32, ReconnectError> {
    if let Some(max) = max_retries
        && attempts >= max
    {
        return Err(ReconnectError::RetriesExhausted(max));
    }
    Ok(attempts.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_budget_stops_before_an_extra_attempt_and_unlimited_never_exhausts() {
        for (attempts, limit, expected) in [
            (0, Some(0), None),
            (0, Some(2), Some(1)),
            (1, Some(2), Some(2)),
            (2, Some(2), None),
            (u32::MAX - 1, Some(u32::MAX), Some(u32::MAX)),
            (u32::MAX, Some(u32::MAX), None),
            (u32::MAX, None, Some(u32::MAX)),
        ] {
            match (next_reconnect_attempt(attempts, limit), expected) {
                (Ok(actual), Some(expected)) => assert_eq!(actual, expected),
                (Err(ReconnectError::RetriesExhausted(actual)), None) => {
                    assert_eq!(Some(actual), limit);
                }
                (actual, expected) => {
                    panic!("{attempts}, {limit:?}: {actual:?}, expected {expected:?}")
                }
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod native {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use axum::Router;
        use axum::response::IntoResponse;
        use axum::routing::get;
        use futures::SinkExt;
        use serde_json::Value;
        use tokio::net::TcpListener;
        use tokio::sync::mpsc as tokio_mpsc;
        use tokio::time::{sleep, timeout};
        use yawc::{Frame, IncomingUpgrade, OpCode, Options};

        use super::*;

        fn managed_client(url: String) -> ManagedWsClient {
            ManagedWsClient {
                ws_client: reqwest::Client::builder().http1_only().build().unwrap(),
                ws_url: url,
                auth: None,
            }
        }

        async fn spawn_managed(url: String, config: ManagedWsConfig) -> ManagedWebsocket {
            let client = managed_client(url);
            let ws = client.connect(&config.ws_config).await.unwrap();
            let (event_tx, event_rx) = mpsc::channel(config.channel_capacity);
            let (cmd_tx, cmd_rx) = mpsc::channel(CMD_CHANNEL_CAPACITY);
            let (shutdown_tx, shutdown_rx) = oneshot::channel();
            spawn(async move {
                run_managed_ws(client, ws, config, event_tx, cmd_rx, shutdown_rx).await;
            });
            ManagedWebsocket {
                event_rx,
                sender: ManagedWsSender { cmd_tx },
                _shutdown_tx: shutdown_tx,
            }
        }

        #[tokio::test]
        async fn heartbeat_keeps_quiet_connection_alive_past_idle_timeout() {
            let conns = Arc::new(AtomicUsize::new(0));
            let pings = Arc::new(AtomicUsize::new(0));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}/ws", listener.local_addr().unwrap());

            let c = conns.clone();
            let p = pings.clone();
            let app = Router::new().route(
                "/ws",
                get(move |ws: IncomingUpgrade| {
                    let c = c.clone();
                    let p = p.clone();
                    async move {
                        let (resp, upgraded) = ws.upgrade(Options::default()).unwrap();
                        tokio::spawn(async move {
                            c.fetch_add(1, Ordering::SeqCst);
                            let mut sock = upgraded.await.unwrap();
                            let connected =
                                r#"{"e":"status","E":0,"status":"connected","clientId":"hb"}"#;
                            sock.send(Frame::text(connected)).await.unwrap();
                            while let Ok(frame) = sock.next_frame().await {
                                if frame.opcode() == OpCode::Text
                                    && let Ok(v) = serde_json::from_slice::<Value>(frame.payload())
                                    && v["method"] == "PING"
                                {
                                    p.fetch_add(1, Ordering::SeqCst);
                                    let _ = sock.send(Frame::text(r#"{"e":"pong","E":1}"#)).await;
                                }
                            }
                        });
                        resp.into_response()
                    }
                }),
            );
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

            let config = ManagedWsConfig::builder()
                .heartbeat_interval(Duration::from_millis(40))
                .idle_timeout(Duration::from_millis(120))
                .build();
            let mut ws = spawn_managed(url, config).await;

            let deadline = Instant::now() + Duration::from_millis(240);
            let mut pongs = 0usize;
            while Instant::now() < deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                match timeout(remaining, ws.recv()).await {
                    Ok(Some(WsEvent::Message(_))) => pongs += 1,
                    Ok(Some(other)) => panic!("unexpected event during heartbeat: {other:?}"),
                    Ok(None) => panic!("stream ended unexpectedly"),
                    Err(_) => break,
                }
            }
            assert_eq!(conns.load(Ordering::SeqCst), 1);
            assert!(pings.load(Ordering::SeqCst) >= 2);
            assert!(pongs >= 2);
        }

        #[tokio::test]
        async fn slow_consumer_receives_lagged_count_before_next_message() {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}/ws", listener.local_addr().unwrap());
            let (trigger_tx, mut trigger_rx) = tokio_mpsc::channel::<()>(1);
            let trigger_tx = Arc::new(trigger_tx);

            let app = Router::new().route(
                "/ws",
                get(move |ws: IncomingUpgrade| {
                    let trigger_tx = trigger_tx.clone();
                    async move {
                        let (resp, upgraded) = ws.upgrade(Options::default()).unwrap();
                        tokio::spawn(async move {
                            let mut sock = upgraded.await.unwrap();
                            let connected =
                                r#"{"e":"status","E":0,"status":"connected","clientId":"lag"}"#;
                            sock.send(Frame::text(connected)).await.unwrap();
                            for id in 1..=5 {
                                let msg = format!(r#"{{"e":"pong","id":{id},"E":1}}"#);
                                sock.send(Frame::text(msg)).await.unwrap();
                            }
                            let _ = trigger_tx.send(()).await;
                            // Wait for the client to send ping before sending id=6.
                            while let Ok(frame) = sock.next_frame().await {
                                if frame.opcode() == OpCode::Text {
                                    let _ = sock
                                        .send(Frame::text(r#"{"e":"pong","id":6,"E":1}"#))
                                        .await;
                                    break;
                                }
                            }
                        });
                        resp.into_response()
                    }
                }),
            );
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

            let config = ManagedWsConfig::builder()
                .channel_capacity(2)
                .heartbeat_interval(Duration::ZERO)
                .idle_timeout(Duration::ZERO)
                .build();
            let mut ws = spawn_managed(url, config).await;

            timeout(Duration::from_secs(5), trigger_rx.recv())
                .await
                .unwrap()
                .unwrap();
            sleep(Duration::from_millis(50)).await;

            let mut buffered_ids = Vec::new();
            let mut lagged = None;
            while let Ok(Some(evt)) = timeout(Duration::from_millis(50), ws.recv()).await {
                match evt {
                    WsEvent::Message(m) if lagged.is_none() => {
                        buffered_ids.push(m.request_id().unwrap().as_u64());
                    }
                    WsEvent::Lagged(n) if lagged.is_none() => {
                        lagged = Some(n);
                        break;
                    }
                    other => panic!("unexpected event before quiet-stream Lagged: {other:?}"),
                }
            }
            // `futures::channel::mpsc` reserves an extra slot per sender, so `channel_capacity(2)`
            // buffers more than 2 items before dropping.
            assert!(
                (2..5).contains(&buffered_ids.len()),
                "buffered {buffered_ids:?}"
            );
            let expected_ids: Vec<u64> = (1..=buffered_ids.len() as u64).collect();
            assert_eq!(buffered_ids, expected_ids);
            let expected_dropped = 5 - buffered_ids.len() as u64;
            assert_eq!(lagged, Some(expected_dropped));

            ws.ping(Some(RequestId::new(6))).unwrap();
            let next = timeout(Duration::from_secs(5), ws.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(next, WsEvent::Message(m) if m.request_id() == Some(RequestId::new(6)))
            );
        }

        #[tokio::test]
        async fn reconnected_is_deferred_until_event_queue_has_space() {
            let conns = Arc::new(AtomicUsize::new(0));
            let (conn2_ready_tx, mut conn2_ready_rx) = tokio_mpsc::channel::<()>(1);
            let conn2_ready_tx = Arc::new(conn2_ready_tx);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}/ws", listener.local_addr().unwrap());

            let c = conns.clone();
            let app = Router::new().route(
                "/ws",
                get(move |ws: IncomingUpgrade| {
                    let c = c.clone();
                    let conn2_ready_tx = conn2_ready_tx.clone();
                    async move {
                        let (resp, upgraded) = ws.upgrade(Options::default()).unwrap();
                        tokio::spawn(async move {
                            let conn_id = c.fetch_add(1, Ordering::SeqCst) + 1;
                            let mut sock = upgraded.await.unwrap();
                            let connected =
                                r#"{"e":"status","E":0,"status":"connected","clientId":"def"}"#;
                            sock.send(Frame::text(connected)).await.unwrap();
                            if conn_id == 1 {
                                // Wait for subscribe, saturate the queue, then disconnect.
                                while let Ok(frame) = sock.next_frame().await {
                                    if frame.opcode() == OpCode::Text {
                                        break;
                                    }
                                }
                                for id in 1..=4 {
                                    let msg = format!(r#"{{"e":"pong","id":{id},"E":1}}"#);
                                    sock.send(Frame::text(msg)).await.unwrap();
                                }
                                sleep(Duration::from_millis(50)).await;
                                return;
                            }
                            while let Ok(frame) = sock.next_frame().await {
                                if frame.opcode() == OpCode::Text
                                    && let Ok(v) = serde_json::from_slice::<Value>(frame.payload())
                                {
                                    if v["method"] == "SUBSCRIBE" {
                                        let _ = conn2_ready_tx.send(()).await;
                                    } else if v["method"] == "PING" {
                                        let id = v["id"].as_u64().unwrap();
                                        let msg = format!(r#"{{"e":"pong","id":{id},"E":1}}"#);
                                        let _ = sock.send(Frame::text(msg)).await;
                                    }
                                }
                            }
                        });
                        resp.into_response()
                    }
                }),
            );
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

            let config = ManagedWsConfig::builder()
                .channel_capacity(1)
                .initial_backoff(Duration::from_millis(10))
                .max_backoff(Duration::from_millis(50))
                .heartbeat_interval(Duration::ZERO)
                .idle_timeout(Duration::ZERO)
                .build();
            let mut ws = spawn_managed(url, config).await;
            ws.subscribe([Topic::book_ticker("BTC-USD")], None).unwrap();

            timeout(Duration::from_secs(5), conn2_ready_rx.recv())
                .await
                .unwrap()
                .unwrap();
            sleep(Duration::from_millis(50)).await;

            // Drain without sending traffic on connection 2; `Reconnected` and `Lagged` must flush.
            let mut buffered_ids = Vec::new();
            let mut saw_reconnected = false;
            let mut lagged = None;
            while let Ok(Some(evt)) = timeout(Duration::from_millis(100), ws.recv()).await {
                match evt {
                    WsEvent::Message(m) => {
                        assert!(
                            !saw_reconnected,
                            "no new messages should precede ping after reconnect"
                        );
                        buffered_ids.push(m.request_id().unwrap().as_u64());
                    }
                    WsEvent::Reconnected => {
                        saw_reconnected = true;
                    }
                    WsEvent::Lagged(n) => {
                        assert!(saw_reconnected, "Reconnected must precede Lagged");
                        lagged = Some(n);
                        break;
                    }
                    other => panic!("unexpected event while draining deferred events: {other:?}"),
                }
            }
            assert!(!buffered_ids.is_empty());
            assert!(saw_reconnected, "deferred Reconnected event was dropped");
            assert_eq!(lagged, Some(4 - buffered_ids.len() as u64));

            ws.ping(Some(RequestId::new(99))).unwrap();
            let next = timeout(Duration::from_secs(5), ws.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(next, WsEvent::Message(m) if m.request_id() == Some(RequestId::new(99)))
            );
        }

        #[tokio::test]
        async fn reconnect_emits_reconnecting_replays_topics_and_emits_reconnected() {
            let conns = Arc::new(AtomicUsize::new(0));
            let (sub_tx, mut sub_rx) = tokio_mpsc::unbounded_channel::<(usize, Vec<String>)>();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}/ws", listener.local_addr().unwrap());

            let c = conns.clone();
            let app = Router::new().route(
                "/ws",
                get(move |ws: IncomingUpgrade| {
                    let c = c.clone();
                    let sub_tx = sub_tx.clone();
                    async move {
                        let (resp, upgraded) = ws.upgrade(Options::default()).unwrap();
                        tokio::spawn(async move {
                            let conn_id = c.fetch_add(1, Ordering::SeqCst) + 1;
                            let mut sock = upgraded.await.unwrap();
                            let connected =
                                r#"{"e":"status","E":0,"status":"connected","clientId":"rc"}"#;
                            sock.send(Frame::text(connected)).await.unwrap();
                            while let Ok(frame) = sock.next_frame().await {
                                if frame.opcode() == OpCode::Text
                                    && let Ok(v) = serde_json::from_slice::<Value>(frame.payload())
                                    && v["method"] == "SUBSCRIBE"
                                {
                                    let params = v["params"]
                                        .as_array()
                                        .unwrap()
                                        .iter()
                                        .map(|p| p.as_str().unwrap().to_owned())
                                        .collect();
                                    let _ = sub_tx.send((conn_id, params));
                                    if conn_id == 1 {
                                        // Drop the first connection to force a reconnect.
                                        return;
                                    }
                                }
                            }
                        });
                        resp.into_response()
                    }
                }),
            );
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

            let config = ManagedWsConfig::builder()
                .initial_backoff(Duration::from_millis(10))
                .max_backoff(Duration::from_millis(50))
                .heartbeat_interval(Duration::ZERO)
                .idle_timeout(Duration::ZERO)
                .build();
            let mut ws = spawn_managed(url, config).await;
            ws.subscribe([Topic::book_ticker("BTC-USD")], None).unwrap();

            assert_eq!(
                timeout(Duration::from_secs(5), sub_rx.recv())
                    .await
                    .unwrap()
                    .unwrap(),
                (1, vec!["BTC-USD@bookTicker".to_owned()])
            );
            assert!(matches!(
                timeout(Duration::from_secs(5), ws.recv())
                    .await
                    .unwrap()
                    .unwrap(),
                WsEvent::Reconnecting
            ));
            assert!(matches!(
                timeout(Duration::from_secs(5), ws.recv())
                    .await
                    .unwrap()
                    .unwrap(),
                WsEvent::Reconnected
            ));
            assert_eq!(
                timeout(Duration::from_secs(5), sub_rx.recv())
                    .await
                    .unwrap()
                    .unwrap(),
                (2, vec!["BTC-USD@bookTicker".to_owned()])
            );
        }

        #[tokio::test]
        async fn split_sender_and_receiver_work_concurrently_and_receiver_drop_stops_task() {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}/ws", listener.local_addr().unwrap());

            let app = Router::new().route(
                "/ws",
                get(move |ws: IncomingUpgrade| async move {
                    let (resp, upgraded) = ws.upgrade(Options::default()).unwrap();
                    tokio::spawn(async move {
                        let mut sock = upgraded.await.unwrap();
                        let connected =
                            r#"{"e":"status","E":0,"status":"connected","clientId":"split"}"#;
                        sock.send(Frame::text(connected)).await.unwrap();
                        while let Ok(frame) = sock.next_frame().await {
                            if frame.opcode() == OpCode::Text
                                && let Ok(v) = serde_json::from_slice::<Value>(frame.payload())
                                && v["method"] == "PING"
                            {
                                let id = v["id"].as_u64().unwrap();
                                let msg = format!(r#"{{"e":"pong","id":{id},"E":1}}"#);
                                let _ = sock.send(Frame::text(msg)).await;
                            }
                        }
                    });
                    resp.into_response()
                }),
            );
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

            let config = ManagedWsConfig::builder()
                .heartbeat_interval(Duration::ZERO)
                .idle_timeout(Duration::ZERO)
                .build();
            let ws = spawn_managed(url.clone(), config.clone()).await;
            let (tx, mut rx) = ws.split();
            let tx2 = tx.clone();
            tx.ping(Some(RequestId::new(11))).unwrap();
            drop(tx);
            drop(tx2);

            let evt = timeout(Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(evt, WsEvent::Message(ref m) if m.request_id() == Some(RequestId::new(11))),
                "receiver must keep getting messages after all senders drop; got {evt:?}"
            );
            rx.stop();

            // Dropping the receiver stops the background task even while a sender remains alive.
            let ws2 = spawn_managed(url, config).await;
            let (alive_tx, rx2) = ws2.split();
            assert!(!alive_tx.is_closed());
            drop(rx2);
            let deadline = Instant::now() + Duration::from_secs(2);
            while !alive_tx.is_closed() && Instant::now() < deadline {
                sleep(Duration::from_millis(10)).await;
            }
            assert!(alive_tx.is_closed());
        }
    }
}
