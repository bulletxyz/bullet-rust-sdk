use bullet_exchange_interface::message::UserActionDiscriminants;
use bullet_exchange_interface::transaction::{Amount, Gas, PriorityFeeBips};
use bullet_rust_sdk::{Client, Network};
use wasm_bindgen::prelude::*;

use crate::errors::{WasmError, WasmResult};
use crate::generated::{
    WasmAccount, WasmAccountPosition, WasmBalance, WasmBinanceOrder,
    WasmPaginatedResponseUserTrade, WasmSubmitTxResponse,
};
use crate::keypair::WasmKeypair;
use crate::metadata::WasmSymbolInfo;
use crate::transaction_builder::{JsNewOrderArgs, parse_required_args};

/// Network names for `Client.builder().network(...)`; custom URL strings are also accepted.
#[wasm_bindgen(js_name = Network)]
pub struct WasmNetwork;

#[wasm_bindgen(js_class = Network)]
impl WasmNetwork {
    #[wasm_bindgen(getter, js_name = Mainnet)]
    pub fn mainnet() -> String {
        "mainnet".to_string()
    }

    #[wasm_bindgen(getter, js_name = Testnet)]
    pub fn testnet() -> String {
        "testnet".to_string()
    }
}

/// REST and WebSocket client. Typed REST responses expose `toJSON()`;
/// fallible calls throw `BulletSdkError`.
#[wasm_bindgen(js_name = Client)]
pub struct WasmTradingApi {
    pub(crate) inner: Client,
}

#[wasm_bindgen(js_class = Client)]
impl WasmTradingApi {
    /// Create a new client builder for configuring connection options.
    pub fn builder() -> WasmClientBuilder {
        WasmClientBuilder::new()
    }

    /// Connect to the mainnet REST endpoint and validate the remote schema.
    pub async fn mainnet() -> WasmResult<WasmTradingApi> {
        Ok(WasmTradingApi {
            inner: Client::mainnet().await?,
        })
    }

    /// Connect to a network by name or custom URL.
    ///
    /// For more options, use `Client.builder()` instead.
    pub async fn connect(network: &str) -> WasmResult<WasmTradingApi> {
        Ok(WasmTradingApi {
            inner: Client::builder()
                .network(Network::from(network))
                .build()
                .await?,
        })
    }

    /// Chain ID for the connected network.
    #[wasm_bindgen(js_name = chainId)]
    pub fn chain_id(&self) -> u64 {
        self.inner.chain_id()
    }

    /// Chain hash as bytes.
    #[wasm_bindgen(js_name = chainHash)]
    pub fn chain_hash(&self) -> Vec<u8> {
        self.inner.chain_hash().to_vec()
    }

    /// Chain name for the connected network.
    #[wasm_bindgen(js_name = chainName)]
    pub fn chain_name(&self) -> String {
        self.inner.chain_name()
    }

    /// REST API base URL.
    pub fn url(&self) -> String {
        self.inner.url().to_string()
    }

    /// WebSocket URL.
    #[wasm_bindgen(js_name = wsUrl)]
    pub fn ws_url(&self) -> String {
        self.inner.ws_url().to_string()
    }

    /// Get the default max fee for transactions.
    #[wasm_bindgen(js_name = maxFee)]
    pub fn max_fee(&self) -> u64 {
        self.inner.max_fee().0 as u64
    }

    /// Get the default max priority fee in basis points.
    #[wasm_bindgen(js_name = maxPriorityFeeBips)]
    pub fn max_priority_fee_bips(&self) -> u64 {
        self.inner.max_priority_fee_bips().0
    }

    /// Get the default gas limit for transactions (if set).
    /// Returns [ref_time, proof_size] as a two-element array.
    #[wasm_bindgen(js_name = gasLimit)]
    pub fn gas_limit(&self) -> Option<Vec<u64>> {
        self.inner.gas_limit().map(|g| g.0.to_vec())
    }

    /// Check if a default keypair is configured.
    #[wasm_bindgen(js_name = hasKeypair)]
    pub fn has_keypair(&self) -> bool {
        self.inner.keypair().is_some()
    }

    /// Current `Authorization: Bullet ...` header value for authenticated requests, if a keypair
    /// is configured.
    ///
    /// Returns a cached token that refreshes automatically before expiry.
    /// @returns {string | undefined}
    #[wasm_bindgen(js_name = authHeader)]
    pub fn auth_header(&self) -> Option<String> {
        self.inner.auth_header()
    }

