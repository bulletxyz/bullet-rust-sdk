#[cfg(feature = "client")]
pub(crate) mod auth;
#[cfg(feature = "client")]
mod client;
#[cfg(feature = "client")]
mod keypair;
mod memo;
#[cfg(feature = "client")]
mod metadata;
#[cfg(feature = "client")]
mod multisig;
mod receipts;
mod sub_account;
#[cfg(feature = "client")]
mod trading;
mod transaction_builder;
mod tx_context;
mod vault;

pub use memo::encode_fast_bridge_memo;
pub use receipts::extract_message_id_from_events_json;
pub use sub_account::derive_sub_account_address;
#[cfg(feature = "client")]
pub use trading::NewOrderExt;
pub use tx_context::{ChainData, TxContext};
pub use vault::derive_vault_address;

/// Error types for the SDK.
pub mod errors;

pub use bullet_exchange_interface::transaction::{
    Amount as WarpAmount, RuntimeCall, Transaction as SignedTransaction, WarpBytes32 as HexBytes32,
    WarpCall,
};
#[cfg(feature = "client")]
pub use bullet_ws_interface::RequestId;
#[cfg(feature = "client")]
pub use client::{Client, Network};
#[cfg(feature = "client")]
pub use errors::WSErrors;
pub use errors::{SDKError, SDKResult};
#[cfg(feature = "client")]
pub use generated::types::ApiErrorResponse;
#[cfg(feature = "client")]
pub use keypair::Keypair;
#[cfg(feature = "client")]
pub use multisig::{MAX_MULTISIG_SIGNERS, MultisigConfig, SolanaLedgerMultisigTransaction};
#[cfg(feature = "client")]
pub use reqwest_websocket::CloseCode;
#[cfg(feature = "client")]
pub use rust_decimal::Decimal;
#[cfg(feature = "client")]
pub use transaction_builder::Transaction;
pub use transaction_builder::{
    SolanaLedgerTransaction, SolanaOffchainTransaction, UnsignedTransaction,
    build_solana_ledger_signable_bytes, make_solana_preamble,
};
pub use types::CallMessage;

#[cfg(feature = "client")]
pub mod ws;
#[cfg(feature = "client")]
pub use ws::client::{WebsocketConfig, WebsocketHandle};
#[cfg(feature = "client")]
pub use ws::managed::{
    ManagedWebsocket, ManagedWsConfig, ManagedWsError, ManagedWsReceiver, ManagedWsSender, WsEvent,
};
#[cfg(feature = "client")]
pub use ws::models::{OrderResultMessage, ServerMessage};
#[cfg(feature = "client")]
pub use ws::topics::{KlineInterval, OrderbookDepth, Topic};

#[cfg(feature = "client")]
mod generated;
/// Generated REST client and types, also exposed through `Client`'s `Deref`.
#[cfg(feature = "client")]
pub mod codegen {
    pub use crate::generated::*;
}

/// A non-negative decimal value.
pub use bullet_exchange_interface::decimals::PositiveDecimal;
/// User action discriminants for schema validation filtering.
pub use bullet_exchange_interface::message::UserActionDiscriminants;
pub use bullet_exchange_interface::message::{
    AmendOrderArgs, BackstopLiquidatePerpPositionArgsV1, CancelOrderArgs, NewOrderArgs,
    NewTriggerOrderArgs, NewTwapOrderArgs, PendingTpslPair, Tpsl, TpslPair,
};
/// Microseconds since the Unix epoch, on the venue's clock (e.g. an order expiry).
pub use bullet_exchange_interface::time::UnixTimestampMicros;
/// Transaction uniqueness/replay-protection data: `Nonce`, `Generation`, or `Window`.
///
/// Set on a transaction via `UnsignedTransaction::builder().uniqueness(...)` or
/// `Transaction::builder().uniqueness(...)`.
pub use bullet_exchange_interface::transaction::UniquenessData;
/// Client-assigned order identifier. Wraps a `u64`.
pub use bullet_exchange_interface::types::ClientOrderId;
/// Numeric market identifier; resolve symbols with `Client::market_id`.
pub use bullet_exchange_interface::types::MarketId;
/// Exchange-assigned order identifier. Wraps a `u64`.
pub use bullet_exchange_interface::types::OrderId;
/// An order to cancel, by exchange id (`Server`) or client id (`Client`); see
/// `Client::cancel_and_place_orders`.
pub use bullet_exchange_interface::types::OrderIdKind;
/// Order execution type; immediate-or-cancel orders retain a price limit.
pub use bullet_exchange_interface::types::OrderType;
/// Order side: `Bid` means buy, `Ask` means sell.
pub use bullet_exchange_interface::types::Side;
#[cfg(feature = "client")]
pub use generated::types::SubmitTxResponse;
#[cfg(feature = "client")]
pub use metadata::SymbolInfo;

/// Exchange call messages and WebSocket types.
pub mod types {
    pub use bullet_exchange_interface;
    pub type CallMessage = bullet_exchange_interface::message::CallMessage<
        bullet_exchange_interface::address::Address,
    >;

    /// User-facing trading action (placing orders, withdrawals, etc.).
    pub type UserAction =
        bullet_exchange_interface::message::UserAction<bullet_exchange_interface::address::Address>;

    /// Permissionless action anyone can call (e.g. `ApplyFunding`).
    pub type PublicAction = bullet_exchange_interface::message::PublicAction<
        bullet_exchange_interface::address::Address,
    >;

    #[cfg(feature = "client")]
    pub use bullet_ws_interface::*;
}

pub use types::{PublicAction, UserAction};

#[cfg(not(target_arch = "wasm32"))]
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<TxContext>();
    assert_send_sync::<UnsignedTransaction>();
    assert_send_sync::<SolanaOffchainTransaction>();
    assert_send_sync::<SolanaLedgerTransaction>();
    assert_send_sync::<SDKError>();

    #[cfg(feature = "client")]
    {
        fn assert_send<T: Send>() {}
        assert_send_sync::<Client>();
        assert_send_sync::<Keypair>();
        assert_send_sync::<ManagedWebsocket>();
        assert_send_sync::<ManagedWsSender>();
        assert_send_sync::<ManagedWsReceiver>();
        assert_send::<WebsocketHandle>();
    }
};
