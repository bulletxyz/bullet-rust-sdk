//! Transaction building and signing for JavaScript; mirrors the Rust SDK.

// Codegen emits factories for deprecated variants too (e.g. `UserAction::WithdrawIso`), which
// must stay for wire compatibility.
#![allow(deprecated)]

use std::fmt;
use std::str::FromStr;

use bullet_exchange_interface::address::Address;
use bullet_exchange_interface::decimals::PositiveDecimal;
use bullet_exchange_interface::message::*;
use bullet_exchange_interface::time::UnixTimestampMicros;
#[cfg(feature = "full")]
use bullet_exchange_interface::transaction::Transaction as RustSignedTransaction;
use bullet_exchange_interface::transaction::{Amount, Gas, RuntimeCall, WarpBytes32, warp};
#[cfg(feature = "full")]
use bullet_exchange_interface::types::{
    AdminType, AssetId, BalanceBucket, ClientOrderId, DegenMarketStatus, FeeTier, MarginDiscount,
    MarketId, MarketTradingStatus, OrderId, OrderType, Side, SpotCollateralTransferDirection,
    TokenId, TradingCreditsUpdateType, TradingMode, TriggerDirection, TriggerOrderId,
    TriggerPriceCondition, TwapId,
};
#[cfg(not(feature = "full"))]
use bullet_exchange_interface::types::{
    AssetId, BalanceBucket, ClientOrderId, MarketId, OrderId, OrderType, Side,
    SpotCollateralTransferDirection, TradingMode, TriggerDirection, TriggerOrderId,
    TriggerPriceCondition, TwapId,
};
#[cfg(feature = "full")]
use bullet_rust_sdk::Transaction as RustTransaction;
#[cfg(feature = "full")]
use bullet_rust_sdk::types::CallMessage;
use bullet_rust_sdk::{
    SolanaLedgerTransaction as RustSolanaLedgerTransaction,
    SolanaOffchainTransaction as RustSolanaOffchainTransaction, UniquenessData,
    UnsignedTransaction, build_solana_ledger_signable_bytes as rust_build_ledger_signable_bytes,
    extract_message_id_from_events_json,
};
use js_sys::{Array, Object, Reflect};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer};
use wasm_bindgen::prelude::*;

#[cfg(feature = "full")]
use crate::client::WasmTradingApi;
use crate::errors::{WasmError, WasmResult};
#[cfg(feature = "full")]
use crate::generated::WasmSubmitTxResponse;
#[cfg(feature = "full")]
use crate::keypair::WasmKeypair;
use crate::tx_context::WasmTxContext;

fn parse_addr(s: &str) -> Result<Address, String> {
    s.parse()
}

fn parse_addr_like(s: &str) -> Result<Address, String> {
    s.parse::<Address>().or_else(|address_err| {
        parse_warp_bytes32(s)
            .map(|bytes| Address(bytes.0))
            .map_err(|bytes_err| format!("{address_err}; {bytes_err}"))
    })
}

fn parse_warp_bytes32(value: &str) -> Result<WarpBytes32, String> {
    let raw = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .unwrap_or(value);
    if !raw.chars().all(|c| c.is_ascii_hexdigit()) {
        return value
            .parse::<Address>()
            .map(|address| WarpBytes32(address.0))
            .map_err(|_| format!("expected hex bytes32 or base58 address, got `{value}`"));
    }

    let decoded = hex::decode(raw).map_err(|e| format!("invalid hex bytes32: {e}"))?;
    match decoded.len() {
        32 => {
            let mut out = [0u8; 32];
            out.copy_from_slice(&decoded);
            Ok(WarpBytes32(out))
        }
        20 => {
            let mut out = [0u8; 32];
            out[12..].copy_from_slice(&decoded);
            Ok(WarpBytes32(out))
        }
        len => Err(format!("expected 20 or 32 bytes, got {len}")),
    }
}

fn parse_dec(s: &str) -> Result<PositiveDecimal, String> {
    PositiveDecimal::from_str(s).map_err(|e| format!("{e:?}"))
}

#[cfg(feature = "full")]
fn parse_surrogate_dec(
    s: &str,
) -> Result<bullet_exchange_interface::decimals::SurrogateDecimal, String> {
    use bullet_exchange_interface::decimals::SurrogateDecimal;
    SurrogateDecimal::from_str(s).map_err(|e| format!("{e:?}"))
}

#[cfg(feature = "full")]
fn parse_token_id(s: &str) -> Result<TokenId, String> {
    TokenId::from_str(s).map_err(|e| format!("{e:?}"))
}

fn from_json<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, String> {
    serde_json::from_str(json).map_err(|e| e.to_string())
}

/// An opaque call message to be included in a transaction.
///
/// Construct via the namespace modules: `User`, `Public`, `Admin`, `Keeper`,
/// `Vault`, or `Warp`. Each module has static factory methods, e.g.
/// `User.cancelAllOrders()` or `Warp.transferRemote({...})`.
#[wasm_bindgen(js_name = CallMessage)]
pub struct WasmCallMessage {
    pub(crate) inner: RuntimeCall,
}

/// Implemented for generated `Js*` argument structs so unknown JS keys are rejected at runtime.
pub(crate) trait StrictJsArgs: serde::de::DeserializeOwned {
    fn validate_keys(value: &JsValue) -> WasmResult<()>;
}

impl<T: StrictJsArgs> StrictJsArgs for Vec<T> {
    fn validate_keys(value: &JsValue) -> WasmResult<()> {
        if let Some(arr) = value.dyn_ref::<Array>() {
            for item in arr.iter() {
                T::validate_keys(&item)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn validate_object_keys(
    value: &JsValue,
    allowed: &[&str],
    context: &str,
) -> WasmResult<()> {
    if !value.is_object() || Array::is_array(value) {
        return Ok(());
    }
    let keys = Object::keys(value.unchecked_ref::<Object>());
    for key in keys.iter() {
        if let Some(name) = key.as_string()
            && !allowed.contains(&name.as_str())
        {
            return Err(WasmError::validation(format!(
                "unknown field `{name}` in {context}"
            )));
        }
    }
    Ok(())
}

pub(crate) fn parse_required_args<T: StrictJsArgs>(args: JsValue) -> WasmResult<T> {
    T::validate_keys(&args)?;
    Ok(serde_wasm_bindgen::from_value(args)?)
}

fn parse_optional_args<T: StrictJsArgs + Default>(args: Option<JsValue>) -> WasmResult<T> {
    match args {
        None => Ok(T::default()),
        Some(value) => {
            T::validate_keys(&value)?;
            Ok(serde_wasm_bindgen::from_value(value)?)
        }
    }
}

#[cfg(feature = "full")]
#[allow(dead_code)]
struct JsBytes(Vec<u8>);

#[cfg(feature = "full")]
impl<'de> Deserialize<'de> for JsBytes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BytesVisitor;
        impl<'de> Visitor<'de> for BytesVisitor {
            type Value = JsBytes;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a Uint8Array, ArrayBuffer, or byte array")
            }

            fn visit_byte_buf<E: de::Error>(self, v: Vec<u8>) -> Result<Self::Value, E> {
                Ok(JsBytes(v))
            }

            fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<Self::Value, E> {
                Ok(JsBytes(v.to_vec()))
            }

            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(byte) = seq.next_element::<u8>()? {
                    out.push(byte);
                }
                Ok(JsBytes(out))
            }
        }

        deserializer.deserialize_bytes(BytesVisitor)
    }
}

