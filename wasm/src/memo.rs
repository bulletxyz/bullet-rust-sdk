//! WASM wrapper for the fast-bridge deposit memo encoder.

use bullet_rust_sdk::{SDKError, encode_fast_bridge_memo};
use js_sys::{Array, Reflect};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use crate::errors::{WasmError, WasmResult};
use crate::transaction_builder::{
    JsBalanceBucket, StrictJsArgs, parse_required_args, validate_object_keys,
};

#[wasm_bindgen(typescript_custom_section)]
const TS_FAST_BRIDGE_MEMO_TYPES: &'static str = r#"export type FastBridgeBalanceBucket =
  | { type: "bank" }
  | { type: "cross" }
  | { type: "spot" }
  | { type: "iso"; marketId: number };

export interface EncodeFastBridgeMemoArgs {
  toAddress: string;
  subAccountIndex?: number | null;
  balance: FastBridgeBalanceBucket;
}
"#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JsEncodeFastBridgeMemoArgs {
    to_address: String,
    #[serde(default)]
    sub_account_index: Option<f64>,
    balance: JsBalanceBucket,
}

impl StrictJsArgs for JsEncodeFastBridgeMemoArgs {
    fn validate_keys(value: &JsValue) -> WasmResult<()> {
        if !value.is_object() || Array::is_array(value) {
            return Ok(());
        }
        validate_object_keys(
            value,
            &["toAddress", "subAccountIndex", "balance"],
            "EncodeFastBridgeMemoArgs",
        )?;
        if let Ok(balance) = Reflect::get(value, &JsValue::from_str("balance"))
            && !balance.is_null()
            && !balance.is_undefined()
        {
            JsBalanceBucket::validate_keys(&balance)?;
        }
        Ok(())
    }
}

/// Encode a memo directing a bridged deposit to someone other than the depositor.
///
/// Pass the returned bytes as the `memo` argument of Hyperlane's
/// `TransferRemoteWithMemo` when bridging from Solana. Without a memo the deposit
/// is credited to the depositor's own wallet, which is the existing behaviour.
///
/// @throws If `toAddress` is not a valid address or not one a memo may name,
///   `subAccountIndex` or `balance.marketId` is not a whole number in range
///   (`NaN`, fractions, and values beyond the type are all refused, never rounded
///   or wrapped), `balance` is an unsupported protocol pool, or unknown fields
///   are passed.
/// @example
/// const memo = encodeFastBridgeMemo({ toAddress: recipient, balance: { type: "cross" } });
#[wasm_bindgen(js_name = encodeFastBridgeMemo)]
pub fn encode_fast_bridge_memo_wasm(
    #[wasm_bindgen(unchecked_param_type = "EncodeFastBridgeMemoArgs")] args: JsValue,
) -> Result<Vec<u8>, WasmError> {
    let parsed: JsEncodeFastBridgeMemoArgs = parse_required_args(args)?;
    // `f64`, not `u32`: wasm-bindgen's glue for integer params emits `(x) >>> 0`,
    // so `NaN` (what `parseInt("")` yields) would arrive as sub-account 0 and
    // `3.9` as 3 — silently crediting a destination the caller never named.
    let sub_account_index = parsed
        .sub_account_index
        .map(|v| exact_index(v, "subAccountIndex", u32::MAX))
        .transpose()?;
    let balance = parsed
        .balance
        .into_domain()
        .map_err(WasmError::validation)?;
    encode_fast_bridge_memo(&parsed.to_address, sub_account_index, balance).map_err(WasmError::from)
}

/// Narrow a JS number to an exact integer in `0..=max`, refusing everything a
/// cast would have quietly accepted.
///
/// `max` is at most `u32::MAX`, far inside the range where an `f64` represents
/// every integer exactly, so the comparisons below are not approximate and the
/// cast afterwards cannot round.
fn exact_index(value: f64, field: &str, max: u32) -> Result<u32, WasmError> {
    if !value.is_finite() || value.fract() != 0.0 || value < 0.0 || value > f64::from(max) {
        return Err(SDKError::InvalidMemo(format!(
            "{field} must be a whole number in 0..={max}, got {value}"
        ))
        .into());
    }
    Ok(value as u32)
}
