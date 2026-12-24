use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[cfg(not(feature = "schema"))]
use bullet_exchange_interface::message::UserActionDiscriminants;
#[cfg(feature = "schema")]
use bullet_exchange_interface::message::{
    AdminActionDiscriminants, KeeperActionDiscriminants, PublicActionDiscriminants,
    UserActionDiscriminants, VaultActionDiscriminants,
};
#[cfg(feature = "schema")]
use bullet_exchange_interface::schema::{Schema, SchemaFile, trim_matching_variants};
#[cfg(not(feature = "schema"))]
use bullet_exchange_interface::transaction::{Amount, Gas, PriorityFeeBips};
#[cfg(feature = "schema")]
use bullet_exchange_interface::transaction::{
    Amount, Gas, PriorityFeeBips, Transaction as SignedTransaction, bank, warp,
};
use web_time::{SystemTime, UNIX_EPOCH};

use crate::types::CallMessage;
#[cfg(feature = "schema")]
use crate::{SDKError, SDKResult};

pub struct ChainData {
    pub chain_hash: [u8; 32],
    pub chain_id: u64,
    pub chain_name: String,
}

pub const MAX_FEE: &Amount = &Amount(10_000_000_000_u128);
pub const MAX_PRIORITY_FEE_BIPS: &PriorityFeeBips = &PriorityFeeBips(0);

struct TxContextInner {
    chain_id: u64,
    chain_hash: Mutex<[u8; 32]>,
    chain_name: String,
    user_actions: Option<Vec<UserActionDiscriminants>>,
    /// In-memory monotonic counter for default `Window` uniqueness; seeded from unix millis.
    window_nonce: AtomicU64,
    max_priority_fee_bips: PriorityFeeBips,
    max_fee: Amount,
    gas_limit: Option<Gas>,
}

/// Offline transaction-building context derived from `/rollup/schema`.
///
/// Cheaply `Clone`able via `Arc`; shares `chain_hash` and the monotonic window nonce across
/// clones without any HTTP dependency.
#[derive(Clone)]
pub struct TxContext {
    inner: Arc<TxContextInner>,
}

impl TxContext {
    #[must_use]
    pub fn from_chain_data(
        chain_data: ChainData,
        user_actions: Option<Vec<UserActionDiscriminants>>,
        max_fee: Option<Amount>,
        max_priority_fee_bips: Option<PriorityFeeBips>,
        gas_limit: Option<Gas>,
    ) -> Self {
        Self {
            inner: Arc::new(TxContextInner {
                chain_id: chain_data.chain_id,
                chain_hash: Mutex::new(chain_data.chain_hash),
                chain_name: chain_data.chain_name,
                user_actions,
                window_nonce: AtomicU64::new(0),
                max_priority_fee_bips: max_priority_fee_bips.unwrap_or(*MAX_PRIORITY_FEE_BIPS),
                max_fee: max_fee.unwrap_or(*MAX_FEE),
                gas_limit,
            }),
        }
    }

    pub fn set_chain_hash(&self, chain_hash: [u8; 32]) {
        *self
            .inner
            .chain_hash
            .lock()
            .expect("Taking the chain-hash lock can never fail.") = chain_hash;
    }

    #[cfg(feature = "schema")]
    pub fn from_schema_json(
        schema_json: &str,
        user_actions: Option<Vec<UserActionDiscriminants>>,
        max_fee: Option<Amount>,
        max_priority_fee_bips: Option<PriorityFeeBips>,
        gas_limit: Option<Gas>,
    ) -> SDKResult<Self> {
        let our_schema = Schema::of_single_type::<SignedTransaction>().map_err(|e| {
            SDKError::InvalidSchemaResponse(format!("failed to derive local schema: {e:?}"))
        })?;
        let chain_data =
            validate_against_local_schema(&our_schema, schema_json, user_actions.as_deref())?;
        Ok(Self::from_chain_data(
            chain_data,
            user_actions,
            max_fee,
            max_priority_fee_bips,
            gas_limit,
        ))
    }

    #[cfg(feature = "schema")]
    pub fn refresh_schema_json(&self, schema_json: &str) -> SDKResult<()> {
        let our_schema = Schema::of_single_type::<SignedTransaction>().map_err(|e| {
            SDKError::InvalidSchemaResponse(format!("failed to derive local schema: {e:?}"))
        })?;
        let chain_data = validate_against_local_schema(
            &our_schema,
            schema_json,
            self.inner.user_actions.as_deref(),
        )?;
        self.set_chain_hash(chain_data.chain_hash);
        Ok(())
    }