    /// Resolve a symbol string to its numeric MarketId.
    /// @param {string} symbol - The trading pair (e.g. "BTC-USD").
    /// @returns {number | undefined}
    #[wasm_bindgen(js_name = marketId)]
    pub fn market_id(&self, symbol: &str) -> Option<u16> {
        self.inner.market_id(symbol).map(|m| m.0)
    }

    /// Get all available symbols as `SymbolInfo` objects.
    /// @returns {SymbolInfo[]}
    pub fn symbols(&self) -> Vec<WasmSymbolInfo> {
        self.inner
            .symbols()
            .iter()
            .cloned()
            .map(WasmSymbolInfo)
            .collect()
    }

    /// Look up symbol info by name.
    /// @param {string} symbol - The trading pair (e.g. "BTC-USD").
    /// @returns {SymbolInfo | undefined}
    #[wasm_bindgen(js_name = symbolInfo)]
    pub fn symbol_info(&self, symbol: &str) -> Option<WasmSymbolInfo> {
        self.inner
            .symbol_info_by_name(symbol)
            .cloned()
            .map(WasmSymbolInfo)
    }

    /// Look up symbol info by numeric market ID.
    /// @param {number} marketId - The numeric market ID.
    /// @returns {SymbolInfo | undefined}
    #[wasm_bindgen(js_name = symbolInfoById)]
    pub fn symbol_info_by_id(&self, market_id: u16) -> Option<WasmSymbolInfo> {
        self.inner
            .symbol_info(bullet_exchange_interface::types::MarketId(market_id))
            .cloned()
            .map(WasmSymbolInfo)
    }

    /// Get the base58 address derived from the client's keypair.
    /// @returns {string}
    pub fn address(&self) -> WasmResult<String> {
        Ok(self.inner.address()?)
    }

    /// Configured master account address, if trading via a delegate keypair.
    /// @returns {string | undefined}
    #[wasm_bindgen(js_name = masterAddress)]
    pub fn master_address(&self) -> Option<String> {
        self.inner.master_address().map(str::to_owned)
    }

    /// Account address used by `my*` read helpers (`masterAddress` if configured, else signer address).
    /// @returns {string}
    #[wasm_bindgen(js_name = accountAddress)]
    pub fn account_address(&self) -> WasmResult<String> {
        Ok(self.inner.account_address()?)
    }

    /// Resolve the account address for this client, querying `GET /api/v1/delegateOf` when no
    /// `masterAddress` is configured.
    /// @returns {Promise<string>}
    #[wasm_bindgen(js_name = resolveAccountAddress)]
    pub async fn resolve_account_address(&self) -> WasmResult<String> {
        Ok(self.inner.resolve_account_address().await?)
    }

    /// Re-fetch exchange metadata from the server.
    /// Call this in long-running bots to pick up newly listed markets.
    /// @returns {Promise<void>}
    #[wasm_bindgen(js_name = refreshMetadata)]
    pub async fn refresh_metadata(&mut self) -> WasmResult<()> {
        Ok(self.inner.refresh_metadata().await?)
    }

    /// Query open orders for the client's account (`masterAddress` if set, else signer address).
    /// @param {string} symbol - Trading pair symbol.
    /// @returns {Promise<BinanceOrder[]>}
    #[wasm_bindgen(js_name = myOpenOrders)]
    pub async fn my_open_orders(&self, symbol: &str) -> WasmResult<Vec<WasmBinanceOrder>> {
        let orders = self.inner.my_open_orders(symbol).await?;
        Ok(orders.into_iter().map(WasmBinanceOrder).collect())
    }

    /// Query account info (positions, margins) for the client's account (`masterAddress` if set,
    /// else signer address).
    /// @returns {Promise<Account>}
    #[wasm_bindgen(js_name = myAccount)]
    pub async fn my_account(&self) -> WasmResult<WasmAccount> {
        let account = self.inner.my_account().await?;
        Ok(WasmAccount(account))
    }

    /// Query balances for the client's account (`masterAddress` if set, else signer address).
    /// @returns {Promise<Balance[]>}
    #[wasm_bindgen(js_name = myBalances)]
    pub async fn my_balances(&self) -> WasmResult<Vec<WasmBalance>> {
        let balances = self.inner.my_balances().await?;
        Ok(balances.into_iter().map(WasmBalance).collect())
    }

    /// Query position risk for the client's account (`masterAddress` if set, else signer address).
    /// @param {string} [symbol] - Optional trading pair filter.
    /// @returns {Promise<AccountPosition[]>}
    #[wasm_bindgen(js_name = myPositionRisk)]
    pub async fn my_position_risk(
        &self,
        symbol: Option<String>,
    ) -> WasmResult<Vec<WasmAccountPosition>> {
        let positions = self.inner.my_position_risk(symbol.as_deref()).await?;
        Ok(positions.into_iter().map(WasmAccountPosition).collect())
    }

