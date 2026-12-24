//! Trading helpers that construct, sign and submit call messages.

use bullet_exchange_interface::decimals::PositiveDecimal;
use bullet_exchange_interface::message::{AmendOrderArgs, CancelOrderArgs, NewOrderArgs};
use bullet_exchange_interface::time::UnixTimestampMicros;
use bullet_exchange_interface::types::{MarketId, OrderIdKind, OrderType, Side};

use crate::generated::types::{
    Account, AccountPosition, Balance, BinanceOrder, PaginatedResponseUserTrade, SubmitTxResponse,
};
use crate::types::{CallMessage, UserAction};
use crate::{Client, SDKError, SDKResult};

/// Extension constructors for [`NewOrderArgs`].
///
/// For `reduce_only`, `client_order_id` or `pending_tpsl_pair`, construct `NewOrderArgs` directly.
pub trait NewOrderExt {
    /// Create a limit order. Defaults: `reduce_only: false`, no client order ID, no TP/SL.
    fn limit(price: PositiveDecimal, size: PositiveDecimal, side: Side) -> Self;
    /// Create a post-only (maker) order. Rejected if it would cross the book.
    fn post_only(price: PositiveDecimal, size: PositiveDecimal, side: Side) -> Self;
    /// Create an immediate-or-cancel order (market-order equivalent).
    ///
    /// Fills what it can at the given price, cancels the rest.
    fn ioc(price: PositiveDecimal, size: PositiveDecimal, side: Side) -> Self;
}

impl NewOrderExt for NewOrderArgs {
    fn limit(price: PositiveDecimal, size: PositiveDecimal, side: Side) -> Self {
        new_order(price, size, side, OrderType::Limit)
    }

    fn post_only(price: PositiveDecimal, size: PositiveDecimal, side: Side) -> Self {
        new_order(price, size, side, OrderType::PostOnly)
    }

    fn ioc(price: PositiveDecimal, size: PositiveDecimal, side: Side) -> Self {
        new_order(price, size, side, OrderType::ImmediateOrCancel)
    }
}

fn new_order(
    price: PositiveDecimal,
    size: PositiveDecimal,
    side: Side,
    order_type: OrderType,
) -> NewOrderArgs {
    NewOrderArgs {
        price,
        size,
        side,
        order_type,
        reduce_only: false,
        client_order_id: None,
        pending_tpsl_pair: None,
    }
}

impl Client {
    /// Place orders on a market. Signs and submits the transaction.
    ///
    /// # Arguments
    ///
    /// * `market_id` — Numeric market ID (resolve via `client.market_id("BTC-USD")`)
    /// * `orders` — One or more orders to place
    /// * `replace` — If `true`, cancel existing orders before placing new ones
    /// * `sub_account_index` — `None` for the main account, `Some(n)` for a sub-account
    pub async fn place_orders(
        &self,
        market_id: MarketId,
        orders: Vec<NewOrderArgs>,
        replace: bool,
        sub_account_index: Option<u8>,
    ) -> SDKResult<SubmitTxResponse> {
        let call_msg = CallMessage::User(UserAction::PlaceOrders {
            market_id,
            orders,
            replace,
            sub_account_index,
        });
        self.send_call_message(call_msg).await
    }

    /// Cancel specific orders on a market. Signs and submits the transaction.
    ///
    /// Cancel by exchange-assigned `OrderId`, client-assigned `ClientOrderId`, or both.
    pub async fn cancel_orders(
        &self,
        market_id: MarketId,
        orders: Vec<CancelOrderArgs>,
        sub_account_index: Option<u8>,
    ) -> SDKResult<SubmitTxResponse> {
        let call_msg = CallMessage::User(UserAction::CancelOrders {
            market_id,
            orders,
            sub_account_index,
        });
        self.send_call_message(call_msg).await
    }

    /// Cancel all orders on a specific market. Signs and submits the transaction.
    pub async fn cancel_market_orders(
        &self,
        market_id: MarketId,
        sub_account_index: Option<u8>,
    ) -> SDKResult<SubmitTxResponse> {
        let call_msg = CallMessage::User(UserAction::CancelMarketOrders {
            market_id,
            sub_account_index,
        });
        self.send_call_message(call_msg).await
    }

    /// Cancel all orders across all markets. Signs and submits the transaction.
    pub async fn cancel_all_orders(
        &self,
        sub_account_index: Option<u8>,
    ) -> SDKResult<SubmitTxResponse> {
        let call_msg = CallMessage::User(UserAction::CancelAllOrders { sub_account_index });
        self.send_call_message(call_msg).await
    }

    /// Get the base58 address derived from the client's keypair.
    ///
    /// Returns `Err(SDKError::MissingKeypair)` if no keypair is configured.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let address = client.address()?;
    /// println!("My address: {address}"); // e.g. "5Hq3...xyz"
    /// ```
    pub fn address(&self) -> SDKResult<String> {
        let kp = self.keypair().ok_or(SDKError::MissingKeypair)?;
        Ok(kp.address())
    }

