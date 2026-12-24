//! Raw WebSocket transport; use [`super::managed::ManagedWebsocket`] for automatic reconnects.
//! Protocol ping/pong is handled internally. Unparseable messages become `ServerMessage::Unknown`.

#[cfg(target_arch = "wasm32")]
use std::ops::Deref;

use bon::{Builder, bon};
#[cfg(target_arch = "wasm32")]
use futures::StreamExt;
use futures::{FutureExt, SinkExt, select};
use futures_timer::Delay;
#[cfg(not(target_arch = "wasm32"))]
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
#[cfg(target_arch = "wasm32")]
use reqwest_websocket::Upgrade;
use tracing::{debug, warn};
#[cfg(not(target_arch = "wasm32"))]
use url::Url;
use web_time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use yawc::{Frame, HttpStream, OpCode, Options, WebSocket, WebSocketError};

use super::models::{ServerMessage, TaggedMessage};
use super::topics::Topic;
#[cfg(not(target_arch = "wasm32"))]
use crate::CloseCode;
use crate::errors::WSErrors;
use crate::types::{ClientMessage, OrderParams, RequestId};
use crate::{Client, SDKResult, SignedTransaction, Transaction};

const DEFAULT_CONNECTION_TIMEOUT_SECS: u64 = 10;

// Server messages stay far below this; yawc's bounds are exclusive.
#[cfg(not(target_arch = "wasm32"))]
const MAX_MESSAGE_SIZE: usize = 1 << 20;

// Matches the trading API: smaller messages rarely shrink.
#[cfg(not(target_arch = "wasm32"))]
const COMPRESSION_THRESHOLD: usize = 256;

#[cfg(not(target_arch = "wasm32"))]
type Socket = WebSocket<HttpStream>;
#[cfg(target_arch = "wasm32")]
type Socket = reqwest_websocket::WebSocket;

/// Raw socket handle: `Send`, but not `Sync`.
/// Give one task ownership and communicate through channels when sharing it.
/// Requests use optional IDs to correlate server acknowledgements; sending does not wait for one.
#[cfg_attr(
    target_arch = "wasm32",
    doc = "`Deref` exposes the underlying `reqwest_websocket::WebSocket`."
)]
pub struct WebsocketHandle {
    socket: Socket,
}

impl WebsocketHandle {
    pub(crate) async fn connect(
        ws_client: &reqwest::Client,
        ws_url: &str,
        config: &WebsocketConfig,
        auth_header: Option<&str>,
    ) -> SDKResult<Self, WSErrors> {
        let timeout = connection_delay(config.connection_timeout);
        let handshake = async {
            let socket = Self::open(ws_client, ws_url, config, auth_header).await?;
            let mut handle = Self { socket };
            handle.wait_for_connected().await?;
            Ok(handle)
        };
        select! {
            result = handshake.fuse() => result,
            _ = timeout.fuse() => Err(WSErrors::WsConnectionTimeout),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn open(
        ws_client: &reqwest::Client,
        ws_url: &str,
        config: &WebsocketConfig,
        auth_header: Option<&str>,
    ) -> SDKResult<Socket, WSErrors> {
        let url = Url::parse(ws_url).map_err(|e| WSErrors::WsConnectionError(e.to_string()))?;
        let mut options = Options::default()
            .with_limits(MAX_MESSAGE_SIZE + 1, MAX_MESSAGE_SIZE + 1)
            .with_utf8();
        if config.compression {
            options = options
                .with_low_latency_compression()
                .with_compression_threshold(COMPRESSION_THRESHOLD);
        }
        // `yawc::WebSocket::reqwest` accepts no per-call headers, so carry `Authorization` on a
        // handshake-scoped HTTP/1.1 client (matching `Client`'s `ws_client` settings).
        let client = match auth_header {
            Some(value) => {
                let mut headers = HeaderMap::new();
                let header_value = HeaderValue::from_str(value)
                    .map_err(|e| WSErrors::WsConnectionError(e.to_string()))?;
                headers.insert(AUTHORIZATION, header_value);
                reqwest::Client::builder()
                    .http1_only()
                    .connect_timeout(Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS))
                    .default_headers(headers)
                    .build()
                    .map_err(|e| WSErrors::WsConnectionError(e.to_string()))?
            }
            None => ws_client.clone(),
        };
        WebSocket::reqwest(url, client, options)
            .await
            .map_err(ws_error)
    }

    #[cfg(target_arch = "wasm32")]
    async fn open(
        ws_client: &reqwest::Client,
        ws_url: &str,
        _config: &WebsocketConfig,
        _auth_header: Option<&str>,
    ) -> SDKResult<Socket, WSErrors> {
        // Browser WebSockets cannot send custom upgrade headers.
        let response = ws_client.clone().get(ws_url).upgrade().send().await?;
        Ok(response.into_websocket().await?)
    }
}

/// WebSocket handshake configuration.
#[derive(Builder, Clone, Debug)]
pub struct WebsocketConfig {
    /// How long to wait for the server's "connected" message during handshake.
    ///
    /// Default: 10 seconds
    #[builder(default = Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS))]
    pub connection_timeout: Duration,

