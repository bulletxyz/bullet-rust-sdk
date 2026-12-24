use std::time::Duration;

use bullet_rust_sdk::types::{ClientMessage, RequestId};
use bullet_rust_sdk::ws::client::{WebsocketConfig, WebsocketHandle};
use bullet_rust_sdk::ws::managed::{ManagedWebsocket, ManagedWsConfig, WsEvent};
use bullet_rust_sdk::ws::models::ServerMessage;
use js_sys::{Array, Function};
use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::client::WasmTradingApi;
use crate::errors::WasmResult;
use crate::transaction_builder::WasmTransaction;

#[wasm_bindgen(typescript_custom_section)]
const TS_WS_TYPES: &'static str = r#"export type WsEventType =
  | "message"
  | "reconnecting"
  | "reconnected"
  | "lagged"
  | "disconnected"
  | "unknown";

export type WsMessageType =
  | "status"
  | "data"
  | "pong"
  | "error"
  | "subscribe"
  | "unsubscribe"
  | "listSubscriptions"
  | "depthUpdate"
  | "aggTrade"
  | "bookTicker"
  | "markPrice"
  | "forceOrder"
  | "orderUpdate"
  | "marketStatus"
  | "degenPositionsChanged"
  | "degenPositionCompleted"
  | "degenResult"
  | "degenPrice"
  | "orderResult"
  | "unknown";

export type WsPriceLevel = readonly [price: string, qty: string];

export interface WsErrorPayload {
  param?: string;
  code: number;
  msg: string;
}

export interface WsStatusMessage {
  e: "status";
  E: number;
  status: string;
  clientId: string;
  reason?: string;
}

export interface WsDataMessage {
  e: "data";
  channel: string;
  symbol: string;
  E: number;
  mt: "s" | "u";
  data: unknown;
}

export interface WsPongMessage {
  e: "pong";
  id?: number;
  E: number;
}

export interface WsErrorMessage {
  e?: "error";
  id?: number;
  E: number;
  error: WsErrorPayload;
}

export interface WsMethodResult {
  e: "subscribe" | "unsubscribe";
  id?: number;
  E: number;
  result: string;
}

export interface WsListSubscriptionsMessage {
  e: "list_subscriptions";
  id?: number;
  E: number;
  result: string[];
}

export interface WsDepthUpdate {
  e: string;
  E: number;
  T: number;
  s: string;
  U: number;
  u: number;
  pu: number;
  b: WsPriceLevel[];
  a: WsPriceLevel[];
  mt: "s" | "u";
}

export interface WsAggTradeMessage {
  e: string;
  E: number;
  s: string;
  a: number;
  p: string;
  q: string;
  f: number;
  l: number;
  T: number;
  m: boolean;
  th: string;
  ua?: string;
  oi?: number;
  mk?: boolean;
  ff?: boolean;
  lq?: boolean;
  fe?: string;
  nf?: string;
  fa?: string;
  co?: number;
  sd?: string;
  ft?: string;
  z?: string;
  Z?: string;
  rs?: string;
}

export interface WsBookTickerMessage {
  e: string;
  u: number;
  E: number;
  T: number;
  s: string;
  b: string;
  B: string;
  a: string;
  A: string;
  mt: "s" | "u";
}

export interface WsMarkPriceMessage {
  e: string;
  E: number;
  s: string;
  p: string;
  i: string;
  P?: string;
  r: string;
  T?: number;
  th?: string;
  mark_execution_timestamp_us?: number;
  mark_event_number?: string;
}

export interface WsForceOrderDetails {
  s: string;
  S: string;
  o: string;
  f: string;
  q?: string;
  z?: string;
  p: string;
  ap: string;
  X: string;
  l: string;
  T: number;
  th: string;
  ua: string;
  oi: number;
  ti: number;
}

export interface WsForceOrderMessage {
  e: string;
  E: number;
  o: WsForceOrderDetails;
}

export interface WsOrderUpdateCommon {
  s: string;
  i: number;
  co?: number;
  X: string;
  x: string;
  T: number;
  th: string;
  ua?: string;
}