    /// Validate `schema_json` against a pre-serialized local `Schema` JSON.
    ///
    /// Separate from [`from_schema_json`](Self::from_schema_json) so size-sensitive builds (e.g.
    /// WASM `/tx`) can embed a build-time pre-trimmed schema and let LLVM DCE drop
    /// `Schema::of_single_type`.
    #[cfg(feature = "schema")]
    pub fn from_schema_json_with_local_schema(
        schema_json: &str,
        local_schema_json: &str,
        user_actions: Option<Vec<UserActionDiscriminants>>,
        max_fee: Option<Amount>,
        max_priority_fee_bips: Option<PriorityFeeBips>,
        gas_limit: Option<Gas>,
    ) -> SDKResult<Self> {
        let our_schema = serde_json::from_str::<Schema>(local_schema_json).map_err(|e| {
            SDKError::InvalidSchemaResponse(format!("failed to parse local schema: {e}"))
        })?;
        let chain_data =
            validate_against_local_schema(&our_schema, schema_json, user_actions.as_deref())?;
        Ok(Self::from_chain_data(
            chain_data,
            user_actions,
            max_fee,
            max_priority_fee_bips,
            gas_limit,
        ))
    }

    /// Re-validate `schema_json` against a pre-serialized local `Schema` JSON and update
    /// `chain_hash`.
    #[cfg(feature = "schema")]
    pub fn refresh_schema_json_with_local_schema(
        &self,
        schema_json: &str,
        local_schema_json: &str,
    ) -> SDKResult<()> {
        let our_schema = serde_json::from_str::<Schema>(local_schema_json).map_err(|e| {
            SDKError::InvalidSchemaResponse(format!("failed to parse local schema: {e}"))
        })?;
        let chain_data = validate_against_local_schema(
            &our_schema,
            schema_json,
            self.inner.user_actions.as_deref(),
        )?;
        self.set_chain_hash(chain_data.chain_hash);
        Ok(())
    }

    pub(crate) fn next_window_nonce(&self) -> u64 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.inner.window_nonce.fetch_max(now, Ordering::Relaxed);
        self.inner.window_nonce.fetch_add(1, Ordering::Relaxed)
    }

    /// Decides whether a given enum variant participates in schema compatibility checking.
    ///
    /// Pins `Transaction::V0 -> RuntimeCall::Exchange -> CallMessage::*`; when `user_actions` is
    /// set, narrows validation to `CallMessage::User` and the listed `UserAction` variants.
    #[cfg(feature = "schema")]
    pub(crate) fn filter_variants(
        name: &str,
        variant: &str,
        user_actions: Option<&[UserActionDiscriminants]>,
    ) -> bool {
        let Some(user_actions) = user_actions else {
            return match name {
                "Transaction" => variant == "V0",
                "RuntimeCall" => matches!(variant, "Exchange" | "Bank" | "Warp"),
                "CallMessage" => {
                    matches!(variant, "Admin" | "Keeper" | "Public" | "User" | "Vault")
                        || bank::CallMessageDiscriminants::try_from(variant).is_ok()
                        || warp::CallMessageDiscriminants::try_from(variant).is_ok()
                }
                "AdminAction" => AdminActionDiscriminants::try_from(variant).is_ok(),
                "KeeperAction" => KeeperActionDiscriminants::try_from(variant).is_ok(),
                "PublicAction" => PublicActionDiscriminants::try_from(variant).is_ok(),
                "UserAction" => UserActionDiscriminants::try_from(variant).is_ok(),
                "VaultAction" => VaultActionDiscriminants::try_from(variant).is_ok(),
                "UniquenessData" => matches!(variant, "Nonce" | "Generation" | "Window"),
                _ => true,
            };
        };

        match name {
            "Transaction" => variant == "V0",
            "RuntimeCall" => variant == "Exchange",
            "CallMessage" => variant == "User",
            "UserAction" => UserActionDiscriminants::try_from(variant)
                .map(|v| user_actions.contains(&v))
                .unwrap_or(false),
            "UniquenessData" => matches!(variant, "Nonce" | "Generation" | "Window"),
            _ => true,
        }
    }

    pub(crate) fn call_message_was_validated(
        call_message: &CallMessage,
        user_actions: Option<&[UserActionDiscriminants]>,
    ) -> bool {
        let Some(user_actions) = user_actions else {
            return true;
        };
        match call_message {
            CallMessage::User(action) => user_actions.contains(&action.into()),
            _ => false,
        }
    }

    #[must_use]
    pub fn chain_id(&self) -> u64 {
        self.inner.chain_id
    }

    #[must_use]
    pub fn chain_hash(&self) -> [u8; 32] {
        *self
            .inner
            .chain_hash
            .lock()
            .expect("Taking the chain-hash lock can never fail.")
    }

    #[must_use]
    pub fn chain_name(&self) -> String {
        self.inner.chain_name.clone()
    }

    #[must_use]
    pub fn user_actions(&self) -> &Option<Vec<UserActionDiscriminants>> {
        &self.inner.user_actions
    }

    #[must_use]
    pub fn max_fee(&self) -> Amount {
        self.inner.max_fee
    }

    #[must_use]
    pub fn max_priority_fee_bips(&self) -> PriorityFeeBips {
        self.inner.max_priority_fee_bips
    }

    #[must_use]
    pub fn gas_limit(&self) -> Option<Gas> {
        self.inner.gas_limit.clone()
    }
}