    /// Offer `permessage-deflate`, trading some CPU for less bandwidth.
    /// Native only: browsers negotiate compression themselves.
    ///
    /// Default: `true`
    #[builder(default = true)]
    pub compression: bool,
}

impl Default for WebsocketConfig {
    fn default() -> Self {
        Self::builder().build()
    }
}

#[cfg(target_arch = "wasm32")]
impl Deref for WebsocketHandle {
    type Target = reqwest_websocket::WebSocket;

    fn deref(&self) -> &Self::Target {
        &self.socket
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn ws_error(error: WebSocketError) -> WSErrors {
    match error {
        WebSocketError::ConnectionClosed => WSErrors::WsStreamEnded,
        WebSocketError::IoError(e) => WSErrors::WsConnectionError(e.to_string()),
        WebSocketError::Reqwest(e) => WSErrors::WsConnectionError(e.to_string()),
        e => WSErrors::WsError(e.to_string()),
    }
}

// A close frame without a code reads as `Normal`, as reqwest-websocket reported it.
#[cfg(not(target_arch = "wasm32"))]
fn close_error(frame: &Frame) -> WSErrors {
    WSErrors::WsClosed {
        code: frame
            .close_code()
            .map(|code| CloseCode::from(u16::from(code)))
            .unwrap_or_default(),
        reason: frame
            .close_reason()
            .ok()
            .flatten()
            .unwrap_or_default()
            .to_owned(),
    }
}

fn parse_server_message(data: &[u8]) -> ServerMessage {
    ServerMessage::from_json_bytes(data).unwrap_or_else(|e| {
        warn!(?e, "Failed to parse ServerMessage, returning Unknown");
        ServerMessage::Unknown(e.to_string(), String::from_utf8_lossy(data).into_owned())
    })
}

#[bon]
impl Client {
    /// Open a raw WebSocket connection.
    ///
    /// For production bots, prefer [`connect_ws_managed`](Client::connect_ws_managed)
    /// which handles reconnection automatically.
    #[builder]
    pub async fn connect_ws(
        &self,
        config: Option<WebsocketConfig>,
    ) -> SDKResult<WebsocketHandle, WSErrors> {
        let config = config.unwrap_or_default();
        let auth_header = self.auth_header();
        WebsocketHandle::connect(
            &self.ws_client,
            self.ws_url(),
            &config,
            auth_header.as_deref(),
        )
        .await
    }
}

fn connection_delay(timeout: Duration) -> Delay {
    // Note: web_time::Duration is std::time::Duration on native, but different on WASM.
    // The try_into() is needed for WASM compatibility.
    #[allow(clippy::useless_conversion)]
    Delay::new(timeout.try_into().unwrap_or(std::time::Duration::from_secs(
        DEFAULT_CONNECTION_TIMEOUT_SECS,
    )))
}

impl WebsocketHandle {
    async fn wait_for_connected(&mut self) -> SDKResult<(), WSErrors> {
        debug!("Waiting for connected message from websocket.");

        match self.recv().await? {
            ServerMessage::Tagged(TaggedMessage::Status(status))
                if status.status == "connected" =>
            {
                debug!("Successfully got connected message, continuing");
                Ok(())
            }
            other => Err(WSErrors::WsHandshakeFailed(format!("{other:?}"))),
        }
    }

    /// Serialize and send a request; read its acknowledgement with [`Self::recv`].
    pub async fn send(&mut self, msg: ClientMessage) -> SDKResult<(), WSErrors> {
        let string_msg = serde_json::to_string(&msg)?;
        #[cfg(not(target_arch = "wasm32"))]
        self.socket
            .send(Frame::text(string_msg))
            .await
            .map_err(ws_error)?;
        #[cfg(target_arch = "wasm32")]
        self.socket
            .send(reqwest_websocket::Message::Text(string_msg))
            .await?;
        Ok(())
    }

    /// Receive the next application message; protocol ping/pong is handled internally.
    ///
    /// Unparseable text returns [`ServerMessage::Unknown`] with the error and raw text.
    /// A close frame returns [`WSErrors::WsClosed`]; an exhausted stream returns
    /// [`WSErrors::WsStreamEnded`]. Transport errors propagate.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn recv(&mut self) -> SDKResult<ServerMessage, WSErrors> {
        loop {
            // yawc's `Stream` impl turns errors into `None`; `next_frame` keeps them.
            let frame = self.socket.next_frame().await.map_err(ws_error)?;
            match frame.opcode() {
                OpCode::Text | OpCode::Binary => return Ok(parse_server_message(frame.payload())),
                OpCode::Close => return Err(close_error(&frame)),
                _ => continue,
            }
        }
    }

    /// Receive the next application message; protocol ping/pong is handled internally.
    ///
    /// Unparseable text returns [`ServerMessage::Unknown`] with the error and raw text.
    /// A close frame returns [`WSErrors::WsClosed`]; an exhausted stream returns
    /// [`WSErrors::WsStreamEnded`]. Transport errors propagate.
    #[cfg(target_arch = "wasm32")]
    pub async fn recv(&mut self) -> SDKResult<ServerMessage, WSErrors> {
        while let Some(msg) = self.socket.next().await {
            match msg? {
                reqwest_websocket::Message::Text(text) => {
                    return Ok(parse_server_message(text.as_bytes()));
                }
                reqwest_websocket::Message::Binary(data) => return Ok(parse_server_message(&data)),
                reqwest_websocket::Message::Close { code, reason } => {
                    return Err(WSErrors::WsClosed { code, reason });
                }
                _ => continue,
            }
        }

        Err(WSErrors::WsStreamEnded)
    }

    /// Subscribe to topics; `id` correlates the server acknowledgement.
    ///
    /// ```no_run
    /// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
    /// use bullet_rust_sdk::{Client, OrderbookDepth, Topic};
    /// let client = Client::mainnet().await?;
    /// let mut ws = client.connect_ws().call().await?;
    /// ws.subscribe([Topic::depth("BTC-USD", OrderbookDepth::D20)], None).await?;
    /// println!("{:?}", ws.recv().await?);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn subscribe(
        &mut self,
        topics: impl IntoIterator<Item = Topic>,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        self.send(ClientMessage::Subscribe {
            id,
            params: topics.into_iter().map(|t| t.to_string()).collect(),
        })
        .await
    }