#[wasm_bindgen(typescript_custom_section)]
const TS_BALANCE_BUCKET: &'static str = r#"export type BalanceBucket =
  | { type: "bank" }
  | { type: "cross" }
  | { type: "spot" }
  | { type: "iso"; marketId: number }
  | { type: "usdcBorrowLendPool" }
  | { type: "usdcPnlPool" }
  | { type: "usdcInsuranceFund" }
  | { type: "degenQueue"; marketId: number };
"#;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum JsBalanceBucket {
    Bank {},
    Cross {},
    Spot {},
    Iso {
        #[serde(rename = "marketId")]
        market_id: f64,
    },
    UsdcBorrowLendPool {},
    UsdcPnlPool {},
    UsdcInsuranceFund {},
    DegenQueue {
        #[serde(rename = "marketId")]
        market_id: f64,
    },
}

pub(crate) fn parse_exact_u16(value: f64, field: &str) -> Result<u16, String> {
    if !value.is_finite() || value.fract() != 0.0 || value < 0.0 || value > f64::from(u16::MAX) {
        return Err(format!(
            "{field} must be a whole number in 0..={}, got {value}",
            u16::MAX
        ));
    }
    Ok(value as u16)
}

impl JsBalanceBucket {
    pub(crate) fn into_domain(self) -> Result<BalanceBucket, String> {
        match self {
            JsBalanceBucket::Bank {} => Ok(BalanceBucket::Bank),
            JsBalanceBucket::Cross {} => Ok(BalanceBucket::Cross),
            JsBalanceBucket::Spot {} => Ok(BalanceBucket::Spot),
            JsBalanceBucket::Iso { market_id } => Ok(BalanceBucket::Iso(MarketId(
                parse_exact_u16(market_id, "marketId")?,
            ))),
            JsBalanceBucket::UsdcBorrowLendPool {} => Ok(BalanceBucket::UsdcBorrowLendPool),
            JsBalanceBucket::UsdcPnlPool {} => Ok(BalanceBucket::UsdcPnlPool),
            JsBalanceBucket::UsdcInsuranceFund {} => Ok(BalanceBucket::UsdcInsuranceFund),
            JsBalanceBucket::DegenQueue { market_id } => Ok(BalanceBucket::DegenQueue(MarketId(
                parse_exact_u16(market_id, "marketId")?,
            ))),
        }
    }
}

impl StrictJsArgs for JsBalanceBucket {
    fn validate_keys(value: &JsValue) -> WasmResult<()> {
        if !value.is_object() || Array::is_array(value) {
            return Ok(());
        }
        let kind = Reflect::get(value, &JsValue::from_str("type"))
            .ok()
            .and_then(|v| v.as_string());
        let allowed: &[&str] = match kind.as_deref() {
            Some("iso" | "degenQueue") => &["type", "marketId"],
            _ => &["type"],
        };
        validate_object_keys(value, allowed, "BalanceBucket")
    }
}

#[wasm_bindgen(typescript_custom_section)]
const TS_DEGEN_ACTION: &'static str = r#"export type DegenAction =
  | { type: "open"; size: string; side: Side; amountToTransfer: string }
  | { type: "close" };
"#;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum JsDegenAction {
    Open {
        size: String,
        side: JsSide,
        #[serde(rename = "amountToTransfer")]
        amount_to_transfer: String,
    },
    Close {},
}

impl JsDegenAction {
    fn into_domain(self) -> Result<DegenAction, String> {
        match self {
            JsDegenAction::Open {
                size,
                side,
                amount_to_transfer,
            } => Ok(DegenAction::Open {
                size: parse_degen_open_size(&size)?,
                side: side.into_domain(),
                amount_to_transfer: parse_dec(&amount_to_transfer)?,
            }),
            JsDegenAction::Close {} => Ok(DegenAction::Close),
        }
    }
}

fn parse_degen_open_size(size: &str) -> Result<PositiveDecimal, String> {
    let size = parse_dec(size)?;
    if size.is_zero() {
        return Err("degen open size must be non-zero".into());
    }
    Ok(size)
}

// Each struct is a JS namespace with static factory methods that return
// `WasmCallMessage` instances. Generated from the Transaction schema by build.rs.
include!(concat!(env!("OUT_DIR"), "/call_message_factories.rs"));

#[cfg(all(test, feature = "full"))]
mod call_message_factory_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn generated_interfaces_and_enums_use_plain_objects_and_string_unions() {
        let generated = include_str!(concat!(env!("OUT_DIR"), "/call_message_factories.rs"));