#[cfg(feature = "schema")]
fn validate_against_local_schema(
    our_schema: &Schema,
    schema_json: &str,
    user_actions: Option<&[UserActionDiscriminants]>,
) -> SDKResult<ChainData> {
    let schema_file = serde_json::from_str::<SchemaFile>(schema_json)
        .map_err(|e| SDKError::InvalidSchemaResponse(format!("failed to parse SchemaFile: {e}")))?;
    let filter =
        |name: &str, variant: &str| TxContext::filter_variants(name, variant, user_actions);
    let (left, right) = trim_matching_variants(our_schema, &schema_file.schema, &filter);
    if left != right {
        return Err(SDKError::SchemaOutdated);
    }
    if let Some(requested) = user_actions
        && !requested.is_empty()
    {
        let trimmed = serde_json::to_value(&left).map_err(|e| {
            SDKError::InvalidSchemaResponse(format!("failed to inspect trimmed schema: {e}"))
        })?;
        let present: Vec<UserActionDiscriminants> = trimmed
            .as_array()
            .into_iter()
            .flatten()
            .find(|ty| {
                ty.get("Enum")
                    .and_then(|e| e.get("type_name"))
                    .and_then(|n| n.as_str())
                    == Some("UserAction")
            })
            .and_then(|ty| ty.get("Enum"))
            .and_then(|e| e.get("variants"))
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.get("name").and_then(|n| n.as_str()))
            .filter_map(|name| UserActionDiscriminants::try_from(name).ok())
            .collect();
        if requested.iter().any(|action| !present.contains(action)) {
            return Err(SDKError::SchemaOutdated);
        }
    }

    let chain_hash_bytes = hex::decode(schema_file.chain_hash.replace("0x", ""))
        .map_err(|e| SDKError::InvalidChainHash(e.to_string()))?;
    let chain_hash = chain_hash_bytes.try_into().map_err(|v: Vec<u8>| {
        SDKError::InvalidChainHash(format!("expected 32 bytes, got {}", v.len()))
    })?;
    let chain_id = schema_file.schema.chain_data().chain_id;
    let chain_name = schema_file.schema.chain_data().chain_name.clone();
    Ok(ChainData {
        chain_hash,
        chain_id,
        chain_name,
    })
}

#[cfg(all(test, feature = "schema"))]
mod tests {
    use bullet_exchange_interface::message::PublicAction;
    use bullet_exchange_interface::schema::trim;
    use serde_json::Value;

    use super::*;
    use crate::types::UserAction;

    fn trimmed_tx_local_schema_json() -> String {
        let schema = Schema::of_single_type::<SignedTransaction>().unwrap();
        let trimmed = trim(&schema, &|name, variant| match name {
            "Transaction" => variant == "V0",
            "RuntimeCall" => matches!(variant, "Exchange" | "Warp"),
            "CallMessage" => matches!(variant, "User" | "Vault" | "TransferRemote"),
            "UniquenessData" => matches!(variant, "Nonce" | "Generation" | "Window"),
            _ => true,
        });
        let mut value = serde_json::to_value(&schema).unwrap();
        let obj = value.as_object_mut().unwrap();
        obj.insert("types".to_string(), serde_json::to_value(trimmed).unwrap());
        obj.insert("root_type_indices".to_string(), serde_json::json!([0]));
        obj.insert("templates".to_string(), serde_json::json!([]));
        obj.insert("serde_metadata".to_string(), serde_json::json!([]));
        serde_json::to_string(&value).unwrap()
    }