export interface WsPlaceOrderData extends WsOrderUpdateCommon {
  x: "NEW";
  S: string;
  o: string;
  f: string;
  p: string;
  q: string;
}

export interface WsCancelOrderData extends WsOrderUpdateCommon {
  x: "CANCELED";
}

export interface WsTradeFillData extends WsOrderUpdateCommon {
  x: "TRADE";
  S: string;
  p?: string;
  ap?: string;
  q?: string;
  l: string;
  L: string;
  n: string;
  N: string;
  m: boolean;
  isDegen?: boolean;
  t: number;
  rp: string;
  ft?: string;
  z?: string;
  Z?: string;
  rs?: string;
}

export interface WsOrderUpdateMessage {
  e: string;
  E: number;
  o: WsTradeFillData | WsPlaceOrderData | WsCancelOrderData;
}

export interface WsMarketStatusEntry {
  s: string;
  i: number;
  st: string;
  ps?: string;
  ch?: string;
}

export interface WsMarketStatusMessage {
  e: "marketStatusUpdate";
  E: number;
  mt: "s" | "u";
  m: WsMarketStatusEntry[];
}

export type WsTxStatus =
  | "processed"
  | "published"
  | "submitted"
  | "finalized"
  | "dropped"
  | "unknown";

export interface WsOrderResultPayload {
  tx_id: string;
  status: WsTxStatus;
  order_ids: number[];
  client_order_ids: number[];
}

export interface WsOrderResultMessage {
  e?: string;
  id?: number;
  E: number;
  results: WsOrderResultPayload;
}

export interface WsDegenPositionsChangedMessage {
  e: "degenPositionsChanged";
  E: number;
  sequence: string;
  marketId: number;
  symbol: string;
  baseAssetId: number;
  baseAsset: string;
  change: string;
  reason?: string;
}

export interface WsCompletedDegenPosition {
  id: string;
  address: string;
  marketId: number;
  asset: string;
  direction: string;
  size: string;
  entryPrice: string;
  exitPrice: string;
  wager: string;
  realizedPnl: string;
  fee: string;
  totalPayout: string;
  bonusPaid: string | null;
  creditMargin: string | null;
  cashMargin: string | null;
  creditReturn: string | null;
  creditLoss: string | null;
  cashPayout: string | null;
  status: string;
  closeReason: string;
  liquidationType: string | null;
  openedTimestampMicros: number;
  closedTimestampMicros: number;
  holdTimeMicros: number;
  closingTxHash: string;
}

export interface WsDegenPositionCompletedMessage {
  e: "degenPositionCompleted";
  E: number;
  sequence: string;
  position: WsCompletedDegenPosition;
}

export interface WsDegenResultMessage {
  e: "degenResult";
  E: number;
  sequence: string;
  openedTimestampMicros: number;
  closedTimestampMicros: number;
  size: string;
  entryPrice: string;
  exitPrice: string;
  realizedPnl: string;
  roiPercent?: string;
  wager?: string;
  closeReason: string;
}

export interface WsDegenPriceMessage {
  e: "degenPrice";
  E: number;
  symbol: string;
  run: string;
  price: string;
  publishTimestampMicros: number;
  executionTimestampMicros: number;
}

export type WsServerMessageData =
  | WsStatusMessage
  | WsDataMessage
  | WsPongMessage
  | WsErrorMessage
  | WsMethodResult
  | WsListSubscriptionsMessage
  | WsDepthUpdate
  | WsAggTradeMessage
  | WsBookTickerMessage
  | WsMarkPriceMessage
  | WsForceOrderMessage
  | WsOrderUpdateMessage
  | WsMarketStatusMessage
  | WsOrderResultMessage
  | WsDegenPositionsChangedMessage
  | WsDegenPositionCompletedMessage
  | WsDegenResultMessage
  | WsDegenPriceMessage;
"#;

#[wasm_bindgen]
extern "C" {
    /// Typed array parameter for subscribe/unsubscribe.
    #[wasm_bindgen(typescript_type = "Array<Topic>")]
    pub type TopicArray;
}