        assert!(generated.contains(r#"export type Side = \"Bid\" | \"Ask\";"#));
        assert!(generated.contains("export interface NewOrderArgs {"));
        assert!(generated.contains("export interface UserPlaceOrdersArgs {"));
        assert!(generated.contains("orders: Array<NewOrderArgs>;"));
        assert!(generated.contains("positions?: Array<BackstopLiquidatePerpPositionArgs> | null;"));
        assert!(!generated.contains("export interface UserCreateVaultArgs"));
        assert!(generated.contains(r#"unchecked_param_type = "CreateVaultArgs""#));
        assert!(generated.contains("balance: BalanceBucket;"));
        assert!(!generated.contains("Array<any>"));
    }

    #[test]
    fn balance_bucket_serializes_and_validates_market_id() {
        let iso: JsBalanceBucket = serde_json::from_value(json!({ "type": "iso", "marketId": 42 }))
            .expect("valid iso bucket");
        assert_eq!(
            serde_json::to_value(iso.into_domain().expect("valid iso domain"))
                .expect("serialize balance bucket"),
            json!({ "iso": 42 })
        );

        let cross: JsBalanceBucket =
            serde_json::from_value(json!({ "type": "cross" })).expect("valid cross bucket");
        assert_eq!(
            serde_json::to_value(cross.into_domain().expect("valid cross domain"))
                .expect("serialize balance bucket"),
            json!("cross")
        );

        let bad_iso: JsBalanceBucket =
            serde_json::from_value(json!({ "type": "iso", "marketId": 1.5 }))
                .expect("syntactically valid json");
        assert!(bad_iso.into_domain().is_err());

        let overflow_iso: JsBalanceBucket =
            serde_json::from_value(json!({ "type": "iso", "marketId": 65536 }))
                .expect("syntactically valid json");
        assert!(overflow_iso.into_domain().is_err());

        assert!(parse_exact_u16(f64::NAN, "marketId").is_err());
        assert!(parse_exact_u16(f64::INFINITY, "marketId").is_err());
        assert!(parse_exact_u16(-1.0, "marketId").is_err());
    }

    #[test]
    fn degen_trade_open_serializes_exact_runtime_call() {
        let action: JsDegenAction = serde_json::from_value(json!({
            "type": "open",
            "size": "2.5",
            "side": "Ask",
            "amountToTransfer": "9.75",
        }))
        .expect("valid degen open action");
        let call = RuntimeCall::Exchange(CallMessage::User(UserAction::DegenTrade {
            market_id: MarketId(7),
            action: action.into_domain().expect("valid degen open domain"),
            sub_account_index: None,
        }));

        assert_eq!(
            serde_json::to_value(&call).expect("serialize runtime call"),
            json!({
                "exchange": {
                    "user": {
                        "degen_trade": {
                            "market_id": 7,
                            "action": {
                                "open": {
                                    "size": "2.5",
                                    "side": "ask",
                                    "amount_to_transfer": "9.75",
                                },
                            },
                            "sub_account_index": null,
                        },
                    },
                },
            })
        );
    }

    #[test]
    fn degen_trade_open_rejects_zero_size_and_unknown_fields() {
        let zero: JsDegenAction = serde_json::from_value(json!({
            "type": "open",
            "size": "0",
            "side": "Bid",
            "amountToTransfer": "10",
        }))
        .expect("syntactically valid json");
        assert!(zero.into_domain().is_err());

        let zero_dec: JsDegenAction = serde_json::from_value(json!({
            "type": "open",
            "size": "0.0",
            "side": "Ask",
            "amountToTransfer": "10",
        }))
        .expect("syntactically valid json");
        assert!(zero_dec.into_domain().is_err());

        assert!(
            serde_json::from_value::<JsDegenAction>(json!({
                "type": "open",
                "size": "1",
                "side": "Bid",
                "amountToTransfer": "10",
                "extra": true,
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<JsDegenAction>(json!({
                "type": "close",
                "extra": true,
            }))
            .is_err()
        );
    }

    #[test]
    fn degen_trade_close_serializes_exact_runtime_call() {
        let action: JsDegenAction =
            serde_json::from_value(json!({ "type": "close" })).expect("valid degen close action");
        let call = RuntimeCall::Exchange(CallMessage::User(UserAction::DegenTrade {
            market_id: MarketId(7),
            action: action.into_domain().expect("valid degen close domain"),
            sub_account_index: Some(2),
        }));

        assert_eq!(
            serde_json::to_value(&call).expect("serialize runtime call"),
            json!({
                "exchange": {
                    "user": {
                        "degen_trade": {
                            "market_id": 7,
                            "action": "close",
                            "sub_account_index": 2,
                        },
                    },
                },
            })
        );
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WasmWarpTransferRemoteArgs {
    #[serde(alias = "warp_route")]
    warp_route: String,
    amount: JsU128,
    #[serde(alias = "destination_domain")]
    destination_domain: u32,
    #[serde(alias = "gas_payment_limit")]
    gas_payment_limit: JsU128,
    recipient: String,
    relayer: Option<WasmRelayerInput>,
}

impl StrictJsArgs for WasmWarpTransferRemoteArgs {
    fn validate_keys(value: &JsValue) -> WasmResult<()> {
        if !value.is_object() || Array::is_array(value) {
            return Ok(());
        }
        validate_object_keys(
            value,
            &[
                "warpRoute",
                "amount",
                "destinationDomain",
                "gasPaymentLimit",
                "recipient",
                "relayer",
            ],
            "WarpTransferRemoteArgs",
        )?;
        if let Ok(relayer) = Reflect::get(value, &JsValue::from_str("relayer"))
            && relayer.is_object()
            && !relayer.is_null()
            && !Array::is_array(&relayer)
        {
            validate_object_keys(
                &relayer,
                &["Standard", "standard", "Vm", "vm"],
                "WarpTransferRemoteArgs.relayer",
            )?;
        }
        Ok(())
    }
}

struct JsU128(u128);

const MAX_SAFE_JS_INTEGER: f64 = 9_007_199_254_740_991.0;

impl<'de> Deserialize<'de> for JsU128 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(JsU128Visitor)
    }
}

struct JsU128Visitor;

impl<'de> Visitor<'de> for JsU128Visitor {
    type Value = JsU128;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a u128 amount as a decimal string, bigint, or safe integer number")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        value.parse::<u128>().map(JsU128).map_err(E::custom)
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        self.visit_str(&value)
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsU128(value as u128))
    }

    fn visit_u128<E>(self, value: u128) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsU128(value))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        if !value.is_finite() || value < 0.0 || value.fract() != 0.0 {
            return Err(E::custom("amount number must be a non-negative integer"));
        }
        if value > MAX_SAFE_JS_INTEGER {
            return Err(E::custom(
                "amount number exceeds JavaScript safe integer range; pass a decimal string",
            ));
        }
        Ok(JsU128(value as u128))
    }
}

#[cfg(test)]
mod tests {
    use serde::de::Visitor as _;
    use serde::de::value::Error;

    use super::{JsU128Visitor, MAX_SAFE_JS_INTEGER};

    #[test]
    fn warp_amount_rejects_unsafe_f64_numbers() {
        let err = match JsU128Visitor.visit_f64::<Error>(MAX_SAFE_JS_INTEGER + 1.0) {
            Ok(_) => panic!("unsafe JS number should be rejected"),
            Err(err) => err,
        };

        assert!(err.to_string().contains("safe integer"), "{err}");
    }

    #[test]
    fn warp_amount_accepts_safe_f64_numbers() {
        let amount = JsU128Visitor
            .visit_f64::<Error>(MAX_SAFE_JS_INTEGER)
            .expect("safe JS number should be accepted");

        assert_eq!(amount.0, MAX_SAFE_JS_INTEGER as u128);
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WasmRelayerInput {
    Address(String),
    Tagged {
        #[serde(rename = "Standard", alias = "standard")]
        standard: Option<String>,
        #[serde(rename = "Vm", alias = "vm")]
        vm: Option<String>,
    },
}

impl WasmRelayerInput {
    fn into_address(self) -> Result<Address, String> {
        match self {
            WasmRelayerInput::Address(value) => parse_addr_like(&value),
            WasmRelayerInput::Tagged { standard, vm } => match (standard, vm) {
                (Some(_), Some(_)) => {
                    Err("relayer object must include either Standard or Vm, not both".to_string())
                }
                (Some(value), None) | (None, Some(value)) => parse_addr_like(&value),
                (None, None) => Err("relayer object must include Standard or Vm".to_string()),
            },
        }
    }
}

#[wasm_bindgen(typescript_custom_section)]
const TS_WARP_TRANSFER_REMOTE_ARGS: &'static str = r#"export interface WarpTransferRemoteArgs {
  warpRoute: string;
  amount: string | number | bigint;
  destinationDomain: number;
  gasPaymentLimit: string | number | bigint;
  recipient: string;
  relayer?: { Standard: string } | { Vm: string } | string | null;
}
"#;

/// Warp bridge operations.
#[wasm_bindgen]
pub struct Warp;

#[wasm_bindgen]
impl Warp {
    /// Create a remote warp transfer runtime call.
    /// @param {WarpTransferRemoteArgs} args - Transfer arguments. Use decimal strings or bigints
    /// for amounts above `Number.MAX_SAFE_INTEGER`.
    /// @returns {CallMessage}
    /// @example
    /// ```js
    /// const call = Warp.transferRemote({
    ///   warpRoute,
    ///   amount: "1000000",
    ///   destinationDomain: 1,
    ///   gasPaymentLimit: "400000",
    ///   recipient,
    ///   relayer: null,
    /// });
    /// const unsigned = Transaction.builder().callMessage(call).buildUnsigned(client);
    /// ```
    #[wasm_bindgen(js_name = transferRemote)]
    pub fn transfer_remote(
        #[wasm_bindgen(unchecked_param_type = "WarpTransferRemoteArgs")] args: JsValue,
    ) -> WasmResult<WasmCallMessage> {
        let args: WasmWarpTransferRemoteArgs = parse_required_args(args)?;
        let relayer = args
            .relayer
            .map(WasmRelayerInput::into_address)
            .transpose()
            .map_err(WasmError::validation)?;

        Ok(WasmCallMessage {
            inner: RuntimeCall::Warp(warp::CallMessage::TransferRemote {
                warp_route: parse_warp_bytes32(&args.warp_route)
                    .map_err(|e| WasmError::validation(format!("warpRoute: {e}")))?,
                destination_domain: args.destination_domain,
                recipient: parse_warp_bytes32(&args.recipient)
                    .map_err(|e| WasmError::validation(format!("recipient: {e}")))?,
                amount: Amount(args.amount.0),
                relayer,
                gas_payment_limit: Amount(args.gas_payment_limit.0),
            }),
        })
    }
}

/// Extract a Hyperlane message id (`0x`-prefixed bytes32 hex) from a JSON array of submit events.
/// @param {string} eventsJson - JSON-encoded array of `{ key, value }` event objects.
/// @returns {string | undefined}
#[wasm_bindgen(js_name = extractMessageId)]
pub fn extract_message_id(events_json: &str) -> WasmResult<Option<String>> {
    Ok(extract_message_id_from_events_json(events_json)?)
}

/// Prepend the 85-byte Solana off-chain preamble for a single signer to UTF-8 JSON message bytes.
/// @param {Uint8Array} messageBytes - UTF-8 JSON message bytes from `UnsignedTransaction.toMessageBytes()`.
/// @param {Uint8Array} chainHash - 32-byte chain hash.
/// @param {Uint8Array} pubKey - 32-byte Solana public key.
/// @returns {Uint8Array}
#[wasm_bindgen(js_name = buildSolanaLedgerSignableBytes)]
pub fn build_solana_ledger_signable_bytes(
    message_bytes: &[u8],
    chain_hash: &[u8],
    pub_key: &[u8],
) -> WasmResult<Vec<u8>> {
    let chain_hash: [u8; 32] = crate::utils::to_fixed_bytes(chain_hash, "chainHash")?;
    let pub_key: [u8; 32] = crate::utils::to_fixed_bytes(pub_key, "public key")?;
    Ok(rust_build_ledger_signable_bytes(
        message_bytes,
        &chain_hash,
        &pub_key,
    )?)
}

/// Borsh-serialize and base64-encode a Solana offchain envelope from raw message bytes.
/// @param {Uint8Array} messageBytes - UTF-8 JSON message bytes.
/// @param {Uint8Array} chainHash - 32-byte chain hash.
/// @param {Uint8Array} signature - 64-byte Ed25519 signature.
/// @param {Uint8Array} pubKey - 32-byte Solana public key.
/// @returns {string}
#[wasm_bindgen(js_name = encodeSolanaOffchainTransaction)]
pub fn encode_solana_offchain_transaction(
    message_bytes: &[u8],
    chain_hash: &[u8],
    signature: &[u8],
    pub_key: &[u8],
) -> WasmResult<String> {
    let chain_hash: [u8; 32] = crate::utils::to_fixed_bytes(chain_hash, "chainHash")?;
    let signature: [u8; 64] = crate::utils::to_fixed_bytes(signature, "signature")?;
    let pub_key: [u8; 32] = crate::utils::to_fixed_bytes(pub_key, "public key")?;
    Ok(RustSolanaOffchainTransaction::from_message_parts(
        message_bytes.to_vec(),
        chain_hash,
        signature,
        pub_key,
    )
    .to_base64()?)
}

/// Serialize and base64-encode a Solana Ledger envelope from signable bytes and signature.
/// @param {Uint8Array} signableBytes - Preamble + JSON message bytes.
/// @param {Uint8Array} signature - 64-byte Ed25519 signature.
/// @returns {string}
#[wasm_bindgen(js_name = encodeSolanaLedgerTransaction)]
pub fn encode_solana_ledger_transaction(
    signable_bytes: &[u8],
    signature: &[u8],
) -> WasmResult<String> {
    let signature: [u8; 64] = crate::utils::to_fixed_bytes(signature, "signature")?;
    Ok(
        RustSolanaLedgerTransaction::from_signable_bytes(signable_bytes.to_vec(), signature)
            .to_base64(),
    )
}

#[cfg(feature = "full")]
#[wasm_bindgen(js_class = SubmitTxResponse)]
impl WasmSubmitTxResponse {
    /// Hyperlane message id emitted by a bridge withdrawal, when present.
    /// @returns {string | undefined}
    #[wasm_bindgen(getter, js_name = messageId)]
    pub fn message_id(&self) -> Option<String> {
        self.0.message_id()
    }
}

/// A whole runtime call — the single action a transaction carries.
///
/// This is the one input to [`Transaction.builder().call(...)`](WasmTransactionBuilder::call).
/// Construct it either from a typed call message or from JSON:
///
/// ```js
/// // Typed (the common case) — factories return a CallMessage:
/// const call = RuntimeCall.exchange(Admin.updateGlobalConfig(args));
///
/// // Dynamic / schema-driven — parse a serde JSON RuntimeCall
/// // (the `{ "exchange": { ... } }` / `{ "bank": { ... } }` tagged form,
/// // decimals as strings):
/// const call = RuntimeCall.fromJson(json);
///
/// Transaction.builder().call(call).buildUnsigned(client);
/// ```
#[cfg(feature = "full")]
#[wasm_bindgen(js_name = RuntimeCall)]
pub struct WasmRuntimeCall {
    pub(crate) inner: RuntimeCall,
}

#[cfg(feature = "full")]
#[wasm_bindgen(js_class = RuntimeCall)]
impl WasmRuntimeCall {
    /// Wrap a typed [`CallMessage`](WasmCallMessage) (e.g. the result of
    /// `Admin.updateGlobalConfig(...)` or `Warp.transferRemote(...)`) as a `RuntimeCall`.
    /// @param {CallMessage} call - The typed call message to wrap.
    /// @returns {RuntimeCall}
    pub fn exchange(call: WasmCallMessage) -> WasmRuntimeCall {
        WasmRuntimeCall { inner: call.inner }
    }

    /// Parse a `RuntimeCall` from its serde JSON representation.
    ///
    /// Accepts the tagged form (`{ "exchange": { ... } }` / `{ "bank": { ... } }`,
    /// decimals as strings). The JSON is validated against the runtime-call type
    /// here; it is validated against the connected chain's schema at build time.
    ///
    /// @param {string} json - JSON-serialized `RuntimeCall`.
    /// @returns {RuntimeCall}
    #[wasm_bindgen(js_name = fromJson)]
    pub fn from_json(json: &str) -> WasmResult<WasmRuntimeCall> {
        let inner: RuntimeCall =
            serde_json::from_str(json).map_err(|e| format!("invalid RuntimeCall JSON: {e}"))?;
        Ok(WasmRuntimeCall { inner })
    }

    /// The `RuntimeCall` schema this SDK build supports, as JSON.
    ///
    /// Contains only the modules this SDK can build (Bank / Exchange / Warp), in the same wire
    /// format as the rollup's `/rollup/schema`, so a module selector can use it unfiltered.
    ///
    /// @returns {string} JSON-serialized schema.
    pub fn schema() -> WasmResult<String> {
        use bullet_exchange_interface::schema::Schema;
        let schema = Schema::of_single_type::<RuntimeCall>()
            .map_err(|e| format!("failed to derive schema: {e:?}"))?;
        Ok(serde_json::to_string(&schema)
            .map_err(|e| format!("failed to serialize schema: {e}"))?)
    }
}

/// An unsigned transaction ready for external signing.
///
/// Created via `Transaction.builder().buildUnsigned(client)`. The chain hash
/// is already baked in, so `toBytes()` produces signable bytes directly.
///
/// ```js
/// const signable = unsigned.toBytes();
/// const display = unsigned.toDisplayMessage();
/// const signature = myExternalSigner(signable);
/// const signed = SignedTransaction.fromParts(unsigned, signature, pubKey);
/// ```
#[wasm_bindgen(js_name = UnsignedTransaction)]
pub struct WasmUnsignedTransaction {
    pub(crate) inner: UnsignedTransaction,
}

#[wasm_bindgen(js_class = UnsignedTransaction)]
impl WasmUnsignedTransaction {
    /// Serialize into the bytes that must be signed.
    ///
    /// These are the Borsh bytes of the rollup's V0 signing payload: a version
    /// byte (`0`), the unsigned transaction, and the chain hash (32 bytes) as
    /// domain separator. Pass the resulting `Uint8Array` to your signing function.
    /// @returns {Uint8Array} The signable bytes.
    #[wasm_bindgen(js_name = toBytes)]
    pub fn to_bytes(&self) -> WasmResult<Vec<u8>> {
        Ok(self.inner.to_bytes()?)
    }

    /// Reconstruct an `UnsignedTransaction` from the canonical bytes produced
    /// by `toBytes()` — the inverse of that method.
    ///
    /// Lets a coordinator (e.g. a multisig UI) persist a proposal as its exact signable bytes and
    /// rebuild it later. `client` supplies the chain name and must match the embedded chain hash.
    ///
    /// Bytes from a pre-fork SDK (no leading version byte) are rejected; rebuild from the inputs
    /// and re-sign.
    ///
    /// @param {Uint8Array} bytes - Bytes from a previous `toBytes()` call.
    /// @param {Client} client - The trading API client.
    /// @returns {UnsignedTransaction}
    /// @example
    /// ```js
    /// const unsigned = UnsignedTransaction.fromBytes(storedBytes, client);
    /// const display = unsigned.toDisplayMessage();
    /// const signableBytes = unsigned.toLedgerMultisigSignableBytes(config);
    /// ```
    #[cfg(feature = "full")]
    #[wasm_bindgen(js_name = fromBytes)]
    pub fn from_bytes(
        bytes: &[u8],
        client: &WasmTradingApi,
    ) -> WasmResult<WasmUnsignedTransaction> {
        Ok(WasmUnsignedTransaction {
            inner: UnsignedTransaction::from_bytes(bytes, &client.inner)?,
        })
    }

    /// Render the unsigned transaction payload as a human-readable message.
    ///
    /// Use this string in your own confirmation UI when an external wallet shows
    /// the raw Borsh bytes during `signMessage`. The wallet must still sign the
    /// bytes from `toBytes()`.
    ///
    /// @returns {string} Human-readable transaction payload for display.
    /// @example
    /// ```js
    /// const unsigned = Transaction.builder().callMessage(msg).buildUnsigned(client);
    /// console.log(unsigned.toDisplayMessage());
    /// const signature = await wallet.signMessage(unsigned.toBytes());
    /// ```
    #[cfg(feature = "full")]
    #[wasm_bindgen(js_name = toDisplayMessage)]
    pub fn to_display_message(&self) -> WasmResult<String> {
        Ok(self.inner.to_display_message()?)
    }

    /// Serialize into readable JSON bytes for offchain signing.
    ///
    /// External Solana wallets should sign these bytes when the backend uses
    /// the `solanaSimple` authenticator. The JSON includes `chain_name`,
    /// `details.chain_hash_fragment` and `version`; the current sequencer
    /// offchain authenticator also requires the envelope assembled by
    /// `SolanaOffchainTransaction.fromParts(...)`.
    /// Submit the result with `client.sendOffChainTransaction(...)`.
    ///
    /// @returns {Uint8Array} UTF-8 JSON bytes to pass to `wallet.signMessage`.
    /// @example
    /// ```js
    /// const unsigned = Transaction.builder().callMessage(msg).buildUnsigned(client);
    /// const message = unsigned.toMessageBytes();
    /// const signature = await wallet.signMessage(message);
    /// const pubKey = wallet.publicKey.toBytes();
    /// const tx = SolanaOffchainTransaction.fromParts(unsigned, signature, pubKey);
    /// await client.sendOffChainTransaction(tx);
    /// ```
    #[wasm_bindgen(js_name = toMessageBytes)]
    pub fn to_message_bytes(&self) -> WasmResult<Vec<u8>> {
        Ok(self.inner.to_message_bytes()?)
    }

    /// Return the 32-byte chain hash baked into this unsigned transaction.
    /// @returns {Uint8Array}
    #[wasm_bindgen(js_name = chainHash)]
    pub fn chain_hash(&self) -> Vec<u8> {
        self.inner.chain_hash().to_vec()
    }

    /// Build the bytes a Ledger hardware wallet must sign.
    ///
    /// Returns the 85-byte Solana off-chain preamble (using the chain hash as
    /// application domain) concatenated with the JSON message bytes. Pass the
    /// result to `wallet.signMessage`; then assemble and submit with
    /// `SolanaLedgerTransaction.fromParts(unsigned, pubKey, signature)` and
    /// `client.sendLedgerTransaction(tx)`.
    ///
    /// @param {Uint8Array} pubKey - 32-byte Solana public key.
    /// @returns {Uint8Array} Bytes to pass to `wallet.signMessage`.
    /// @example
    /// ```js
    /// const unsigned = Transaction.builder().callMessage(msg).buildUnsigned(client);
    /// const pubKey = ledgerWallet.publicKey.toBytes();
    /// const signableBytes = unsigned.toLedgerSignableBytes(pubKey);
    /// const signature = await ledgerWallet.signMessage(signableBytes);
    /// const tx = SolanaLedgerTransaction.fromParts(unsigned, pubKey, signature);
    /// await client.sendLedgerTransaction(tx);
    /// ```
    #[wasm_bindgen(js_name = toLedgerSignableBytes)]
    pub fn to_ledger_signable_bytes(&self, pub_key: &[u8]) -> WasmResult<Vec<u8>> {
        let pub_key: [u8; 32] = pub_key.try_into().map_err(|_| {
            WasmError::validation(format!(
                "expected 32-byte public key, got {}",
                pub_key.len()
            ))
        })?;
        Ok(self.inner.to_ledger_signable_bytes(&pub_key)?)
    }
}

/// A Solana offchain transaction using the spec-compliant Ledger wire format.
///
/// Use this for Ledger hardware wallets. Obtain bytes to sign from
/// `unsigned.toLedgerSignableBytes(pubKey)`, sign with the Ledger, then
/// assemble with `fromParts` and submit via `client.sendLedgerTransaction`.
#[wasm_bindgen(js_name = SolanaLedgerTransaction)]
pub struct WasmSolanaLedgerTransaction {
    pub(crate) inner: RustSolanaLedgerTransaction,
}

#[wasm_bindgen(js_class = SolanaLedgerTransaction)]
impl WasmSolanaLedgerTransaction {
    /// Assemble a Ledger transaction from an unsigned transaction, a 32-byte
    /// public key, and a 64-byte Ed25519 signature.
    ///
    /// @param {UnsignedTransaction} unsignedTx - The unsigned transaction.
    /// @param {Uint8Array} pubKey - 32-byte Solana public key.
    /// @param {Uint8Array} signature - 64-byte Ed25519 signature.
    /// @returns {SolanaLedgerTransaction}
    #[wasm_bindgen(js_name = fromParts)]
    pub fn from_parts(
        unsigned_tx: WasmUnsignedTransaction,
        pub_key: &[u8],
        signature: &[u8],
    ) -> WasmResult<WasmSolanaLedgerTransaction> {
        let pub_key: [u8; 32] = pub_key.try_into().map_err(|_| {
            WasmError::validation(format!(
                "expected 32-byte public key, got {}",
                pub_key.len()
            ))
        })?;
        let signature: [u8; 64] = signature.try_into().map_err(|_| {
            WasmError::validation(format!(
                "expected 64-byte signature, got {}",
                signature.len()
            ))
        })?;
        Ok(WasmSolanaLedgerTransaction {
            inner: RustSolanaLedgerTransaction::from_parts(unsigned_tx.inner, pub_key, signature)?,
        })
    }

    /// Serialize to the raw binary wire format.
    /// @returns {Uint8Array}
    #[wasm_bindgen(js_name = toBytes)]
    pub fn to_bytes(&self) -> Vec<u8> {
        self.inner.to_bytes()
    }

    /// Serialize to wire format and base64-encode.
    /// @returns {string}
    #[wasm_bindgen(js_name = toBase64)]
    pub fn to_base64(&self) -> String {
        self.inner.to_base64()
    }
}

/// A Solana offchain transaction ready for submission.
///
/// Use this with external Solana wallets when you want the wallet to sign
/// readable JSON instead of Borsh bytes.
#[wasm_bindgen(js_name = SolanaOffchainTransaction)]
pub struct WasmSolanaOffchainTransaction {
    pub(crate) inner: RustSolanaOffchainTransaction,
}

#[wasm_bindgen(js_class = SolanaOffchainTransaction)]
impl WasmSolanaOffchainTransaction {
    /// Assemble a Solana offchain transaction from an unsigned transaction, a
    /// 64-byte Ed25519 signature, and a 32-byte public key.
    ///
    /// Use after signing `unsigned.toMessageBytes()`.
    ///
    /// @param {UnsignedTransaction} unsignedTx - The unsigned transaction.
    /// @param {Uint8Array} signature - 64-byte Ed25519 signature.
    /// @param {Uint8Array} pubKey - 32-byte Solana public key.
    /// @returns {SolanaOffchainTransaction}
    #[wasm_bindgen(js_name = fromParts)]
    pub fn from_parts(
        unsigned_tx: WasmUnsignedTransaction,
        signature: &[u8],
        pub_key: &[u8],
    ) -> WasmResult<WasmSolanaOffchainTransaction> {
        let signature: [u8; 64] = signature.try_into().map_err(|_| {
            WasmError::validation(format!(
                "expected 64-byte signature, got {}",
                signature.len()
            ))
        })?;
        let pub_key: [u8; 32] = pub_key.try_into().map_err(|_| {
            WasmError::validation(format!(
                "expected 32-byte public key, got {}",
                pub_key.len()
            ))
        })?;
        Ok(WasmSolanaOffchainTransaction {
            inner: RustSolanaOffchainTransaction::from_parts(
                unsigned_tx.inner,
                signature,
                pub_key,
            )?,
        })
    }

    /// Borsh-serialize the Solana offchain transaction to bytes.
    /// @returns {Uint8Array}
    #[wasm_bindgen(js_name = toBytes)]
    pub fn to_bytes(&self) -> WasmResult<Vec<u8>> {
        Ok(self.inner.to_bytes()?)
    }

    /// Borsh-serialize and base64-encode the Solana offchain transaction.
    /// @returns {string}
    #[wasm_bindgen(js_name = toBase64)]
    pub fn to_base64(&self) -> WasmResult<String> {
        Ok(self.inner.to_base64()?)
    }
}

/// A signed transaction ready for submission.
///
/// Passed directly to `Client.submitTransaction` or serialised to base64 via
/// `toBase64()` for WebSocket submission.
#[cfg(feature = "full")]
#[wasm_bindgen(js_name = SignedTransaction)]
pub struct WasmTransaction {
    pub(crate) inner: RustSignedTransaction,
}

#[cfg(feature = "full")]
#[wasm_bindgen(js_class = SignedTransaction)]
impl WasmTransaction {
    /// Assemble a signed transaction from an unsigned transaction, a 64-byte
    /// Ed25519 signature, and a 32-byte public key.
    ///
    /// Use after signing the bytes from `unsigned.toBytes()`.
    #[wasm_bindgen(js_name = fromParts)]
    pub fn from_parts(
        unsigned_tx: WasmUnsignedTransaction,
        signature: &[u8],
        pub_key: &[u8],
    ) -> WasmResult<WasmTransaction> {
        let signature: [u8; 64] = signature.try_into().map_err(|_| {
            WasmError::validation(format!(
                "expected 64-byte signature, got {}",
                signature.len()
            ))
        })?;
        let pub_key: [u8; 32] = pub_key.try_into().map_err(|_| {
            WasmError::validation(format!(
                "expected 32-byte public key, got {}",
                pub_key.len()
            ))
        })?;
        Ok(WasmTransaction {
            inner: RustTransaction::from_parts(unsigned_tx.inner, signature, pub_key),
        })
    }

    /// Borsh-serialize the signed transaction to bytes.
    ///
    /// Useful for comparing two signed transactions byte-by-byte.
    #[wasm_bindgen(js_name = toBytes)]
    pub fn to_bytes(&self) -> WasmResult<Vec<u8>> {
        Ok(RustTransaction::to_bytes(&self.inner)?)
    }

    /// Borsh-serialise and base64-encode the transaction.
    ///
    /// Use this when you need to pass the transaction over a WebSocket
    /// connection (e.g. `WebsocketHandle.orderPlace`).
    #[wasm_bindgen(js_name = toBase64)]
    pub fn to_base64(&self) -> WasmResult<String> {
        Ok(RustTransaction::to_base64(&self.inner)?)
    }
}

/// Transaction builder entry point.
///
/// Use `Transaction.builder()` to create a new builder, then chain
/// the required fields and call `.build(client)`, `.buildUnsigned(client)`,
/// or `.send(client)`.
#[wasm_bindgen(js_name = Transaction)]
pub struct WasmTransactionEntry;

#[wasm_bindgen(js_class = Transaction)]
impl WasmTransactionEntry {
    /// Create a new transaction builder.
    pub fn builder() -> WasmTransactionBuilder {
        WasmTransactionBuilder::new()
    }
}

/// Fluent builder for constructing and submitting transactions.
///
/// Created via `Transaction.builder()`.
///
/// # Required Fields
///
/// - `callMessage` - The action to execute (e.g., place order, withdraw)
///
/// # Optional Fields (fall back to client defaults if not set)
///
/// - `maxFee` - Maximum fee willing to pay (in base units)
/// - `priorityFeeBips` - Priority fee in basis points
/// - `gasLimit` - Optional gas limit [ref_time, proof_size]
/// - `generation` - Uniqueness generation value (default: current unix timestamp in milliseconds)
/// - `nonce` / `window` - Alternative uniqueness types (mutually exclusive with `generation`)
/// - `addressOverride` - Account to execute as (default: the signer's own address)
/// - `signer` - Keypair to sign the transaction (not required for `buildUnsigned`)
#[wasm_bindgen(js_name = TransactionBuilder)]
pub struct WasmTransactionBuilder {
    call: Option<RuntimeCall>,
    max_fee: Option<u64>,
    priority_fee_bips: Option<u64>,
    gas_limit: Option<[u64; 2]>,
    uniqueness: Option<UniquenessData>,
    address_override: Option<Address>,
    #[cfg(feature = "full")]
    signer: Option<WasmKeypair>,
}

impl WasmTransactionBuilder {
    fn new() -> Self {
        WasmTransactionBuilder {
            call: None,
            max_fee: None,
            priority_fee_bips: None,
            gas_limit: None,
            uniqueness: None,
            address_override: None,
            #[cfg(feature = "full")]
            signer: None,
        }
    }
}

#[wasm_bindgen(js_class = TransactionBuilder)]
impl WasmTransactionBuilder {
    /// Set the action for this transaction (required).
    ///
    /// Build a `RuntimeCall` with `RuntimeCall.exchange(typedCallMessage)` or
    /// `RuntimeCall.fromJson(json)`.
    /// @param {RuntimeCall} call - The runtime call (exchange action) to send.
    /// @returns {TransactionBuilder}
    #[cfg(feature = "full")]
    pub fn call(mut self, call: WasmRuntimeCall) -> WasmTransactionBuilder {
        self.call = Some(call.inner);
        self
    }

    /// Set the action from a typed call message.
    #[wasm_bindgen(js_name = callMessage)]
    pub fn call_message(mut self, msg: WasmCallMessage) -> WasmTransactionBuilder {
        self.call = Some(msg.inner);
        self
    }

    /// Set the maximum fee (in base units) willing to pay for this transaction.
    #[wasm_bindgen(js_name = maxFee)]
    pub fn max_fee(mut self, fee: u64) -> WasmTransactionBuilder {
        self.max_fee = Some(fee);
        self
    }

    /// Set the priority fee in basis points.
    #[wasm_bindgen(js_name = priorityFeeBips)]
    pub fn priority_fee_bips(mut self, bips: u64) -> WasmTransactionBuilder {
        self.priority_fee_bips = Some(bips);
        self
    }

    /// Set the gas limit for this transaction.
    ///
    /// Takes [ref_time, proof_size] as parameters.
    #[wasm_bindgen(js_name = gasLimit)]
    pub fn gas_limit(mut self, ref_time: u64, proof_size: u64) -> WasmTransactionBuilder {
        self.gas_limit = Some([ref_time, proof_size]);
        self
    }

    /// Use window-based uniqueness with an explicit value.
    ///
    /// This is the default uniqueness mode (seeded with a microsecond unix
    /// timestamp when unset); call this only to pin a specific value. Window
    /// values must be unique per credential but need not be consecutive.
    /// Setting `nonce`/`generation`/`window` more than once keeps the last.
    /// @param {bigint} window - The window value to use.
    /// @returns {TransactionBuilder}
    pub fn window(mut self, window: u64) -> WasmTransactionBuilder {
        self.uniqueness = Some(UniquenessData::Window(window));
        self
    }

    /// Use generation-based uniqueness.
    ///
    /// Setting `nonce`/`generation`/`window` more than once keeps the last.
    /// @param {bigint} generation - The generation value to use.
    /// @returns {TransactionBuilder}
    pub fn generation(mut self, generation: u64) -> WasmTransactionBuilder {
        self.uniqueness = Some(UniquenessData::Generation(generation));
        self
    }

    /// Use nonce-based uniqueness (unique and consecutive per credential).
    ///
    /// Setting `nonce`/`generation`/`window` more than once keeps the last.
    /// @param {bigint} nonce - The credential nonce.
    /// @returns {TransactionBuilder}
    pub fn nonce(mut self, nonce: u64) -> WasmTransactionBuilder {
        self.uniqueness = Some(UniquenessData::Nonce(nonce));
        self
    }

    /// Execute the transaction as another account.
    ///
    /// By default a transaction executes as the signer's own default address.
    /// Set this to execute as an account that explicitly authorised the
    /// signer's credential (e.g. a multisig or a delegated account). The
    /// override is signed as part of the transaction and included in both the
    /// Borsh payload (`toBytes()`) and the Solana offchain JSON
    /// (`toMessageBytes()`).
    /// @param {string} address - Base58 address of the account to execute as.
    /// @returns {TransactionBuilder}
    /// @example
    /// ```js
    /// const tx = Transaction.builder()
    ///     .callMessage(User.cancelAllOrders())
    ///     .addressOverride(multisigAddress)
    ///     .signer(memberKeypair)
    ///     .build(client);
    /// ```
    #[wasm_bindgen(js_name = addressOverride)]
    pub fn address_override(mut self, address: &str) -> WasmResult<WasmTransactionBuilder> {
        self.address_override = Some(parse_addr(address).map_err(WasmError::validation)?);
        Ok(self)
    }

    /// Set the keypair used to sign this transaction.
    #[cfg(feature = "full")]
    pub fn signer(mut self, keypair: WasmKeypair) -> WasmTransactionBuilder {
        self.signer = Some(keypair);
        self
    }

    /// Build the unsigned transaction without signing using an offline `TxContext`.
    /// @param {TxContext} ctx - Schema-validated transaction context.
    /// @returns {UnsignedTransaction}
    #[cfg(not(feature = "full"))]
    #[wasm_bindgen(js_name = buildUnsigned)]
    pub fn build_unsigned(self, ctx: &WasmTxContext) -> WasmResult<WasmUnsignedTransaction> {
        self.build_unsigned_with_context(ctx)
    }

    /// Build the unsigned transaction without signing using an offline `TxContext`.
    /// @param {TxContext} ctx - Schema-validated transaction context.
    /// @returns {UnsignedTransaction}
    #[wasm_bindgen(js_name = buildUnsignedWithContext)]
    pub fn build_unsigned_with_context(
        self,
        ctx: &WasmTxContext,
    ) -> WasmResult<WasmUnsignedTransaction> {
        let call = self.call.ok_or("call is required (set via .call(...))")?;
        let max_fee = self
            .max_fee
            .map(|f| f as u128)
            .unwrap_or_else(|| ctx.inner.max_fee().0);
        let priority_fee_bips = self
            .priority_fee_bips
            .unwrap_or_else(|| ctx.inner.max_priority_fee_bips().0);
        let gas_limit = self.gas_limit.map(Gas).or_else(|| ctx.inner.gas_limit());

        let unsigned = UnsignedTransaction::from_runtime_call_with_context(
            call,
            max_fee,
            priority_fee_bips,
            gas_limit,
            self.uniqueness,
            self.address_override,
            &ctx.inner,
        )?;
        Ok(WasmUnsignedTransaction { inner: unsigned })
    }

    /// Build the unsigned transaction without signing.
    ///
    /// Returns an `UnsignedTransaction` that can be signed externally:
    ///
    /// ```js
    /// const unsigned = Transaction.builder()
    ///     .callMessage(callMsg)
    ///     .maxFee(10_000_000n)
    ///     .buildUnsigned(client);
    ///
    /// const signable = unsigned.toBytes();
    /// const signature = myExternalSigner(signable);
    /// const signed = SignedTransaction.fromParts(unsigned, signature, pubKey);
    /// ```
    #[cfg(feature = "full")]
    #[wasm_bindgen(js_name = buildUnsigned)]
    pub fn build_unsigned(self, client: &WasmTradingApi) -> WasmResult<WasmUnsignedTransaction> {
        let call = self.call.ok_or("call is required (set via .call(...))")?;

        let max_fee = self
            .max_fee
            .map(|f| f as u128)
            .unwrap_or_else(|| client.inner.max_fee().0);
        let priority_fee_bips = self
            .priority_fee_bips
            .unwrap_or_else(|| client.inner.max_priority_fee_bips().0);
        let gas_limit = self.gas_limit.map(Gas).or_else(|| client.inner.gas_limit());

        let unsigned = UnsignedTransaction::from_runtime_call(
            call,
            max_fee,
            priority_fee_bips,
            gas_limit,
            self.uniqueness,
            self.address_override,
            &client.inner,
        )?;

        Ok(WasmUnsignedTransaction { inner: unsigned })
    }

    /// Build the signed transaction without sending it.
    #[cfg(feature = "full")]
    pub fn build(self, client: &WasmTradingApi) -> WasmResult<WasmTransaction> {
        let call = self.call.ok_or("call is required (set via .call(...))")?;

        let max_fee = self.max_fee.map(|f| f as u128);
        let gas_limit = self.gas_limit.map(Gas);
        let signer_ref = self.signer.as_ref().map(|s| &s.inner);

        let signed = RustTransaction::from_runtime_call(
            call,
            max_fee,
            self.priority_fee_bips,
            gas_limit,
            self.uniqueness,
            self.address_override,
            signer_ref,
            &client.inner,
        )?;

        Ok(WasmTransaction { inner: signed })
    }

    /// Sign and submit the transaction to the network.
    /// @param {Client} client - The trading API client.
    /// @returns {Promise<SubmitTxResponse>}
    #[cfg(feature = "full")]
    pub async fn send(
        self,
        client: &WasmTradingApi,
    ) -> WasmResult<crate::generated::WasmSubmitTxResponse> {
        let tx = self.build(client)?;
        client.send_transaction(&tx).await
    }
}

impl Default for WasmTransactionBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "full")]
#[wasm_bindgen(js_class = Client)]
impl WasmTradingApi {
    /// Send a signed transaction to the network via REST.
    /// @param {Transaction} tx - A signed transaction.
    /// @returns {Promise<SubmitTxResponse>}
    #[wasm_bindgen(js_name = sendTransaction)]
    pub async fn send_transaction(
        &self,
        tx: &WasmTransaction,
    ) -> WasmResult<crate::generated::WasmSubmitTxResponse> {
        let resp = self.inner.send_transaction(&tx.inner).await?;
        Ok(crate::generated::WasmSubmitTxResponse(resp))
    }