    /// Query recent fills for the client's account (`masterAddress` if set, else signer address).
    /// @param {string} [symbol] - Optional trading pair filter.
    /// @param {bigint} [limit] - Optional max number of trades to return.
    /// @returns {Promise<PaginatedResponseUserTrade>}
    #[wasm_bindgen(js_name = myUserTrades)]
    pub async fn my_user_trades(
        &self,
        symbol: Option<String>,
        limit: Option<u64>,
    ) -> WasmResult<WasmPaginatedResponseUserTrade> {
        let trades = self.inner.my_user_trades(symbol.as_deref(), limit).await?;
        Ok(WasmPaginatedResponseUserTrade(trades))
    }

    /// Cancel all orders on a specific market.
    /// @param {number} marketId - Numeric market ID.
    /// @param {number} [subAccountIndex] - Optional sub-account index.
    /// @returns {Promise<SubmitTxResponse>}
    #[wasm_bindgen(js_name = cancelMarketOrders)]
    pub async fn cancel_market_orders(
        &self,
        market_id: u16,
        sub_account_index: Option<u8>,
    ) -> WasmResult<WasmSubmitTxResponse> {
        let resp = self
            .inner
            .cancel_market_orders(
                bullet_exchange_interface::types::MarketId(market_id),
                sub_account_index,
            )
            .await?;
        Ok(WasmSubmitTxResponse(resp))
    }

    /// Cancel all orders across all markets.
    /// @param {number} [subAccountIndex] - Optional sub-account index.
    /// @returns {Promise<SubmitTxResponse>}
    #[wasm_bindgen(js_name = cancelAllOrders)]
    pub async fn cancel_all_orders(
        &self,
        sub_account_index: Option<u8>,
    ) -> WasmResult<WasmSubmitTxResponse> {
        let resp = self.inner.cancel_all_orders(sub_account_index).await?;
        Ok(WasmSubmitTxResponse(resp))
    }

    /// Cancel orders and place new ones in a single signed transaction.
    /// `places` may be empty when `cancels` is not, which cancels only; both empty is rejected.
    /// @param {number} marketId - Numeric market ID.
    /// @param {string} cancels - JSON array of order IDs, the same encoding `User.cancelAndPlaceOrders` takes.
    /// @param {Array<NewOrderArgs>} places - Orders to place.
    /// @param {bigint} [expiryTimestamp] - Venue-clock time in microseconds that auto-cancels the placed orders.
    /// @param {number} [subAccountIndex] - Optional sub-account index.
    /// @returns {Promise<SubmitTxResponse>}
    #[wasm_bindgen(js_name = cancelAndPlaceOrders)]
    pub async fn cancel_and_place_orders(
        &self,
        market_id: u16,
        cancels: &str,
        #[wasm_bindgen(unchecked_param_type = "Array<NewOrderArgs>")] places: JsValue,
        expiry_timestamp: Option<i64>,
        sub_account_index: Option<u8>,
    ) -> WasmResult<WasmSubmitTxResponse> {
        let cancels: Vec<bullet_exchange_interface::types::OrderIdKind> =
            serde_json::from_str(cancels).map_err(|e| e.to_string())?;
        let places: Vec<JsNewOrderArgs> = parse_required_args(places)?;
        let places = places
            .into_iter()
            .map(JsNewOrderArgs::into_domain)
            .collect::<Result<Vec<_>, _>>()
            .map_err(WasmError::validation)?;
        let resp = self
            .inner
            .cancel_and_place_orders(
                bullet_exchange_interface::types::MarketId(market_id),
                cancels,
                places,
                expiry_timestamp.map(bullet_exchange_interface::time::UnixTimestampMicros),
                sub_account_index,
            )
            .await?;
        Ok(WasmSubmitTxResponse(resp))
    }
}

/// Builder for creating a Client with custom configuration.
///
/// # Example
///
/// ```js
/// const client = await Client.builder()
///     .network(Network.Testnet)
///     .keypair(myKeypair)
///     .maxFee(10_000_000n)
///     .maxPriorityFeeBips(100n)
///     .build();
/// ```
#[wasm_bindgen(js_name = ClientBuilder)]
pub struct WasmClientBuilder {
    network: Option<String>,
    endpoint: Option<String>,
    keypair: Option<WasmKeypair>,
    master_address: Option<String>,
    max_fee: Option<u64>,
    max_priority_fee_bips: Option<u64>,
    gas_limit: Option<[u64; 2]>,
    user_actions: Option<Vec<UserActionDiscriminants>>,
}