/// A message received from the WebSocket server.
///
/// @example
/// ```js
/// const msg = await ws.recv();
/// if (msg.type === "depthUpdate") {
///   console.log(msg.data);
/// }
/// ```
#[wasm_bindgen(js_name = ServerMessage)]
pub struct WasmServerMessage {
    inner: ServerMessage,
}

#[wasm_bindgen(js_class = ServerMessage)]
impl WasmServerMessage {
    /// The message type discriminant, e.g. `"depthUpdate"`, `"aggTrade"`, `"orderResult"`,
    /// `"degenResult"`, `"degenPrice"`, `"degenPositionsChanged"`, `"degenPositionCompleted"`,
    /// `"status"`, `"error"`, etc. All order RPC acks (`SUBMIT` and legacy `ORDER.*` methods)
    /// emit `"orderResult"`, with the wire action or method tag in `data.e`.
    /// @returns {WsMessageType}
    #[wasm_bindgen(getter, js_name = type, unchecked_return_type = "WsMessageType")]
    pub fn msg_type(&self) -> String {
        match &self.inner {
            ServerMessage::Tagged(t) => t.as_ref().to_string(),
            other => other.as_ref().to_string(),
        }
    }

    /// The message payload as a plain JS object. Nullable completed Degen position fields remain
    /// `null` rather than becoming `undefined`.
    /// @returns {WsServerMessageData}
    #[wasm_bindgen(getter, unchecked_return_type = "WsServerMessageData")]
    pub fn data(&self) -> JsValue {
        if matches!(&self.inner, ServerMessage::DegenPositionCompleted(_)) {
            let serializer = serde_wasm_bindgen::Serializer::new().serialize_missing_as_null(true);
            self.inner.serialize(&serializer).unwrap_or(JsValue::NULL)
        } else {
            serde_wasm_bindgen::to_value(&self.inner).unwrap_or(JsValue::NULL)
        }
    }

    /// `true` if this is an error message (tagged or untagged).
    /// @returns {boolean}
    #[wasm_bindgen(js_name = isError)]
    pub fn is_error(&self) -> bool {
        self.inner.is_error()
    }

    /// The request ID, if the message carried one.
    /// @returns {number | undefined}
    #[wasm_bindgen(js_name = requestId, getter)]
    pub fn request_id(&self) -> Option<u64> {
        self.inner.request_id().map(|id| id.as_u64())
    }
}

/// Handle to an active WebSocket connection.
#[wasm_bindgen(js_name = WebsocketHandle)]
pub struct WasmWebsocketHandle {
    pub(crate) inner: WebsocketHandle,
}

/// Resolve a JS value to a topic string.
/// Accepts either a plain string or a `Topic` object (calls `toString()`).
fn resolve_topic(v: JsValue) -> Option<String> {
    v.as_string().or_else(|| {
        let to_str = js_sys::Reflect::get(&v, &"toString".into()).ok()?;
        let func = to_str.dyn_ref::<Function>()?;
        func.call0(&v).ok()?.as_string()
    })
}

#[wasm_bindgen(js_class = WebsocketHandle)]
impl WasmWebsocketHandle {
    /// Receive the next server message.
    /// @returns {Promise<ServerMessage>}
    pub async fn recv(&mut self) -> WasmResult<WasmServerMessage> {
        let msg = self.inner.recv().await?;
        Ok(WasmServerMessage { inner: msg })
    }

    /// Subscribe to topics.
    /// @param {Array<Topic>} topics - Array of `Topic` objects, such as
    /// `[Topic.aggTrade("BTC-USD")]`.
    ///
    /// @param {number} [id] - Optional request ID for correlating the server response.
    ///
    /// @returns {Promise<void>}
    pub async fn subscribe(&mut self, topics: TopicArray, id: Option<u64>) -> WasmResult<()> {
        let arr: &Array = topics.unchecked_ref();
        let params: Vec<String> = arr.iter().filter_map(resolve_topic).collect();
        Ok(self
            .inner
            .send(ClientMessage::Subscribe {
                id: id.map(RequestId::new),
                params,
            })
            .await?)
    }

