//! WebSocket message models re-exported from `bullet-ws-interface`.

pub use bullet_ws_interface::{
    CompletedDegenPosition, DegenPositionCompletedEventType, DegenPositionCompletedMessage,
    DegenPositionsChangedEventType, DegenPositionsChangedMessage, DegenPriceEventType,
    DegenPriceMessage, DegenResultEventType, DegenResultMessage, ListSubscriptionsMessage,
    MarketStatusEntry, MarketStatusEventType, MarketStatusMessage, MethodResult,
    OrderResultMessage, OrderResultPayload, ServerMessage, TaggedMessage, TxStatus,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{MessageType, OrderUpdateData, RequestId};

    /// Verifies `ServerMessage` deserialization with `serde_json`'s `arbitrary_precision` active.
    #[test]
    fn parses_key_server_messages_with_arbitrary_precision() {
        let cases = [
            (
                r#"{"e":"status","E":1,"status":"connected","clientId":"ws_1"}"#,
                "tagged",
                None,
            ),
            (r#"{"e":"pong","id":3,"E":1}"#, "tagged", Some(3)),
            (
                r#"{"e":"error","id":4,"E":1,"error":{"code":-1004,"msg":"bad"}}"#,
                "tagged",
                Some(4),
            ),
            (
                r#"{"e":"subscribe","id":5,"E":1,"result":"success"}"#,
                "tagged",
                Some(5),
            ),
            (
                r#"{"e":"unsubscribe","id":6,"E":1,"result":"success"}"#,
                "tagged",
                Some(6),
            ),
            (
                r#"{"e":"list_subscriptions","id":7,"E":1,"result":["BTC-USD@aggTrade"]}"#,
                "tagged",
                Some(7),
            ),
            (
                r#"{"e":"depthUpdate","E":1,"T":1,"s":"BTC-USD","U":100,"u":200,"pu":99,"b":[["50000.00","1.5"]],"a":[["50001.00","2.0"]],"mt":"s"}"#,
                "depthUpdate",
                None,
            ),
            (
                r#"{"e":"aggTrade","E":1,"s":"SOL-USD","a":1,"p":"85.65","q":"0.01","f":1,"l":1,"T":1,"m":true,"th":"0x1","ua":"","oi":0,"mk":false,"ff":false,"lq":false,"fe":"0","nf":"0","fa":"","co":0,"sd":"","ft":"","z":"0","Z":"0","rs":"0"}"#,
                "aggTrade",
                None,
            ),
            (
                r#"{"e":"bookTicker","u":1,"E":1,"T":1,"s":"ETH-USD","b":"3000.00","B":"10.5","a":"3001.00","A":"8.2","mt":"u"}"#,
                "bookTicker",
                None,
            ),
            (
                r#"{"e":"markPriceUpdate","E":1,"s":"BTC-USD","p":"50000.50","i":"50000.00","r":"0.0001","T":2,"mark_execution_timestamp_us":1,"mark_event_number":"9"}"#,
                "markPrice",
                None,
            ),
            (
                r#"{"e":"liquidation","E":1,"o":{"s":"BTC-USD","S":"SELL","o":"LIMIT","f":"IOC","p":"49000.00","ap":"49000.00","X":"FILLED","l":"1.0","T":1,"th":"0x1","ua":"0x2","oi":1,"ti":2}}"#,
                "forceOrder",
                None,
            ),
            (
                r#"{"e":"User/PlaceOrders","id":42,"E":1706745600000000,"results":{"tx_id":"0xtx","status":"processed","order_ids":[11],"client_order_ids":[22]}}"#,
                "orderResult",
                Some(42),
            ),
            (
                r#"{"e":"order.place","id":9,"E":1706745600000000,"results":{"tx_id":"0xlegacy","status":"submitted"}}"#,
                "orderResult",
                Some(9),
            ),
            (
                r#"{"id":2,"E":123,"error":{"code":-2010,"msg":"rejected"}}"#,
                "error",
                Some(2),
            ),
            (
                r#"{"e":"marketStatusUpdate","E":1,"mt":"s","m":[{"s":"BTC-USD","i":1,"st":"TRADING"}]}"#,
                "marketStatus",
                None,
            ),
            (
                r#"{"e":"degenResult","E":1,"sequence":"42","openedTimestampMicros":1,"closedTimestampMicros":2,"size":"0.01","entryPrice":"80000","exitPrice":"78353.2","realizedPnl":"-10.5","roiPercent":"-100","wager":"10.5","closeReason":"degen_liquidation"}"#,
                "degenResult",
                None,
            ),
            (
                r#"{"e":"degenPrice","E":1,"symbol":"BTC-USD","run":"123","price":"78353.2","publishTimestampMicros":1,"executionTimestampMicros":2}"#,
                "degenPrice",
                None,
            ),
            (
                r#"{"e":"degenPositionsChanged","E":1,"sequence":"41","marketId":1,"symbol":"BTC-USD","baseAssetId":2,"baseAsset":"BTC","change":"open"}"#,
                "degenPositionsChanged",
                None,
            ),
            (
                r#"{"e":"degenPositionCompleted","E":20,"sequence":"9","position":{"id":"open-tx#1","address":"account","marketId":1,"asset":"BTC","direction":"SHORT","size":"0.01","entryPrice":"80000","exitPrice":"78353.2","wager":"10","realizedPnl":"2","fee":"0.01","totalPayout":"12","bonusPaid":null,"creditMargin":null,"cashMargin":null,"creditReturn":null,"creditLoss":null,"cashPayout":null,"status":"closed","closeReason":"user_close","liquidationType":null,"openedTimestampMicros":10,"closedTimestampMicros":20,"holdTimeMicros":10,"closingTxHash":"0xclose"}}"#,
                "degenPositionCompleted",
                None,
            ),
        ];

        for (wire, expected_kind, expected_id) in cases {
            let msg: ServerMessage = serde_json::from_str(wire)
                .unwrap_or_else(|e| panic!("failed to parse {wire}: {e}"));
            let fast = ServerMessage::from_json_bytes(wire.as_bytes())
                .unwrap_or_else(|e| panic!("from_json_bytes failed for {wire}: {e}"));
            assert_eq!(fast, msg, "from_json_bytes mismatch for {wire}");
            assert_eq!(msg.as_ref(), expected_kind, "wire: {wire}");
            assert_eq!(msg.request_id(), expected_id.map(RequestId::from));
        }

        let order_update = r#"{"e":"orderTradeUpdate","E":1,"o":{"s":"SOL-USD","i":183696108,"X":"FILLED","x":"TRADE","T":1779598581565646,"th":"0x44dd","ua":"","S":"BUY","ap":"85.96","l":"0.1","L":"85.96","n":"0.00275072","N":"USDC","m":false,"isDegen":false,"t":13196983,"rp":"-0.0156","ft":"o","z":"0.1","Z":"8.596","rs":"0"}}"#;
        let ServerMessage::OrderUpdate(update) = serde_json::from_str(order_update).unwrap() else {
            panic!("expected OrderUpdate");
        };
        assert!(matches!(update.order, OrderUpdateData::TradeFill(_)));
        assert_eq!(update.order.common().order_id, 183696108);

        let place_update = r#"{"e":"orderTradeUpdate","E":1,"o":{"s":"BTC-USD","i":12,"X":"NEW","x":"NEW","T":1,"th":"0x1","S":"BUY","o":"LIMIT","f":"GTC","p":"50000.00","q":"1.0"}}"#;
        let ServerMessage::OrderUpdate(update) = serde_json::from_str(place_update).unwrap() else {
            panic!("expected PlaceOrder");
        };
        assert!(matches!(update.order, OrderUpdateData::PlaceOrder(_)));

        let cancel_update = r#"{"e":"orderTradeUpdate","E":1,"o":{"s":"BTC-USD","i":13,"X":"CANCELED","x":"CANCELED","T":1,"th":"0x2"}}"#;
        let ServerMessage::OrderUpdate(update) = serde_json::from_str(cancel_update).unwrap()
        else {
            panic!("expected Cancel");
        };
        assert!(matches!(update.order, OrderUpdateData::Cancel(_)));

        let depth = r#"{"e":"depthUpdate","E":1,"T":1,"s":"BTC-USD","U":1,"u":1,"pu":0,"b":[],"a":[],"mt":"s"}"#;
        let ServerMessage::DepthUpdate(depth) = serde_json::from_str(depth).unwrap() else {
            panic!("expected DepthUpdate");
        };
        assert_eq!(depth.msg_type, MessageType::Snapshot);
    }
}
