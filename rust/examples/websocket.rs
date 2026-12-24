//! WebSocket subscription example.
//!
//! Connects to the trading API WebSocket and subscribes to market data.
//!
//! # Usage
//!
//! ```bash
//! # Start the trading-api server first, then:
//! just --justfile libs/bullet-rust-sdk/justfile example-ws
//!
//! # Or with a custom endpoint:
//! API_ENDPOINT=http://localhost:3000 just --justfile libs/bullet-rust-sdk/justfile example-ws
//! ```

use bullet_rust_sdk::{
    CallMessage, Client, Keypair, NewOrderArgs, OrderType, OrderbookDepth, Side, Topic,
    Transaction, UserAction,
};
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .init();

    let api_endpoint =
        std::env::var("API_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:3000".to_string());

    println!("Connecting to {api_endpoint}...");

    let client = Client::builder().network(api_endpoint).build().await?;
    let market_id = client
        .market_id("SOL-USD")
        .or_else(|| client.symbols().first().map(|s| s.market_id))
        .expect("no listed symbols");

    let mut ws = client.connect_ws().call().await?;
    println!("Connected to WebSocket");

    // Subscribe to multiple topics
    ws.subscribe(
        [
            Topic::agg_trade("BTC-USD"),
            Topic::depth("ETH-USD", OrderbookDepth::D10),
            Topic::book_ticker("SOL-USD"),
            Topic::mark_price("BTC-USD"),
        ],
        None,
    )
    .await?;
    println!("Subscribed to topics");

    // Receive messages
    println!("\nReceiving messages (Ctrl+C to stop):\n");

    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut line = String::new();

    // TODO: use ENV var or generate.
    let keypair = Keypair::generate();

    let req_id = None;
    loop {
        println!("Type bid or ask to send the corresponding place order tx");
        line.clear();
        tokio::select! {
            msg = ws.recv() => {
                match msg {
                    Ok(msg) => {
                        println!("{msg:?}\n");
                    },
                    Err(e) => {
                        eprintln!("Error: {e}");
                        break;
                    }
                }
            }
            Ok(_x) = reader.read_line(&mut line) => {
                println!("Got input");
                let side = match line.trim() {
                    "bid" => Side::Bid,
                    "ask" => Side::Ask,
                    x => {
                        println!("Got unknown input {x}");
                        continue;
                    }
                };
                let call_msg = CallMessage::User(UserAction::PlaceOrders {
                    market_id,
                    orders: vec![NewOrderArgs {
                        price: 120_u8.into(),
                        size: 1_u8.into(),
                        side,
                        order_type: OrderType::ImmediateOrCancel,
                        reduce_only: false,
                        client_order_id: None,
                        pending_tpsl_pair: None,
                    }],
                    replace: false,
                    sub_account_index: None,
                });
                let signed_tx = Transaction::builder()
                    .call_message(call_msg)
                    .max_fee(10_000_000)
                    .signer(&keypair)
                    .client(&client)
                    .build()?;
                ws.submit_tx(&signed_tx, req_id).await?;
                println!("Sent {}. Got ReqId {req_id:?}", line.trim());
            }
        }
    }

    Ok(())
}