    /// Unsubscribe from topics.
    /// @param {Array<Topic>} topics - Array of `Topic` objects.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    pub async fn unsubscribe(&mut self, topics: TopicArray, id: Option<u64>) -> WasmResult<()> {
        let arr: &Array = topics.unchecked_ref();
        let params: Vec<String> = arr.iter().filter_map(resolve_topic).collect();
        Ok(self
            .inner
            .send(ClientMessage::Unsubscribe {
                id: id.map(RequestId::new),
                params,
            })
            .await?)
    }

    /// Request the list of active subscriptions.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = listSubscriptions)]
    pub async fn list_subscriptions(&mut self, id: Option<u64>) -> WasmResult<()> {
        Ok(self
            .inner
            .list_subscriptions(id.map(RequestId::new))
            .await?)
    }

    /// Submit a base64-encoded signed transaction via `SUBMIT`.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {bigint} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    pub async fn submit(&mut self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        Ok(self.inner.submit(tx, id.map(RequestId::new)).await?)
    }

    /// Submit a signed transaction object via `SUBMIT`.
    ///
    /// Convenience wrapper that handles base64 encoding internally.
    /// @param {Transaction} tx - A signed transaction.
    /// @param {bigint} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = submitTx)]
    pub async fn submit_tx(&mut self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        Ok(self
            .inner
            .submit_tx(&tx.inner, id.map(RequestId::new))
            .await?)
    }

    /// Place an order.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = orderPlace)]
    pub async fn order_place(&mut self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        Ok(self.inner.order_place(tx, id.map(RequestId::new)).await?)
    }

    /// Cancel an order.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = orderCancel)]
    pub async fn order_cancel(&mut self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        Ok(self.inner.order_cancel(tx, id.map(RequestId::new)).await?)
    }

    /// Amend an order.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = orderAmend)]
    pub async fn order_amend(&mut self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        Ok(self.inner.order_amend(tx, id.map(RequestId::new)).await?)
    }

    /// Cancel all open orders for a market.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = orderCancelAll)]
    pub async fn order_cancel_all(&mut self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        Ok(self
            .inner
            .order_cancel_all(tx, id.map(RequestId::new))
            .await?)
    }

    /// Place an order using a signed transaction object.
    ///
    /// Convenience wrapper that handles base64 encoding internally.
    /// @param {Transaction} tx - A signed transaction.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = placeOrder)]
    pub async fn place_order(&mut self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        Ok(self
            .inner
            .place_order(&tx.inner, id.map(RequestId::new))
            .await?)
    }

    /// Cancel an order using a signed transaction object.
    ///
    /// Convenience wrapper that handles base64 encoding internally.
    /// @param {Transaction} tx - A signed transaction.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = cancelOrder)]
    pub async fn cancel_order(&mut self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        Ok(self
            .inner
            .cancel_order(&tx.inner, id.map(RequestId::new))
            .await?)
    }

    /// Amend an order using a signed transaction object.
    ///
    /// Convenience wrapper that handles base64 encoding internally.
    /// @param {Transaction} tx - A signed transaction.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = amendOrder)]
    pub async fn amend_order(&mut self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        Ok(self
            .inner
            .amend_order(&tx.inner, id.map(RequestId::new))
            .await?)
    }

    /// Cancel all open orders using a signed transaction object.
    ///
    /// Convenience wrapper that handles base64 encoding internally.
    /// @param {Transaction} tx - A signed transaction.
    /// @param {number} [id] - Optional request ID for correlating the server response.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = cancelAllOrders)]
    pub async fn cancel_all_orders(
        &mut self,
        tx: &WasmTransaction,
        id: Option<u64>,
    ) -> WasmResult<()> {
        Ok(self
            .inner
            .cancel_all_orders(&tx.inner, id.map(RequestId::new))
            .await?)
    }
}

/// Configuration for a WebSocket connection.
#[wasm_bindgen(js_name = WebsocketConfig)]
pub struct WasmWebsocketConfig {
    inner: WebsocketConfig,
}

