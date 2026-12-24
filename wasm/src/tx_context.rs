use bullet_exchange_interface::message::UserActionDiscriminants;
use bullet_rust_sdk::TxContext;
use wasm_bindgen::prelude::*;

use crate::errors::WasmResult;

#[cfg(not(feature = "full"))]
const TX_SCHEMA_JSON: &str = include_str!(concat!(env!("OUT_DIR"), "/tx_schema.json"));

fn parse_user_actions(
    user_actions: Option<Vec<String>>,
) -> WasmResult<Option<Vec<UserActionDiscriminants>>> {
    user_actions
        .map(|actions| {
            actions
                .iter()
                .map(|s| {
                    UserActionDiscriminants::try_from(s.as_str())
                        .map_err(|_| format!("unknown UserAction variant: {s}"))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()
        .map_err(Into::into)
}

/// Offline transaction-building context validated against `/rollup/schema`.
#[wasm_bindgen(js_name = TxContext)]
pub struct WasmTxContext {
    pub(crate) inner: TxContext,
}

#[wasm_bindgen(js_class = TxContext)]
impl WasmTxContext {
    /// Validate `/rollup/schema` JSON against this build's types and create a `TxContext`.
    /// @param {string} schemaJson - Raw JSON body from `GET /rollup/schema`.
    /// @param {string[]} [userActions] - Optional `UserAction` variant names to narrow validation.
    /// @returns {TxContext}
    #[wasm_bindgen(js_name = fromSchemaJson)]
    pub fn from_schema_json(
        schema_json: &str,
        user_actions: Option<Vec<String>>,
    ) -> WasmResult<WasmTxContext> {
        let parsed = parse_user_actions(user_actions)?;
        #[cfg(feature = "full")]
        let inner = TxContext::from_schema_json(schema_json, parsed, None, None, None)?;
        #[cfg(not(feature = "full"))]
        let inner = TxContext::from_schema_json_with_local_schema(
            schema_json,
            TX_SCHEMA_JSON,
            parsed,
            None,
            None,
            None,
        )?;
        Ok(WasmTxContext { inner })
    }

    /// Re-validate `/rollup/schema` JSON and update the cached `chainHash`.
    /// @param {string} schemaJson - Raw JSON body from `GET /rollup/schema`.
    /// @returns {void}
    #[wasm_bindgen(js_name = refreshSchemaJson)]
    pub fn refresh_schema_json(&self, schema_json: &str) -> WasmResult<()> {
        #[cfg(feature = "full")]
        self.inner.refresh_schema_json(schema_json)?;
        #[cfg(not(feature = "full"))]
        self.inner
            .refresh_schema_json_with_local_schema(schema_json, TX_SCHEMA_JSON)?;
        Ok(())
    }

    /// Chain ID for the validated schema.
    /// @returns {bigint}
    #[wasm_bindgen(js_name = chainId)]
    pub fn chain_id(&self) -> u64 {
        self.inner.chain_id()
    }

    /// Chain hash as 32 bytes.
    /// @returns {Uint8Array}
    #[wasm_bindgen(js_name = chainHash)]
    pub fn chain_hash(&self) -> Vec<u8> {
        self.inner.chain_hash().to_vec()
    }

    /// Chain name for the validated schema.
    /// @returns {string}
    #[wasm_bindgen(js_name = chainName)]
    pub fn chain_name(&self) -> String {
        self.inner.chain_name()
    }

    /// Default max fee (in base units) for transactions.
    /// @returns {bigint}
    #[wasm_bindgen(js_name = maxFee)]
    pub fn max_fee(&self) -> u64 {
        self.inner.max_fee().0 as u64
    }

    /// Default max priority fee in basis points.
    /// @returns {bigint}
    #[wasm_bindgen(js_name = maxPriorityFeeBips)]
    pub fn max_priority_fee_bips(&self) -> u64 {
        self.inner.max_priority_fee_bips().0
    }
}