    fn remote_schema_json(chain_hash_byte: u8) -> String {
        let schema = Schema::of_single_type::<SignedTransaction>().unwrap();
        serde_json::json!({
            "chain_hash": format!("0x{}", hex::encode([chain_hash_byte; 32])),
            "schema": schema,
        })
        .to_string()
    }

    #[test]
    fn default_schema_filter_keeps_all_call_message_groups() {
        for variant in ["User", "Vault", "Keeper", "Public", "Admin"] {
            assert!(TxContext::filter_variants("CallMessage", variant, None));
        }
    }

    #[test]
    fn selective_schema_filter_keeps_only_user_call_messages() {
        let selected = [UserActionDiscriminants::PlaceOrders];

        assert!(TxContext::filter_variants(
            "CallMessage",
            "User",
            Some(&selected)
        ));
        for variant in ["Vault", "Keeper", "Public", "Admin"] {
            assert!(!TxContext::filter_variants(
                "CallMessage",
                variant,
                Some(&selected)
            ));
        }
    }

    #[test]
    fn selective_schema_filter_keeps_only_selected_user_actions() {
        let selected = [UserActionDiscriminants::PlaceOrders];

        assert!(TxContext::filter_variants(
            "UserAction",
            "PlaceOrders",
            Some(&selected)
        ));
        assert!(!TxContext::filter_variants(
            "UserAction",
            "CancelOrders",
            Some(&selected)
        ));
    }

    #[test]
    fn selective_mode_rejects_unvalidated_call_messages() {
        let selected = [UserActionDiscriminants::PlaceOrders];
        let public_call = CallMessage::Public(PublicAction::ApplyFunding { addresses: vec![] });
        let unselected_user_call = CallMessage::User(UserAction::CancelAllOrders {
            sub_account_index: None,
        });

        assert!(!TxContext::call_message_was_validated(
            &public_call,
            Some(&selected)
        ));
        assert!(!TxContext::call_message_was_validated(
            &unselected_user_call,
            Some(&selected),
        ));
    }

    #[test]
    fn local_schema_validation_accepts_compatible_and_refreshes_chain_hash() {
        let local = trimmed_tx_local_schema_json();
        let remote_a = remote_schema_json(0x11);
        let remote_b = remote_schema_json(0x22);

        let ctx = TxContext::from_schema_json_with_local_schema(
            &remote_a,
            &local,
            Some(vec![UserActionDiscriminants::PlaceOrders]),
            None,
            None,
            None,
        )
        .expect("compatible remote schema should validate");
        let cloned = ctx.clone();
        assert_eq!(ctx.chain_hash(), [0x11; 32]);

        ctx.refresh_schema_json_with_local_schema(&remote_b, &local)
            .expect("refresh should succeed");
        assert_eq!(cloned.chain_hash(), [0x22; 32]);
    }

    #[test]
    fn local_schema_validation_rejects_modified_selected_variant() {
        let local = trimmed_tx_local_schema_json();
        let mut remote: Value = serde_json::from_str(&remote_schema_json(0x11)).unwrap();
        let types = remote["schema"]["types"].as_array_mut().unwrap();
        let user_action = types
            .iter_mut()
            .find(|ty| ty["Enum"]["type_name"] == "UserAction")
            .unwrap();
        let place_orders = user_action["Enum"]["variants"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|v| v["name"] == "PlaceOrders")
            .unwrap();
        place_orders["discriminant"] = serde_json::json!(250);

        let err = TxContext::from_schema_json_with_local_schema(
            &remote.to_string(),
            &local,
            Some(vec![UserActionDiscriminants::PlaceOrders]),
            None,
            None,
            None,
        );
        assert!(matches!(err, Err(SDKError::SchemaOutdated)));
    }

    #[test]
    fn local_schema_validation_rejects_missing_requested_user_action() {
        let local = trimmed_tx_local_schema_json();
        let mut remote: Value = serde_json::from_str(&remote_schema_json(0x11)).unwrap();
        let types = remote["schema"]["types"].as_array_mut().unwrap();
        let user_action = types
            .iter_mut()
            .find(|ty| ty["Enum"]["type_name"] == "UserAction")
            .unwrap();
        user_action["Enum"]["variants"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v["name"] != "CancelOrders");

        let err = TxContext::from_schema_json_with_local_schema(
            &remote.to_string(),
            &local,
            Some(vec![
                UserActionDiscriminants::PlaceOrders,
                UserActionDiscriminants::CancelOrders,
            ]),
            None,
            None,
            None,
        );
        assert!(matches!(err, Err(SDKError::SchemaOutdated)));
    }
}