#[wasm_bindgen(js_class = WebsocketConfig)]
impl WasmWebsocketConfig {
    /// Create a new WebSocket configuration.
    /// @param {number} [connection_timeout] - Connection timeout in seconds.
    /// @returns {WebsocketConfig}
    #[wasm_bindgen]
    pub fn new(connection_timeout: Option<u64>) -> Self {
        Self {
            inner: WebsocketConfig::builder()
                .maybe_connection_timeout(connection_timeout.map(Duration::from_secs))
                .build(),
        }
    }
}

#[wasm_bindgen(js_class = Client)]
impl WasmTradingApi {
    /// Open a WebSocket connection with the default handshake timeout.
    /// @param {WebsocketConfig} [config] - Optional connection configuration.
    /// @returns {Promise<WebsocketHandle>}
    #[wasm_bindgen(js_name = connectWs)]
    pub async fn connect_ws(
        &self,
        config: Option<WasmWebsocketConfig>,
    ) -> WasmResult<WasmWebsocketHandle> {
        Ok(WasmWebsocketHandle {
            inner: self
                .inner
                .connect_ws()
                .maybe_config(config.map(|c| c.inner))
                .call()
                .await?,
        })
    }

    /// Open a managed (auto-reconnecting) WebSocket connection.
    ///
    /// Returns a `ManagedWebsocket` that handles reconnection with exponential
    /// backoff and replays subscriptions automatically.
    /// @param {ManagedWsConfig} [config] - Optional reconnection configuration.
    /// @returns {Promise<ManagedWebsocket>}
    #[wasm_bindgen(js_name = connectWsManaged)]
    pub async fn connect_ws_managed(
        &self,
        config: Option<WasmManagedWsConfig>,
    ) -> WasmResult<WasmManagedWebsocket> {
        let inner = match config {
            Some(c) => ManagedWebsocket::connect_with(&self.inner, c.inner).await?,
            None => ManagedWebsocket::connect(&self.inner).await?,
        };
        Ok(WasmManagedWebsocket { inner })
    }
}

/// Configuration for a managed WebSocket connection.
#[wasm_bindgen(js_name = ManagedWsConfig)]
pub struct WasmManagedWsConfig {
    inner: ManagedWsConfig,
}

#[wasm_bindgen(js_class = ManagedWsConfig)]
impl WasmManagedWsConfig {
    /// Create a managed WebSocket configuration.
    /// @param {bigint} [initialBackoffMs] - Initial reconnect backoff, in milliseconds (default
    /// 1000n).
    ///
    /// @param {bigint} [maxBackoffMs] - Maximum backoff ceiling, in milliseconds (default 30000n).
    ///
    /// @param {number} [maxRetries] - Maximum reconnect attempts before giving up (default:
    /// infinite).
    ///
    /// @param {number} [channelCapacity] - Event buffer size (default 10000).
    ///
    /// @param {bigint} [idleTimeoutMs] - Force a reconnect if no server message arrives in this
    /// window (default 60000n; pass 0n to disable).
    ///
    /// @param {bigint} [backoffResetAfterMs] - Reset exponential backoff after the connection has
    /// been up for this long (default 30000n).
    ///
    /// @param {bigint} [heartbeatIntervalMs] - Send an application-level ping after this much
    /// silence to keep idle detection alive (default 25000n; pass 0n to disable).
    ///
    /// @returns {ManagedWsConfig}
    #[wasm_bindgen(constructor)]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        initial_backoff_ms: Option<u64>,
        max_backoff_ms: Option<u64>,
        max_retries: Option<u32>,
        channel_capacity: Option<usize>,
        idle_timeout_ms: Option<u64>,
        backoff_reset_after_ms: Option<u64>,
        heartbeat_interval_ms: Option<u64>,
    ) -> Self {
        let inner = ManagedWsConfig::builder()
            .maybe_initial_backoff(initial_backoff_ms.map(Duration::from_millis))
            .maybe_max_backoff(max_backoff_ms.map(Duration::from_millis))
            .maybe_max_retries(max_retries)
            .maybe_channel_capacity(channel_capacity)
            .maybe_idle_timeout(idle_timeout_ms.map(Duration::from_millis))
            .maybe_backoff_reset_after(backoff_reset_after_ms.map(Duration::from_millis))
            .maybe_heartbeat_interval(heartbeat_interval_ms.map(Duration::from_millis))
            .build();
        Self { inner }
    }
}