    /// Request active subscriptions; `id` correlates the server response.
    pub async fn list_subscriptions(&mut self, id: Option<RequestId>) -> SDKResult<(), WSErrors> {
        self.send(ClientMessage::ListSubscriptions { id }).await
    }

    /// Submit a base64-encoded signed transaction over WebSocket; `id` correlates the response.
    pub async fn submit(
        &mut self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        self.send(ClientMessage::Submit {
            id,
            params: OrderParams { tx: tx.into() },
        })
        .await
    }

    /// Submit a signed transaction over WebSocket, base64-encoding for [`Self::submit`].
    pub async fn submit_tx(
        &mut self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.submit(base64, id).await
    }

    /// Place orders with a base64-encoded signed transaction; `id` correlates the response.
    ///
    /// Legacy wrapper around `ORDER.PLACE`; prefer [`Self::submit`] or [`Self::submit_tx`].
    #[allow(deprecated)]
    pub async fn order_place(
        &mut self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        self.send(ClientMessage::OrderPlace {
            id,
            params: OrderParams { tx: tx.into() },
        })
        .await
    }

    /// Cancel orders with a base64-encoded signed transaction; `id` correlates the response.
    ///
    /// Legacy wrapper around `ORDER.CANCEL`; prefer [`Self::submit`] or [`Self::submit_tx`].
    #[allow(deprecated)]
    pub async fn order_cancel(
        &mut self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        self.send(ClientMessage::OrderCancel {
            id,
            params: OrderParams { tx: tx.into() },
        })
        .await
    }

