use std::ops::Deref;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use bon::bon;
use bullet_exchange_interface::message::UserActionDiscriminants;
use bullet_exchange_interface::transaction::{Amount, Gas, PriorityFeeBips};
use bullet_exchange_interface::types::MarketId;
use url::Url;

use crate::auth::{AuthTokenCache, RestAuth};
use crate::generated::Client as GeneratedClient;
use crate::metadata::{ExchangeMetadata, SymbolInfo};
use crate::tx_context::TxContext;
use crate::{Keypair, SDKError, SDKResult};

/// The main trading API client for REST operations.
///
/// Provides methods for building, signing, and submitting transactions,
/// as well as access to all generated API methods via `Deref`.
///
/// # Example
///
/// ```ignore
/// use bullet_rust_sdk::{Network, Client};
///
/// // Connect to REST API
/// let api = Client::mainnet().await?;
///
/// // Query via REST
/// let info = api.exchange_info().await?;
/// ```
pub struct Client {
    rest_url: String,
    ws_url: String,
    generated_client: GeneratedClient,
    pub(crate) ws_client: reqwest::Client,
    pub(crate) auth: Option<AuthTokenCache>,
    tx_context: TxContext,
    keypair: Option<Keypair>,
    master_address: Option<String>,
    // Exchange metadata (symbol lookups)
    metadata: ExchangeMetadata,
}

/// Known network environments.
///
/// Pass to the Client builder, or provide a custom URL.
///
/// # Example
///
/// ```ignore
/// use bullet_rust_sdk::{Client, Network};
///
/// // Known network
/// let client = Client::builder().network(Network::Testnet).build().await?;
///
/// // Custom URL (auto-converts via From<&str>)
/// let client = Client::builder().network("https://custom.example.com").build().await?;
/// ```
#[derive(Debug, Clone)]
pub enum Network {
    Mainnet,
    Testnet,
    Custom(String),
}

impl Network {
    /// Get the REST API URL for this network.
    #[must_use]
    pub fn url(&self) -> &str {
        match self {
            Network::Mainnet => "https://tradingapi.bullet.xyz",
            Network::Testnet => "https://tradingapi.testnet.bullet.xyz",
            Network::Custom(url) => url,
        }
    }

    /// Auth network name used to bind self-signed `Authorization: Bullet` tokens.
    #[must_use]
    pub fn auth_network(&self) -> &str {
        match self {
            Network::Mainnet => "mainnet",
            Network::Testnet => "testnet",
            Network::Custom(url) => match Url::parse(url).ok().and_then(|u| {
                u.host_str()
                    .map(|h| h.to_ascii_lowercase().contains("testnet"))
            }) {
                Some(true) => "testnet",
                _ => "mainnet",
            },
        }
    }
}

impl From<&str> for Network {
    fn from(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "mainnet" => Network::Mainnet,
            "testnet" => Network::Testnet,
            _ => Network::Custom(s.to_string()),
        }
    }
}

impl From<String> for Network {
    fn from(s: String) -> Self {
        Network::from(s.as_str())
    }
}