    /// Send a Solana offchain transaction to the sequencer via REST.
    /// @param {SolanaOffchainTransaction} tx - A signed Solana offchain transaction.
    /// @returns {Promise<SubmitTxResponse>}
    #[wasm_bindgen(js_name = sendOffChainTransaction)]
    pub async fn send_off_chain_transaction(
        &self,
        tx: &WasmSolanaOffchainTransaction,
    ) -> WasmResult<crate::generated::WasmSubmitTxResponse> {
        let resp = self.inner.send_offchain_transaction(&tx.inner).await?;
        Ok(crate::generated::WasmSubmitTxResponse(resp))
    }

    /// Send a Ledger-signed transaction to the sequencer via REST.
    ///
    /// Use this with Ledger hardware wallets. Sign with
    /// `unsigned.toLedgerSignableBytes(pubKey)`, then assemble via
    /// `SolanaLedgerTransaction.fromParts(unsigned, pubKey, signature)`.
    ///
    /// @param {SolanaLedgerTransaction} tx - A signed Ledger transaction.
    /// @returns {Promise<SubmitTxResponse>}
    #[wasm_bindgen(js_name = sendLedgerTransaction)]
    pub async fn send_ledger_transaction(
        &self,
        tx: &WasmSolanaLedgerTransaction,
    ) -> WasmResult<crate::generated::WasmSubmitTxResponse> {
        let resp = self.inner.send_ledger_transaction(&tx.inner).await?;
        Ok(crate::generated::WasmSubmitTxResponse(resp))
    }

    /// Sign and submit a call message in one step.
    ///
    /// Shorthand for `Transaction.builder().callMessage(msg).send(client)` with the client's
    /// default keypair, max fee, and gas settings.
    ///
    /// @param {CallMessage} msg - A call message (e.g. from `User.placeOrders(...)`)
    /// @returns {Promise<SubmitTxResponse>}
    ///
    /// @example
    /// ```js
    /// const resp = await client.sendCallMessage(User.placeOrders({
    ///   marketId: 0,
    ///   orders: [{ price: '50000.0', size: '0.1', side: 'Bid', orderType: 'Limit', reduceOnly: false }],
    ///   replace: false,
    /// }));
    /// ```
    #[wasm_bindgen(js_name = sendCallMessage)]
    pub async fn send_call_message(
        &self,
        msg: WasmCallMessage,
    ) -> WasmResult<crate::generated::WasmSubmitTxResponse> {
        let resp = self.inner.send_runtime_call(msg.inner).await?;
        Ok(crate::generated::WasmSubmitTxResponse(resp))
    }
}