    /// Account address used for `my_*` read helpers: returns `master_address` when configured,
    /// otherwise the signer keypair's address.
    pub fn account_address(&self) -> SDKResult<String> {
        match self.master_address() {
            Some(addr) => Ok(addr.to_owned()),
            None => self.address(),
        }
    }

    /// Resolve the account address to read for this client.
    ///
    /// Returns the configured `master_address` immediately if set. Otherwise queries
    /// `GET /api/v1/delegateOf` for the signer address, returning the parent account when the
    /// signer is a registered delegate and falling back to the signer address when the API reports
    /// it is not a delegate (`400` containing `"not a delegate"`).
    pub async fn resolve_account_address(&self) -> SDKResult<String> {
        if let Some(addr) = self.master_address() {
            return Ok(addr.to_owned());
        }
        let signer = self.address()?;
        match self.delegate_of(&signer).await {
            Ok(resp) => Ok(resp.into_inner().parent),
            Err(err) => {
                let err = SDKError::from(err);
                if err
                    .api_error()
                    .is_some_and(|e| e.status == 400 && e.message.contains("not a delegate"))
                {
                    Ok(signer)
                } else {
                    Err(err)
                }
            }
        }
    }

    /// Query open orders for the client's account (`master_address` if set, else signer address)
    /// on a symbol.
    pub async fn my_open_orders(&self, symbol: &str) -> SDKResult<Vec<BinanceOrder>> {
        let address = self.account_address()?;
        // The generated client takes `Option<symbol>` (None = all markets); keep it per-symbol.
        let resp = self.query_open_orders(&address, Some(symbol)).await?;
        Ok(resp.into_inner())
    }

    /// Query account info (positions, margins) for the client's account (`master_address` if set,
    /// else signer address).
    pub async fn my_account(&self) -> SDKResult<Account> {
        let address = self.account_address()?;
        let resp = self.account_info(&address).await?;
        Ok(resp.into_inner())
    }

    /// Query balances for the client's account (`master_address` if set, else signer address).
    pub async fn my_balances(&self) -> SDKResult<Vec<Balance>> {
        let address = self.account_address()?;
        let resp = self.account_balance(&address).await?;
        Ok(resp.into_inner())
    }

    /// Query position risk for the client's account (`master_address` if set, else signer address).
    pub async fn my_position_risk(&self, symbol: Option<&str>) -> SDKResult<Vec<AccountPosition>> {
        let address = self.account_address()?;
        let resp = self.position_risk(&address, symbol).await?;
        Ok(resp.into_inner())
    }

    /// Query recent fills for the client's account (`master_address` if set, else signer address).
    pub async fn my_user_trades(
        &self,
        symbol: Option<&str>,
        limit: Option<u64>,
    ) -> SDKResult<PaginatedResponseUserTrade> {
        let address = self.account_address()?;
        let resp = self
            .user_trades(Some(&address), None, None, limit, None, symbol)
            .await?;
        Ok(resp.into_inner())
    }

    /// Amend (cancel + replace) existing orders. Signs and submits the transaction.
    ///
    /// Each [`AmendOrderArgs`] pairs a [`CancelOrderArgs`] with a [`NewOrderArgs`],
    /// atomically replacing the cancelled order with a new one.
    pub async fn amend_orders(
        &self,
        market_id: MarketId,
        orders: Vec<AmendOrderArgs>,
        sub_account_index: Option<u8>,
    ) -> SDKResult<SubmitTxResponse> {
        let call_msg = CallMessage::User(UserAction::AmendOrders {
            market_id,
            orders,
            sub_account_index,
        });
        self.send_call_message(call_msg).await
    }

    /// Cancel orders and place new ones in a single signed transaction.
    ///
    /// `places` may be empty if `cancels` is not: the venue treats that as cancel-only, like
    /// [`Client::cancel_orders`]. Both empty is rejected. Cancels of orders that no longer rest
    /// are skipped. `expiry_timestamp` (venue clock) stops the placed orders filling after that
    /// time; they stay listed until an incoming order reaches them.
    pub async fn cancel_and_place_orders(
        &self,
        market_id: MarketId,
        cancels: Vec<OrderIdKind>,
        places: Vec<NewOrderArgs>,
        expiry_timestamp: Option<UnixTimestampMicros>,
        sub_account_index: Option<u8>,
    ) -> SDKResult<SubmitTxResponse> {
        let call_msg = CallMessage::User(UserAction::CancelAndPlaceOrders {
            market_id,
            cancels,
            places,
            expiry_timestamp,
            sub_account_index,
        });
        self.send_call_message(call_msg).await
    }
}

#[cfg(test)]
mod tests {
    use bullet_exchange_interface::schema::Schema;
    use bullet_exchange_interface::transaction::Transaction as SignedTransaction;
    use serde_json::json;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::Keypair;