/// An event from a managed WebSocket — a server message, reconnect lifecycle notice,
/// backpressure lag count, or terminal disconnect.
#[wasm_bindgen(js_name = WsEvent)]
pub struct WasmWsEvent {
    inner: WsEvent,
}

#[wasm_bindgen(js_class = WsEvent)]
impl WasmWsEvent {
    /// `"message" | "reconnecting" | "reconnected" | "lagged" | "disconnected"`.
    /// @returns {WsEventType}
    #[wasm_bindgen(getter, js_name = type, unchecked_return_type = "WsEventType")]
    pub fn event_type(&self) -> String {
        match &self.inner {
            WsEvent::Message(_) => "message",
            WsEvent::Reconnecting => "reconnecting",
            WsEvent::Reconnected => "reconnected",
            WsEvent::Lagged(_) => "lagged",
            WsEvent::Disconnected(_) => "disconnected",
            _ => "unknown",
        }
        .to_string()
    }

    /// Number of dropped events, present only when `type === "lagged"`.
    /// @returns {bigint | undefined}
    #[wasm_bindgen(getter)]
    pub fn dropped(&self) -> Option<u64> {
        match &self.inner {
            WsEvent::Lagged(count) => Some(*count),
            _ => None,
        }
    }

    /// The server message, present only when `type === "message"`.
    /// @returns {ServerMessage | undefined}
    #[wasm_bindgen(getter)]
    pub fn message(&self) -> Option<WasmServerMessage> {
        match &self.inner {
            WsEvent::Message(m) => Some(WasmServerMessage {
                inner: (**m).clone(),
            }),
            _ => None,
        }
    }

    /// Failure reason, present only when `type === "disconnected"`.
    /// @returns {string | undefined}
    #[wasm_bindgen(getter)]
    pub fn reason(&self) -> Option<String> {
        match &self.inner {
            WsEvent::Disconnected(s) => Some(s.clone()),
            _ => None,
        }
    }
}

/// Auto-reconnecting WebSocket handle for JS consumers.
///
/// See the Rust crate's `ManagedWebsocket` docs for semantics — this is a
/// thin 1:1 wrapper.
#[wasm_bindgen(js_name = ManagedWebsocket)]
pub struct WasmManagedWebsocket {
    inner: ManagedWebsocket,
}

#[wasm_bindgen(js_class = ManagedWebsocket)]
impl WasmManagedWebsocket {
    /// Await the next event from the socket.
    /// @returns {Promise<WsEvent | undefined>}
    pub async fn recv(&mut self) -> Option<WasmWsEvent> {
        self.inner.recv().await.map(|e| WasmWsEvent { inner: e })
    }

    /// Subscribe to topics (strings or `Topic` objects).
    /// @param {Array<Topic>} topics
    /// @param {number} [id]
    pub fn subscribe(&self, topics: TopicArray, id: Option<u64>) -> WasmResult<()> {
        let arr: &Array = topics.unchecked_ref();
        let params: Vec<String> = arr.iter().filter_map(resolve_topic).collect();
        self.inner.subscribe_raw(params, id.map(RequestId::new))?;
        Ok(())
    }

    /// Send an application-level ping. The server's pong arrives as a
    /// `WsEvent` and resets the connection's idle timer, which protocol-level
    /// ping/pong does not.
    /// @param {bigint} [id] - Optional request id, echoed in the pong.
    /// @returns {void}
    pub fn ping(&self, id: Option<u64>) -> WasmResult<()> {
        self.inner.ping(id.map(RequestId::new))?;
        Ok(())
    }

