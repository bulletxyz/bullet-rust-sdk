//! Symbol metadata cached at client construction; refresh with [`Client::refresh_metadata`].

use std::collections::HashMap;

use bullet_exchange_interface::types::MarketId;
use rust_decimal::Decimal;

use crate::generated::types::{Filter, Symbol};

#[derive(Debug, Clone)]
pub(crate) struct ExchangeMetadata {
    symbols: Vec<SymbolInfo>,
    by_name: HashMap<String, usize>,
    by_id: HashMap<u16, usize>,
}

/// Symbol information cached from the exchange.
#[derive(Debug, Clone)]
pub struct SymbolInfo {
    /// Trading pair symbol (e.g. `"BTC-USD"`).
    pub symbol: String,
    /// Numeric market identifier.
    pub market_id: MarketId,
    /// Trading status (e.g. `"TRADING"`, `"HALT"`).
    pub status: String,
    /// Base asset (e.g. `"BTC"`).
    pub base_asset: String,
    /// Quote asset (e.g. `"USD"`).
    pub quote_asset: String,
    /// Price decimal precision.
    pub price_precision: u8,
    /// Quantity decimal precision.
    pub quantity_precision: u8,
    /// Minimum price increment from `PRICE_FILTER` (`None` when absent or `0`).
    pub tick_size: Option<Decimal>,
    /// Minimum valid order price from `PRICE_FILTER` (`None` when absent or unbounded/`0`).
    pub min_price: Option<Decimal>,
    /// Maximum valid order price from `PRICE_FILTER` (`None` when absent or unbounded/`0`).
    pub max_price: Option<Decimal>,
    /// Minimum quantity increment from `LOT_SIZE` (`None` when absent or `0`).
    pub step_size: Option<Decimal>,
    /// Minimum valid order quantity from `LOT_SIZE` (`None` when absent or `0`).
    pub min_qty: Option<Decimal>,
    /// Maximum valid order quantity from `LOT_SIZE` (`None` when absent or unbounded/`0`).
    pub max_qty: Option<Decimal>,
}

fn positive_bound(value: Decimal) -> Option<Decimal> {
    (value > Decimal::ZERO).then_some(value)
}

impl ExchangeMetadata {
    pub(crate) fn from_symbols(raw: &[Symbol]) -> Self {
        let symbols: Vec<SymbolInfo> = raw
            .iter()
            .map(|s| {
                let (mut tick_size, mut min_price, mut max_price) = (None, None, None);
                let (mut step_size, mut min_qty, mut max_qty) = (None, None, None);
                for filter in &s.filters {
                    match filter {
                        Filter::PriceFilter {
                            tick_size: tick,
                            min_price: min,
                            max_price: max,
                        } => {
                            tick_size = positive_bound(*tick);
                            min_price = positive_bound(*min);
                            max_price = positive_bound(*max);
                        }
                        Filter::LotSize {
                            step_size: step,
                            min_qty: min,
                            max_qty: max,
                        } => {
                            step_size = positive_bound(*step);
                            min_qty = positive_bound(*min);
                            max_qty = positive_bound(*max);
                        }
                        _ => {}
                    }
                }
                SymbolInfo {
                    symbol: s.symbol.clone(),
                    market_id: MarketId(s.market_id),
                    status: s.status.clone(),
                    base_asset: s.base_asset.clone(),
                    quote_asset: s.quote_asset.clone(),
                    price_precision: s.price_precision,
                    quantity_precision: s.quantity_precision,
                    tick_size,
                    min_price,
                    max_price,
                    step_size,
                    min_qty,
                    max_qty,
                }
            })
            .collect();

        let by_name = symbols
            .iter()
            .enumerate()
            .map(|(i, s)| (s.symbol.clone(), i))
            .collect();

        let by_id = symbols
            .iter()
            .enumerate()
            .map(|(i, s)| (s.market_id.0, i))
            .collect();

        Self {
            symbols,
            by_name,
            by_id,
        }
    }

    pub(crate) fn market_id(&self, symbol: &str) -> Option<MarketId> {
        self.by_name.get(symbol).map(|&i| self.symbols[i].market_id)
    }

    pub(crate) fn symbol_info_by_name(&self, symbol: &str) -> Option<&SymbolInfo> {
        self.by_name.get(symbol).map(|&i| &self.symbols[i])
    }

    pub(crate) fn symbol_info_by_id(&self, market_id: MarketId) -> Option<&SymbolInfo> {
        self.by_id.get(&market_id.0).map(|&i| &self.symbols[i])
    }