#[bon]
impl Client {
    /// Create a new Client connected to a network.
    #[builder]
    pub async fn new(
        #[builder(into)] network: Network,
        /// Override the REST/WebSocket endpoint URL while keeping `network`'s auth domain
        /// (e.g. `https://tradingapi-algo.bullet.xyz` with `Network::Mainnet`).
        #[builder(into)]
        endpoint: Option<String>,
        /// Custom reqwest client for REST requests.
        ///
        /// When a `keypair` is configured, the SDK's managed `Authorization: Bullet ...` header
        /// takes precedence over any `Authorization` header in this client's `default_headers`.
        ///
        /// Note: WebSocket uses a separate HTTP/1.1 client that doesn't inherit this one's settings
        /// (proxy, TLS roots); reqwest can't reconfigure an existing client.
        reqwest_client: Option<reqwest::Client>,
        max_priority_fee_bips: Option<PriorityFeeBips>,
        max_fee: Option<Amount>,
        gas_limit: Option<Gas>,
        keypair: Option<Keypair>,
        /// Master account address used by `account_address()` and `my_*` read helpers when
        /// trading with a delegate keypair.
        #[builder(into)]
        master_address: Option<String>,
        /// Restrict schema validation to specific `UserAction` variants.
        ///
        /// By default every exchange `CallMessage` branch is validated against the remote schema
        /// (`SDKError::SchemaOutdated` on incompatibility). Setting this prunes validation to the
        /// listed `UserAction` variants; non-`User` messages and unlisted actions are then rejected
        /// before signing.
        user_actions: Option<Vec<UserActionDiscriminants>>,
    ) -> SDKResult<Self> {
        let raw_url = endpoint.as_deref().unwrap_or_else(|| network.url());
        let (rest_url, ws_url) = derive_urls(raw_url)?;
        let http_client = match reqwest_client {
            Some(client) => client,
            None => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    reqwest::Client::builder()
                        .connect_timeout(Duration::from_secs(10))
                        .timeout(Duration::from_secs(30))
                        .build()?
                }
                #[cfg(target_arch = "wasm32")]
                {
                    reqwest::Client::new()
                }
            }
        };
        let auth = keypair
            .as_ref()
            .map(|kp| AuthTokenCache::new(kp.clone(), network.auth_network()));
        let generated_client = GeneratedClient::new_with_client(
            &rest_url,
            http_client.clone(),
            RestAuth::new(auth.clone()),
        );

        // WebSocket requires HTTP/1.1 (HTTP/2 does not support the Upgrade mechanism).
        #[cfg(not(target_arch = "wasm32"))]
        let ws_client = reqwest::Client::builder()
            .http1_only()
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        #[cfg(target_arch = "wasm32")]
        let ws_client = reqwest::Client::new();

        let schema_json = Self::fetch_schema_json(&generated_client).await?;
        let tx_context = TxContext::from_schema_json(
            &schema_json,
            user_actions,
            max_fee,
            max_priority_fee_bips,
            gas_limit,
        )?;

        let exchange_info = generated_client.exchange_info().await?;
        let metadata = ExchangeMetadata::from_symbols(&exchange_info.into_inner().symbols);

        Ok(Self {
            rest_url,
            ws_url,
            generated_client,
            ws_client,
            auth,
            tx_context,
            keypair,
            master_address,
            metadata,
        })
    }

    async fn fetch_schema_json(generated_client: &GeneratedClient) -> SDKResult<String> {
        let schema_obj = generated_client.schema().await?;
        serde_json::to_string(&schema_obj.into_inner()).map_err(|e| {
            SDKError::InvalidSchemaResponse(format!("failed to serialize schema: {e}"))
        })
    }

    pub async fn update_schema(&self) -> SDKResult<()> {
        let schema_json = Self::fetch_schema_json(self.client()).await?;
        self.tx_context.refresh_schema_json(&schema_json)
    }

    /// Connect to the mainnet environment.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use bullet_rust_sdk::Client;
    ///
    /// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
    /// let api = Client::mainnet().await?;
    /// let info = api.exchange_info().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn mainnet() -> SDKResult<Self> {
        Self::builder().network(Network::Mainnet).build().await
    }

    /// Get a reference to the underlying generated client.
    ///
    /// Prefer using `Deref` (calling methods directly on `Client`)
    /// instead of this method.
    #[must_use]
    pub fn client(&self) -> &GeneratedClient {
        &self.generated_client
    }

    /// Get the offline transaction-building context derived from `/rollup/schema`.
    #[must_use]
    pub fn tx_context(&self) -> &TxContext {
        &self.tx_context
    }

    /// Get the chain ID for this network.
    #[must_use]
    pub fn chain_id(&self) -> u64 {
        self.tx_context.chain_id()
    }

    /// Get the current chain hash.
    #[must_use]
    pub fn chain_hash(&self) -> [u8; 32] {
        self.tx_context.chain_hash()
    }

    /// Get the chain name for this network.
    #[must_use]
    pub fn chain_name(&self) -> String {
        self.tx_context.chain_name()
    }

    #[must_use]
    pub fn user_actions(&self) -> &Option<Vec<UserActionDiscriminants>> {
        self.tx_context.user_actions()
    }

    /// The REST API URL.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.rest_url
    }
    /// The websocket URL.
    #[must_use]
    pub fn ws_url(&self) -> &str {
        &self.ws_url
    }

    /// Get the default keypair for signing transactions.
    #[must_use]
    pub fn keypair(&self) -> Option<&Keypair> {
        self.keypair.as_ref()
    }

    /// Configured master account address, if trading via a delegate keypair.
    #[must_use]
    pub fn master_address(&self) -> Option<&str> {
        self.master_address.as_deref()
    }

    /// Current cached `Authorization: Bullet ...` header value, refreshing before expiry.
    #[must_use]
    pub fn auth_header(&self) -> Option<String> {
        self.auth.as_ref().map(AuthTokenCache::header)
    }

    /// Get the default max fee for transactions.
    #[must_use]
    pub fn max_fee(&self) -> Amount {
        self.tx_context.max_fee()
    }

    /// Get the default max priority fee in basis points.
    #[must_use]
    pub fn max_priority_fee_bips(&self) -> PriorityFeeBips {
        self.tx_context.max_priority_fee_bips()
    }

    /// Get the default gas limit for transactions.
    #[must_use]
    pub fn gas_limit(&self) -> Option<Gas> {
        self.tx_context.gas_limit()
    }

    /// Resolve a symbol string to its [`MarketId`].
    ///
    /// Returns `None` if the symbol is not found in the cached metadata.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let market_id = client.market_id("BTC-USD").expect("unknown symbol");
    /// client.place_orders(market_id, orders, false, None).await?;
    /// ```
    #[must_use]
    pub fn market_id(&self, symbol: &str) -> Option<MarketId> {
        self.metadata.market_id(symbol)
    }

    /// Get all available symbols and their metadata.
    #[must_use]
    pub fn symbols(&self) -> &[SymbolInfo] {
        self.metadata.symbols()
    }

    /// Look up symbol info by [`MarketId`].
    #[must_use]
    pub fn symbol_info(&self, market_id: MarketId) -> Option<&SymbolInfo> {
        self.metadata.symbol_info_by_id(market_id)
    }

    /// Look up symbol info by name.
    #[must_use]
    pub fn symbol_info_by_name(&self, symbol: &str) -> Option<&SymbolInfo> {
        self.metadata.symbol_info_by_name(symbol)
    }

    /// Re-fetch exchange metadata from the server.
    ///
    /// Call this in long-running bots to pick up newly listed markets.
    pub async fn refresh_metadata(&mut self) -> SDKResult<()> {
        let info = self.generated_client.exchange_info().await?;
        self.metadata = ExchangeMetadata::from_symbols(&info.into_inner().symbols);
        Ok(())
    }
}