impl WasmClientBuilder {
    fn new() -> Self {
        WasmClientBuilder {
            network: None,
            endpoint: None,
            keypair: None,
            master_address: None,
            max_fee: None,
            max_priority_fee_bips: None,
            gas_limit: None,
            user_actions: None,
        }
    }
}

#[wasm_bindgen(js_class = ClientBuilder)]
impl WasmClientBuilder {
    /// Set the network to connect to (required).
    ///
    /// Accepts a known network name (`Network.Mainnet`, `Network.Testnet`)
    /// or a custom URL string.
    /// @param {string} network - Network name or custom base URL.
    /// @returns {ClientBuilder}
    pub fn network(mut self, network: &str) -> WasmClientBuilder {
        self.network = Some(network.to_string());
        self
    }

    /// Override the REST and WebSocket endpoint URL while keeping the network's auth domain.
    ///
    /// Useful for alternate hosts on the same network (e.g. `https://tradingapi-algo.bullet.xyz`
    /// with `Network.Mainnet`).
    /// @param {string} endpoint - Base HTTP or HTTPS URL of the Trading API endpoint.
    /// @returns {ClientBuilder}
    pub fn endpoint(mut self, endpoint: &str) -> WasmClientBuilder {
        self.endpoint = Some(endpoint.to_string());
        self
    }

    /// Set the default keypair for signing transactions.
    pub fn keypair(mut self, keypair: WasmKeypair) -> WasmClientBuilder {
        self.keypair = Some(keypair);
        self
    }

    /// Set the master account address used by `accountAddress()` and `my*` read helpers when
    /// trading with a delegate keypair.
    /// @param {string} address - Base58 master account address.
    /// @returns {ClientBuilder}
    #[wasm_bindgen(js_name = masterAddress)]
    pub fn master_address(mut self, address: &str) -> WasmClientBuilder {
        self.master_address = Some(address.to_string());
        self
    }

    /// Set the default maximum fee (in base units) for transactions.
    #[wasm_bindgen(js_name = maxFee)]
    pub fn max_fee(mut self, fee: u64) -> WasmClientBuilder {
        self.max_fee = Some(fee);
        self
    }

    /// Set the default priority fee in basis points.
    #[wasm_bindgen(js_name = maxPriorityFeeBips)]
    pub fn max_priority_fee_bips(mut self, bips: u64) -> WasmClientBuilder {
        self.max_priority_fee_bips = Some(bips);
        self
    }

    /// Set the default gas limit for transactions.
    /// Takes [ref_time, proof_size] as parameters.
    #[wasm_bindgen(js_name = gasLimit)]
    pub fn gas_limit(mut self, ref_time: u64, proof_size: u64) -> WasmClientBuilder {
        self.gas_limit = Some([ref_time, proof_size]);
        self
    }

    /// Restrict schema validation to specific `UserAction` variants.
    ///
    /// Pass an array of action name strings (e.g. `["PlaceOrders", "CancelOrders"]`).
    /// By default, every exchange `CallMessage` group is checked against the remote
    /// schema. When set, validation is intentionally pruned to these user actions.
    ///
    /// **Warning:** Non-`User` call messages and unlisted `UserAction` variants are
    /// rejected before signing because their schema branches were not validated.
    #[wasm_bindgen(js_name = userActions)]
    pub fn user_actions(mut self, actions: Vec<String>) -> Result<WasmClientBuilder, JsError> {
        let parsed: Result<Vec<UserActionDiscriminants>, _> = actions
            .iter()
            .map(|s| {
                UserActionDiscriminants::try_from(s.as_str())
                    .map_err(|_| JsError::new(&format!("unknown UserAction variant: {s}")))
            })
            .collect();
        self.user_actions = Some(parsed?);
        Ok(self)
    }

    /// Build the client and connect to the API.
    pub async fn build(self) -> WasmResult<WasmTradingApi> {
        let network: Network = self.network.ok_or("network is required")?.as_str().into();

        let keypair = self.keypair.map(|k| k.inner);
        let max_fee = self.max_fee.map(|f| Amount(f as u128));
        let max_priority_fee_bips = self.max_priority_fee_bips.map(PriorityFeeBips);
        let gas_limit = self.gas_limit.map(Gas);

        let inner = Client::builder()
            .network(network)
            .maybe_endpoint(self.endpoint)
            .maybe_keypair(keypair)
            .maybe_master_address(self.master_address)
            .maybe_max_fee(max_fee)
            .maybe_max_priority_fee_bips(max_priority_fee_bips)
            .maybe_gas_limit(gas_limit)
            .maybe_user_actions(self.user_actions)
            .build()
            .await?;

        Ok(WasmTradingApi { inner })
    }
}