    /// Unsubscribe from topics.
    /// @param {Array<Topic>} topics
    /// @param {number} [id]
    pub fn unsubscribe(&self, topics: TopicArray, id: Option<u64>) -> WasmResult<()> {
        let arr: &Array = topics.unchecked_ref();
        let params: Vec<String> = arr.iter().filter_map(resolve_topic).collect();
        self.inner.unsubscribe_raw(params, id.map(RequestId::new))?;
        Ok(())
    }

    /// Submit a base64-encoded signed transaction via `SUBMIT` over the managed socket.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {bigint} [id] - Optional request ID for correlating the server response.
    /// @returns {void}
    pub fn submit(&self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        self.inner.submit(tx.to_string(), id.map(RequestId::new))?;
        Ok(())
    }

    /// Submit a signed transaction object via `SUBMIT` over the managed socket. Handles base64
    /// encoding internally.
    /// @param {Transaction} tx - A signed transaction.
    /// @param {bigint} [id] - Optional request ID for correlating the server response.
    /// @returns {void}
    #[wasm_bindgen(js_name = submitTx)]
    pub fn submit_tx(&self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        self.inner.submit_tx(&tx.inner, id.map(RequestId::new))?;
        Ok(())
    }

    /// Place an order over the managed socket.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {number} [id]
    #[wasm_bindgen(js_name = orderPlace)]
    pub fn order_place(&self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        self.inner
            .order_place(tx.to_string(), id.map(RequestId::new))?;
        Ok(())
    }

    /// Cancel an order over the managed socket.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {number} [id]
    #[wasm_bindgen(js_name = orderCancel)]
    pub fn order_cancel(&self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        self.inner
            .order_cancel(tx.to_string(), id.map(RequestId::new))?;
        Ok(())
    }

    /// Amend an order over the managed socket.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {number} [id]
    #[wasm_bindgen(js_name = orderAmend)]
    pub fn order_amend(&self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        self.inner
            .order_amend(tx.to_string(), id.map(RequestId::new))?;
        Ok(())
    }

    /// Cancel all open orders for a market over the managed socket.
    /// @param {string} tx - Base64-encoded signed transaction.
    /// @param {number} [id]
    #[wasm_bindgen(js_name = orderCancelAll)]
    pub fn order_cancel_all(&self, tx: &str, id: Option<u64>) -> WasmResult<()> {
        self.inner
            .order_cancel_all(tx.to_string(), id.map(RequestId::new))?;
        Ok(())
    }

    /// Place an order using a signed transaction object. Handles base64 internally.
    /// @param {Transaction} tx
    /// @param {number} [id]
    #[wasm_bindgen(js_name = placeOrder)]
    pub fn place_order(&self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        self.inner.place_order(&tx.inner, id.map(RequestId::new))?;
        Ok(())
    }

    /// Cancel an order using a signed transaction object. Handles base64 internally.
    /// @param {Transaction} tx
    /// @param {number} [id]
    #[wasm_bindgen(js_name = cancelOrder)]
    pub fn cancel_order(&self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        self.inner.cancel_order(&tx.inner, id.map(RequestId::new))?;
        Ok(())
    }

    /// Amend an order using a signed transaction object. Handles base64 internally.
    /// @param {Transaction} tx
    /// @param {number} [id]
    #[wasm_bindgen(js_name = amendOrder)]
    pub fn amend_order(&self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        self.inner.amend_order(&tx.inner, id.map(RequestId::new))?;
        Ok(())
    }

    /// Cancel all open orders using a signed transaction object. Handles base64 internally.
    /// @param {Transaction} tx
    /// @param {number} [id]
    #[wasm_bindgen(js_name = cancelAllOrders)]
    pub fn cancel_all_orders(&self, tx: &WasmTransaction, id: Option<u64>) -> WasmResult<()> {
        self.inner
            .cancel_all_orders(&tx.inner, id.map(RequestId::new))?;
        Ok(())
    }

    /// Stop the managed WebSocket and its background task.
    /// @returns {void}
    pub fn stop(self) {
        self.inner.stop();
    }
}