    async fn mount_bootstrap(server: &MockServer) {
        let schema = Schema::of_single_type::<SignedTransaction>().unwrap();
        Mock::given(method("GET"))
            .and(path("/rollup/schema"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "chain_hash": format!("0x{}", hex::encode([0x11u8; 32])),
                "schema": schema,
            })))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/fapi/v1/exchangeInfo"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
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
            })))
            .mount(server)
            .await;
    }

    async fn build_client(
        server: &MockServer,
        keypair: Option<Keypair>,
        master_address: Option<&str>,
    ) -> Client {
        Client::builder()
            .network(server.uri())
            .maybe_keypair(keypair)
            .maybe_master_address(master_address)
            .build()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn account_address_and_resolve_account_address_handle_delegates_and_errors() {
        let kp = Keypair::from_bytes([7u8; 32]);
        let signer = kp.address();
        let master = "MasterAddr1111111111111111111111111111111";

        let server = MockServer::start().await;
        mount_bootstrap(&server).await;

        let no_kp = build_client(&server, None, None).await;
        assert!(matches!(
            no_kp.account_address(),
            Err(SDKError::MissingKeypair)
        ));

        let with_master = build_client(&server, Some(kp.clone()), Some(master)).await;
        assert_eq!(with_master.master_address(), Some(master));
        assert_eq!(with_master.account_address().unwrap(), master);
        assert_eq!(with_master.resolve_account_address().await.unwrap(), master);

        let no_master = build_client(&server, Some(kp), None).await;
        assert_eq!(no_master.master_address(), None);
        assert_eq!(no_master.account_address().unwrap(), signer);

        Mock::given(method("GET"))
            .and(path("/api/v1/delegateOf"))
            .and(query_param("address", signer.as_str()))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "parent": master,
                "name": "bot",
                "flags": 1,
                "expiresAt": null
            })))
            .mount(&server)
            .await;
        assert_eq!(no_master.resolve_account_address().await.unwrap(), master);

        let not_delegate_server = MockServer::start().await;
        mount_bootstrap(&not_delegate_server).await;
        Mock::given(method("GET"))
            .and(path("/api/v1/delegateOf"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "status": 400,
                "message": format!("{signer} is not a delegate")
            })))
            .mount(&not_delegate_server)
            .await;
        let not_delegate = build_client(
            &not_delegate_server,
            Some(Keypair::from_bytes([7u8; 32])),
            None,
        )
        .await;
        assert_eq!(
            not_delegate.resolve_account_address().await.unwrap(),
            signer
        );

        for (status, message) in [
            (400, "invalid address"),
            (401, "unauthorized"),
            (500, "internal error"),
        ] {
            let err_server = MockServer::start().await;
            mount_bootstrap(&err_server).await;
            Mock::given(method("GET"))
                .and(path("/api/v1/delegateOf"))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({
                    "status": status,
                    "message": message
                })))
                .mount(&err_server)
                .await;
            let client =
                build_client(&err_server, Some(Keypair::from_bytes([7u8; 32])), None).await;
            let err = client.resolve_account_address().await.unwrap_err();
            let api_err = err.api_error().expect("expected ApiError");
            assert_eq!(api_err.status, status);
            assert_eq!(api_err.message, message);
        }
    }

    #[tokio::test]
    async fn my_read_helpers_use_master_address() {
        let kp = Keypair::from_bytes([3u8; 32]);
        let master = "MasterAddr2222222222222222222222222222222";
        let server = MockServer::start().await;
        mount_bootstrap(&server).await;

        Mock::given(method("GET"))
            .and(path("/fapi/v1/openOrders"))
            .and(query_param("address", master))
            .and(query_param("symbol", "SOL-USD"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/fapi/v3/account"))
            .and(query_param("address", master))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "totalInitialMargin": "0",
                "totalMaintMargin": "0",
                "totalWalletBalance": "0",
                "totalUnrealizedProfit": "0",
                "totalMarginBalance": "0",
                "totalPositionInitialMargin": "0",
                "totalOpenOrderInitialMargin": "0",
                "totalCrossWalletBalance": "0",
                "totalCrossUnPnl": "0",
                "availableBalance": "0",
                "maxWithdrawAmount": "0",
                "marginDiscount": "0",
                "feeTier": 0,
                "feeDiscountBps": 0,
                "assets": [],
                "positions": []
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/fapi/v3/balance"))
            .and(query_param("address", master))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/fapi/v2/positionRisk"))
            .and(query_param("address", master))
            .and(query_param("symbol", "SOL-USD"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/fapi/v1/userTrades"))
            .and(query_param("address", master))
            .and(query_param("symbol", "SOL-USD"))
            .and(query_param("limit", "10"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [],
                "nextCursor": null
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = build_client(&server, Some(kp), Some(master)).await;
        assert!(client.my_open_orders("SOL-USD").await.unwrap().is_empty());
        assert!(client.my_account().await.unwrap().positions.is_empty());
        assert!(client.my_balances().await.unwrap().is_empty());
        assert!(
            client
                .my_position_risk(Some("SOL-USD"))
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            client
                .my_user_trades(Some("SOL-USD"), Some(10))
                .await
                .unwrap()
                .data
                .is_empty()
        );
        server.verify().await;
    }
}