    /// Amend orders with a base64-encoded signed transaction; `id` correlates the response.
    ///
    /// Legacy wrapper around `ORDER.AMEND`; prefer [`Self::submit`] or [`Self::submit_tx`].
    #[allow(deprecated)]
    pub async fn order_amend(
        &mut self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        self.send(ClientMessage::OrderAmend {
            id,
            params: OrderParams { tx: tx.into() },
        })
        .await
    }

    /// Cancel all orders with a base64-encoded signed transaction; `id` correlates the response.
    ///
    /// Legacy wrapper around `ORDER.CANCEL_ALL`; prefer [`Self::submit`] or [`Self::submit_tx`].
    #[allow(deprecated)]
    pub async fn order_cancel_all(
        &mut self,
        tx: impl Into<String>,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        self.send(ClientMessage::OrderCancelAll {
            id,
            params: OrderParams { tx: tx.into() },
        })
        .await
    }

    /// Place orders, encoding the signed transaction for [`Self::order_place`].
    pub async fn place_order(
        &mut self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.order_place(base64, id).await
    }

    /// Cancel orders, encoding the signed transaction for [`Self::order_cancel`].
    pub async fn cancel_order(
        &mut self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.order_cancel(base64, id).await
    }

    /// Amend orders, encoding the signed transaction for [`Self::order_amend`].
    pub async fn amend_order(
        &mut self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.order_amend(base64, id).await
    }