    pub(crate) fn symbols(&self) -> &[SymbolInfo] {
        &self.symbols
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated::types::Symbol;

    fn mock_symbols() -> Vec<Symbol> {
        vec![
            Symbol {
                symbol: "BTC-USD".into(),
                market_id: 0,
                status: "TRADING".into(),
                base_asset: "BTC".into(),
                base_asset_id: 0,
                quote_asset: "USD".into(),
                price_precision: 2,
                quantity_precision: 3,
                pair: "BTCUSD".into(),
                contract_type: "PERPETUAL".into(),
                delivery_date: 0,
                onboard_date: 0,
                margin_asset: "USD".into(),
                base_asset_precision: 8,
                quote_precision: 8,
                underlying_type: "COIN".into(),
                underlying_sub_type: vec![],
                settle_plan: 0,
                trigger_protect: Default::default(),
                filters: vec![],
                order_types: vec![],
                time_in_force: vec![],
                liquidation_fee: Default::default(),
                market_take_bound: Default::default(),
                maker_fee_bps: vec![],
                taker_fee_bps: vec![],
            },
            Symbol {
                symbol: "ETH-USD".into(),
                market_id: 1,
                status: "TRADING".into(),
                base_asset: "ETH".into(),
                base_asset_id: 1,
                quote_asset: "USD".into(),
                price_precision: 2,
                quantity_precision: 4,
                pair: "ETHUSD".into(),
                contract_type: "PERPETUAL".into(),
                delivery_date: 0,
                onboard_date: 0,
                margin_asset: "USD".into(),
                base_asset_precision: 8,
                quote_precision: 8,
                underlying_type: "COIN".into(),
                underlying_sub_type: vec![],
                settle_plan: 0,
                trigger_protect: Default::default(),
                filters: vec![],
                order_types: vec![],
                time_in_force: vec![],
                liquidation_fee: Default::default(),
                market_take_bound: Default::default(),
                maker_fee_bps: vec![],
                taker_fee_bps: vec![],
            },
        ]
    }

    #[test]
    fn market_id_lookup() {
        let meta = ExchangeMetadata::from_symbols(&mock_symbols());
        assert_eq!(meta.market_id("BTC-USD"), Some(MarketId(0)));
        assert_eq!(meta.market_id("ETH-USD"), Some(MarketId(1)));
        assert_eq!(meta.market_id("SOL-USD"), None);
    }

    #[test]
    fn symbol_info_by_name_lookup() {
        let meta = ExchangeMetadata::from_symbols(&mock_symbols());
        let info = meta.symbol_info_by_name("ETH-USD").unwrap();
        assert_eq!(info.base_asset, "ETH");
        assert_eq!(info.quantity_precision, 4);
    }

    #[test]
    fn symbol_info_by_id_lookup() {
        let meta = ExchangeMetadata::from_symbols(&mock_symbols());
        let info = meta.symbol_info_by_id(MarketId(0)).unwrap();
        assert_eq!(info.symbol, "BTC-USD");
        assert!(meta.symbol_info_by_id(MarketId(99)).is_none());
    }

    #[test]
    fn symbols_returns_all() {
        let meta = ExchangeMetadata::from_symbols(&mock_symbols());
        assert_eq!(meta.symbols().len(), 2);
    }

    #[test]
    fn empty_symbols() {
        let meta = ExchangeMetadata::from_symbols(&[]);
        assert!(meta.symbols().is_empty());
        assert_eq!(meta.market_id("BTC-USD"), None);
    }

    #[test]
    fn extracts_price_and_lot_size_filters() {
        let mut symbols = mock_symbols();
        symbols[0].filters = vec![
            Filter::PriceFilter {
                tick_size: "0.5".parse().unwrap(),
                min_price: "1".parse().unwrap(),
                max_price: "1000000".parse().unwrap(),
            },
            Filter::LotSize {
                step_size: "0.001".parse().unwrap(),
                min_qty: "0.001".parse().unwrap(),
                max_qty: "500".parse().unwrap(),
            },
        ];
        symbols[1].filters = vec![
            Filter::PriceFilter {
                tick_size: "0.01".parse().unwrap(),
                min_price: "0".parse().unwrap(),
                max_price: "0".parse().unwrap(),
            },
            Filter::LotSize {
                step_size: "0.1".parse().unwrap(),
                min_qty: "0.1".parse().unwrap(),
                max_qty: "0".parse().unwrap(),
            },
        ];
        let meta = ExchangeMetadata::from_symbols(&symbols);

        let btc = meta.symbol_info_by_name("BTC-USD").unwrap();
        assert_eq!(btc.tick_size, Some("0.5".parse().unwrap()));
        assert_eq!(btc.min_price, Some("1".parse().unwrap()));
        assert_eq!(btc.max_price, Some("1000000".parse().unwrap()));
        assert_eq!(btc.step_size, Some("0.001".parse().unwrap()));
        assert_eq!(btc.min_qty, Some("0.001".parse().unwrap()));
        assert_eq!(btc.max_qty, Some("500".parse().unwrap()));

        let eth = meta.symbol_info_by_name("ETH-USD").unwrap();
        assert_eq!(eth.tick_size, Some("0.01".parse().unwrap()));
        assert_eq!(eth.min_price, None);
        assert_eq!(eth.max_price, None);
        assert_eq!(eth.step_size, Some("0.1".parse().unwrap()));
        assert_eq!(eth.min_qty, Some("0.1".parse().unwrap()));
        assert_eq!(eth.max_qty, None);

        let absent = ExchangeMetadata::from_symbols(&mock_symbols());
        let btc = absent.symbol_info_by_name("BTC-USD").unwrap();
        assert_eq!(
            (
                btc.tick_size,
                btc.min_price,
                btc.max_price,
                btc.step_size,
                btc.min_qty,
                btc.max_qty
            ),
            (None, None, None, None, None, None)
        );
    }
}