/// Implement Deref to allow calling generated client methods directly.
///
/// ```ignore
/// let api = Client::new(url, None).await?;
/// let info = api.exchange_info().await?;
/// ```
impl Deref for Client {
    type Target = GeneratedClient;

    fn deref(&self) -> &Self::Target {
        self.client()
    }
}

fn derive_urls(raw_url: &str) -> SDKResult<(String, String)> {
    let url = raw_url.trim_end_matches('/');
    let parsed = Url::parse(url).map_err(|_| SDKError::InvalidNetworkUrl)?;
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(SDKError::InvalidNetworkUrl);
    }
    let base_path = parsed.path().trim_end_matches('/');
    let ws_scheme = match parsed.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err(SDKError::InvalidNetworkUrl),
    };
    Ok((
        url.to_string(),
        format!("{ws_scheme}://{}{base_path}/ws", parsed.authority()),
    ))
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use bullet_exchange_interface::schema::Schema;
    use bullet_exchange_interface::transaction::Transaction as SignedTransaction;
    use ed25519_dalek::{Signature, VerifyingKey};
    use reqwest::header::AUTHORIZATION;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::codegen::types::DegenConfigResponse;

    #[test]
    fn degen_config_preserves_oracle_run_precision() {
        let value = serde_json::json!({
            "closeFeeBps": "0.4",
            "runDelayRuns": "18446744073709551615",
            "entryExpiryRuns": "60",
            "timeoutRuns": "300",
            "winBonusBps": 250,
            "maxMargin": "50",
            "minMargin": "1",
            "maxLeverage": 1000,
            "maxQueueLen": 100,
            "maxActionsPerRun": 32,
            "flowWindowRuns": "300",
            "maxFlow": "500",
            "minFlow": "50",
            "flowLossThreshold": "150",
            "flowRecoveryBps": 1000,
            "markets": [{
                "marketId": 1, "symbol": "BTC-USD", "status": "close_only",
                "maxMargin": "50", "price": "78353.2", "run": "18446744073709551615",
                "publishTimestampMicros": 1794390000000000_i64,
                "bonusPool": "2.5", "flowCap": "500", "flowFilled": "10",
                "remainingFlow": "490", "flowWindowStartRun": "18446744073709551315",
                "flowWindowEndRun": "18446744073709551615", "flowWindowRunsRemaining": "0",
                "queueLen": 0, "pendingOpens": 0, "pendingCloses": 0, "pendingDeposits": 0,
                "openPositions": 0, "availableOpenSlots": 100, "vaultLocked": "0",
                "freeVaultCapacity": "45"
            }],
            "asOf": 1794390000000000_i64
        });
        let config: DegenConfigResponse = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(config).unwrap(), value);
    }

    #[test]
    fn network_from_resolves_named_networks_and_custom_urls() {
        assert!(matches!(Network::from("mainnet"), Network::Mainnet));
        assert!(matches!(Network::from("testnet"), Network::Testnet));
        assert!(matches!(
            Network::from("https://custom.example.com"),
            Network::Custom(_)
        ));
    }

    #[test]
    fn derive_urls_preserves_base_path_and_rejects_invalid_inputs() {
        for (input, expected) in [
            (
                "https://tradingapi-algo.bullet.xyz",
                Some((
                    "https://tradingapi-algo.bullet.xyz",
                    "wss://tradingapi-algo.bullet.xyz/ws",
                )),
            ),
            (
                "https://proxy.example.com/bullet/",
                Some((
                    "https://proxy.example.com/bullet",
                    "wss://proxy.example.com/bullet/ws",
                )),
            ),
            (
                "http://127.0.0.1:8080/api/v1",
                Some((
                    "http://127.0.0.1:8080/api/v1",
                    "ws://127.0.0.1:8080/api/v1/ws",
                )),
            ),
            ("https://proxy.example.com/bullet?x=1", None),
            ("https://proxy.example.com/bullet#frag", None),
            ("ftp://proxy.example.com", None),
        ] {
            let result = derive_urls(input);
            match expected {
                Some((rest, ws)) => {
                    let (actual_rest, actual_ws) = result.expect(input);
                    assert_eq!((actual_rest.as_str(), actual_ws.as_str()), (rest, ws));
                }
                None => assert!(
                    matches!(result, Err(SDKError::InvalidNetworkUrl)),
                    "{input}"
                ),
            }
        }
    }

    #[test]
    fn network_auth_network_binds_named_and_custom_hosts() {
        for (network, expected) in [
            (Network::Mainnet, "mainnet"),
            (Network::Testnet, "testnet"),
            (
                Network::Custom("https://tradingapi.TESTNET.bullet.xyz".into()),
                "testnet",
            ),
            (
                Network::Custom("https://tradingapi-algo.bullet.xyz".into()),
                "mainnet",
            ),
            (
                Network::Custom("https://example.com/testnet".into()),
                "mainnet",
            ),
            (Network::Custom("http://127.0.0.1:8080".into()), "mainnet"),
        ] {
            assert_eq!(network.auth_network(), expected, "{network:?}");
        }
    }

    #[tokio::test]
    async fn client_endpoint_override_and_auto_auth_headers() {
        let schema = Schema::of_single_type::<SignedTransaction>().unwrap();
        let schema_body = serde_json::json!({
            "chain_hash": format!("0x{}", hex::encode([0x11u8; 32])),
            "schema": schema,
        });
        let exchange_info_body = serde_json::json!({
            "rateLimits": [],
            "assets": [],
            "symbols": [],
            "globalConfig": {
                "maxOrdersPerUser": 100,
                "maxTriggerOrdersPerUser": 20,
                "maxTriggerOrdersToExecutePerMsg": 10,
                "minNotionalTwapValue": "10",
                "minNotionalTwapValuePerOrder": "1",
                "twapExecutionIntervalSeconds": 5
            },
            "globalVaultConfig": {
                "leaderMinimumHoldingPercentage": 5,
                "creationFeeUsdc": "0",
                "minDepositValue": "1"
            }
        });

        for (network, expected_auth_network) in
            [(Network::Mainnet, "mainnet"), (Network::Testnet, "testnet")]
        {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/rollup/schema"))
                .respond_with(ResponseTemplate::new(200).set_body_json(&schema_body))
                .expect(1)
                .mount(&server)
                .await;
            Mock::given(method("GET"))
                .and(path("/fapi/v1/exchangeInfo"))
                .respond_with(ResponseTemplate::new(200).set_body_json(&exchange_info_body))
                .expect(2)
                .mount(&server)
                .await;

            let kp = Keypair::from_bytes([9u8; 32]);
            let client = Client::builder()
                .network(network)
                .endpoint(format!("{}/", server.uri()))
                .keypair(kp.clone())
                .build()
                .await
                .unwrap();
            assert_eq!(client.url(), server.uri());

            client.exchange_info().await.unwrap();

            let requests = server.received_requests().await.unwrap();
            assert_eq!(requests.len(), 3);
            let expected_header = client.auth_header().unwrap();
            for req in &requests {
                let auth = req
                    .headers
                    .get(AUTHORIZATION)
                    .expect("missing Authorization header")
                    .to_str()
                    .unwrap();
                assert_eq!(auth, expected_header, "path={}", req.url.path());
            }

            let token = expected_header.strip_prefix("Bullet ").unwrap();
            let mut parts = token.split('.');
            assert_eq!(parts.next().unwrap(), kp.address());
            let exp: i64 = parts.next().unwrap().parse().unwrap();
            let sig_bytes = URL_SAFE_NO_PAD.decode(parts.next().unwrap()).unwrap();
            assert!(parts.next().is_none());

            let vk = VerifyingKey::from_bytes(&kp.public_key_bytes()).unwrap();
            let sig = Signature::from_slice(&sig_bytes).unwrap();
            vk.verify_strict(
                format!("bullet-auth:v1:{expected_auth_network}:{exp}").as_bytes(),
                &sig,
            )
            .unwrap();
            server.verify().await;
        }
    }
}