    /// Cancel all orders, encoding the signed transaction for [`Self::order_cancel_all`].
    pub async fn cancel_all_orders(
        &mut self,
        signed: &SignedTransaction,
        id: Option<RequestId>,
    ) -> SDKResult<(), WSErrors> {
        let base64 =
            Transaction::to_base64(signed).map_err(|e| WSErrors::WsError(e.to_string()))?;
        self.order_cancel_all(base64, id).await
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::io::{Error as IoError, ErrorKind};

    use axum::Router;
    use axum::http::HeaderMap;
    use axum::http::header::{AUTHORIZATION, SEC_WEBSOCKET_EXTENSIONS};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use bullet_exchange_interface::transaction::{
        Amount, PriorityFeeBips, RuntimeCall, TxDetails, UniquenessData, Version0,
    };
    use futures::StreamExt;
    use futures::channel::mpsc;
    use serde_json::Value;
    use tokio::net::TcpListener;
    use tokio::time::timeout;
    use yawc::IncomingUpgrade;
    use yawc::close::CloseCode as YawcCloseCode;

    use super::*;
    use crate::{CallMessage, SDKError, UserAction};

    /// Sent by the test server once the client answers its ping.
    const PONG_ACK: &str = r#"{"pong":"keepalive"}"#;

    /// Headers captured during the test server's WebSocket upgrade.
    type Negotiated = (Option<String>, Option<String>, Option<String>);

    fn header_str(headers: &HeaderMap, name: axum::http::header::HeaderName) -> Option<String> {
        headers
            .get(name)
            .map(|value| value.to_str().unwrap().to_owned())
    }

    #[test]
    fn maps_close_frames_and_transport_errors() {
        let mut bare_close = Frame::close(YawcCloseCode::Normal, "");
        bare_close.payload_mut().clear();
        for (frame, code, reason) in [
            (
                Frame::close(YawcCloseCode::from(4001), "bye"),
                CloseCode::Library(4001),
                "bye",
            ),
            (Frame::close(YawcCloseCode::Away, ""), CloseCode::Away, ""),
            (bare_close, CloseCode::Normal, ""),
        ] {
            match close_error(&frame) {
                WSErrors::WsClosed {
                    code: actual,
                    reason: actual_reason,
                } => assert_eq!((actual, actual_reason.as_str()), (code, reason)),
                other => panic!("{other:?}"),
            }
        }

        let stream_ended: fn(&WSErrors) -> bool = |e| matches!(e, WSErrors::WsStreamEnded);
        let connection: fn(&WSErrors) -> bool = |e| matches!(e, WSErrors::WsConnectionError(_));
        let protocol: fn(&WSErrors) -> bool = |e| matches!(e, WSErrors::WsError(_));
        for (error, variant, retryable) in [
            (WebSocketError::ConnectionClosed, stream_ended, true),
            (
                WebSocketError::IoError(IoError::from(ErrorKind::ConnectionReset)),
                connection,
                true,
            ),
            (WebSocketError::InvalidUTF8, protocol, false),
            (WebSocketError::FrameTooLarge, protocol, false),
        ] {
            let mapped = ws_error(error);
            assert!(variant(&mapped), "{mapped:?}");
            assert_eq!(SDKError::from(mapped).is_retryable(), retryable);
        }
    }

    /// Echo server that negotiates like the trading API's `services/ws/transport.rs`.
    async fn server(compression: bool) -> (String, mpsc::UnboundedReceiver<Negotiated>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}/ws", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::unbounded();
        let handler = move |headers: HeaderMap, ws: IncomingUpgrade| async move {
            // Fragmenting every larger echo checks that `recv` gets whole messages.
            let mut options = Options::default()
                .with_limits(4 * MAX_MESSAGE_SIZE, 4 * MAX_MESSAGE_SIZE)
                .with_max_fragment_size(1024);
            if compression {
                options = options
                    .with_low_latency_compression()
                    .server_no_context_takeover()
                    .client_no_context_takeover()
                    .with_compression_threshold(COMPRESSION_THRESHOLD);
            }
            let (response, upgraded) = ws.upgrade(options).unwrap();
            tx.unbounded_send((
                header_str(&headers, SEC_WEBSOCKET_EXTENSIONS),
                header_str(response.headers(), SEC_WEBSOCKET_EXTENSIONS),
                header_str(&headers, AUTHORIZATION),
            ))
            .unwrap();
            tokio::spawn(async move {
                let mut socket = upgraded.await.unwrap();
                let connected = r#"{"e":"status","E":0,"status":"connected","clientId":"test"}"#;
                socket.send(Frame::text(connected)).await.unwrap();
                socket.send(Frame::ping("keepalive")).await.unwrap();
                while let Ok(frame) = socket.next_frame().await {
                    match frame.opcode() {
                        OpCode::Text => socket.send(frame).await.unwrap(),
                        OpCode::Pong => socket.send(Frame::text(PONG_ACK)).await.unwrap(),
                        _ => {}
                    }
                }
            });
            response.into_response()
        };
        let app = Router::new().route("/ws", get(handler));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, rx)
    }

    #[tokio::test]
    async fn negotiates_deflate_unless_either_side_opts_out() {
        let client = reqwest::Client::builder().http1_only().build().unwrap();
        for (server_compression, client_compression, negotiated) in [
            (true, true, true),
            (true, false, false),
            (false, true, false),
        ] {
            let case = (server_compression, client_compression);
            let (url, mut negotiation) = server(server_compression).await;
            let config = WebsocketConfig::builder()
                .compression(client_compression)
                .build();
            let mut ws = WebsocketHandle::connect(&client, &url, &config, None)
                .await
                .unwrap();

            let (offered, accepted, auth) = negotiation.next().await.unwrap();
            let deflate = |header: Option<String>| {
                header.is_some_and(|value| value.starts_with("permessage-deflate"))
            };
            assert_eq!(deflate(offered), client_compression, "{case:?}");
            assert_eq!(deflate(accepted), negotiated, "{case:?}");
            assert!(auth.is_none());

            // A read alone must answer the server's ping, then: below the compression threshold,
            // above it, exactly at the size cap, and just over it.
            for len in [
                None,
                Some(64),
                Some(4096),
                Some(MAX_MESSAGE_SIZE),
                Some(MAX_MESSAGE_SIZE + 1),
            ] {
                let expected = match len {
                    None => PONG_ACK.to_owned(),
                    Some(len) => {
                        let msg = subscribe_of_len(len);
                        let sent = serde_json::to_string(&msg).unwrap();
                        ws.send(msg).await.unwrap();
                        sent
                    }
                };
                let received = timeout(Duration::from_secs(10), ws.recv()).await.unwrap();
                match received {
                    Ok(ServerMessage::Unknown(_, echoed)) if expected.len() <= MAX_MESSAGE_SIZE => {
                        assert!(echoed == expected, "{case:?} {len:?}");
                    }
                    Err(e) if expected.len() > MAX_MESSAGE_SIZE => {
                        assert!(matches!(e, WSErrors::WsError(_)), "{case:?}: {e:?}");
                        assert!(!SDKError::from(e).is_retryable());
                    }
                    other => panic!("{case:?} {len:?}: {other:?}"),
                }
            }
        }
    }

    #[tokio::test]
    async fn sends_authorization_header_on_upgrade() {
        let client = reqwest::Client::builder().http1_only().build().unwrap();
        let (url, mut negotiation) = server(false).await;
        let expected = "Bullet test-token";
        let _ws =
            WebsocketHandle::connect(&client, &url, &WebsocketConfig::default(), Some(expected))
                .await
                .unwrap();

        let (_, _, auth) = negotiation.next().await.unwrap();
        assert_eq!(auth.as_deref(), Some(expected));
    }

    async fn recv_echoed_frame(ws: &mut WebsocketHandle) -> String {
        loop {
            match timeout(Duration::from_secs(10), ws.recv()).await.unwrap() {
                Ok(ServerMessage::Unknown(_, echoed)) if echoed == PONG_ACK => continue,
                Ok(ServerMessage::Unknown(_, echoed)) => return echoed,
                other => panic!("expected echoed frame, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn submit_and_submit_tx_emit_submit_frames() {
        let client = reqwest::Client::builder().http1_only().build().unwrap();
        let (url, _negotiation) = server(false).await;
        let mut ws = WebsocketHandle::connect(&client, &url, &WebsocketConfig::default(), None)
            .await
            .unwrap();

        ws.submit("dGVzdA==", Some(RequestId::new(7)))
            .await
            .unwrap();
        let frame: Value = serde_json::from_str(&recv_echoed_frame(&mut ws).await).unwrap();
        assert_eq!(frame["method"], "SUBMIT");
        assert_eq!(frame["id"], 7);
        assert_eq!(frame["params"]["tx"], "dGVzdA==");

        let signed = SignedTransaction::V0(Version0 {
            signature: [1u8; 64],
            pub_key: [2u8; 32],
            runtime_call: RuntimeCall::Exchange(CallMessage::User(UserAction::CancelAllOrders {
                sub_account_index: None,
            })),
            uniqueness: UniquenessData::Nonce(1),
            details: TxDetails {
                max_priority_fee_bips: PriorityFeeBips(0),
                max_fee: Amount(10_000_000),
                gas_limit: None,
                chain_hash_fragment: 42,
            },
            address_override: None,
        });
        let expected_tx = Transaction::to_base64(&signed).unwrap();
        ws.submit_tx(&signed, Some(RequestId::new(9)))
            .await
            .unwrap();
        let frame: Value = serde_json::from_str(&recv_echoed_frame(&mut ws).await).unwrap();
        assert_eq!(frame["method"], "SUBMIT");
        assert_eq!(frame["id"], 9);
        assert_eq!(frame["params"]["tx"], expected_tx);
    }

    /// A subscribe request that serializes to exactly `len` bytes.
    fn subscribe_of_len(len: usize) -> ClientMessage {
        let msg = |param: String| ClientMessage::Subscribe {
            id: None,
            params: vec![param],
        };
        let overhead = serde_json::to_string(&msg(String::new())).unwrap().len();
        let msg = msg("a".repeat(len.checked_sub(overhead).unwrap()));
        assert_eq!(serde_json::to_string(&msg).unwrap().len(), len);
        msg
    }
}
