//! WASM wrappers for exchange metadata types.
//!
//! Mirrors `bullet_rust_sdk::SymbolInfo` so JS/TS consumers get typed
//! access to symbol lookups instead of parsing JSON strings.

use bullet_rust_sdk::SymbolInfo;
use wasm_bindgen::prelude::*;

use crate::utils::decimal::WasmDecimal;

/// Symbol information cached from the exchange.
#[wasm_bindgen(js_name = SymbolInfo)]
pub struct WasmSymbolInfo(pub(crate) SymbolInfo);

#[wasm_bindgen(js_class = SymbolInfo)]
impl WasmSymbolInfo {
    /// Trading pair symbol (e.g. `"BTC-USD"`).
    #[wasm_bindgen(getter)]
    pub fn symbol(&self) -> String {
        self.0.symbol.clone()
    }

    /// Numeric market identifier.
    #[wasm_bindgen(getter, js_name = marketId)]
    pub fn market_id(&self) -> u16 {
        self.0.market_id.0
    }

    /// Trading status (e.g. `"TRADING"`, `"HALT"`).
    #[wasm_bindgen(getter)]
    pub fn status(&self) -> String {
        self.0.status.clone()
    }

    /// Base asset (e.g. `"BTC"`).
    #[wasm_bindgen(getter, js_name = baseAsset)]
    pub fn base_asset(&self) -> String {
        self.0.base_asset.clone()
    }

    /// Quote asset (e.g. `"USD"`).
    #[wasm_bindgen(getter, js_name = quoteAsset)]
    pub fn quote_asset(&self) -> String {
        self.0.quote_asset.clone()
    }

    /// Price decimal precision.
    #[wasm_bindgen(getter, js_name = pricePrecision)]
    pub fn price_precision(&self) -> u8 {
        self.0.price_precision
    }

    /// Quantity decimal precision.
    #[wasm_bindgen(getter, js_name = quantityPrecision)]
    pub fn quantity_precision(&self) -> u8 {
        self.0.quantity_precision
    }

    /// Minimum price increment from `PRICE_FILTER` (`undefined` when absent or `0`).
    /// @returns {Decimal | undefined}
    #[wasm_bindgen(getter, js_name = tickSize)]
    pub fn tick_size(&self) -> Option<WasmDecimal> {
        self.0.tick_size.map(WasmDecimal)
    }

    /// Minimum valid order price from `PRICE_FILTER` (`undefined` when absent or unbounded/`0`).
    /// @returns {Decimal | undefined}
    #[wasm_bindgen(getter, js_name = minPrice)]
    pub fn min_price(&self) -> Option<WasmDecimal> {
        self.0.min_price.map(WasmDecimal)
    }

    /// Maximum valid order price from `PRICE_FILTER` (`undefined` when absent or unbounded/`0`).
    /// @returns {Decimal | undefined}
    #[wasm_bindgen(getter, js_name = maxPrice)]
    pub fn max_price(&self) -> Option<WasmDecimal> {
        self.0.max_price.map(WasmDecimal)
    }

    /// Minimum quantity increment from `LOT_SIZE` (`undefined` when absent or `0`).
    /// @returns {Decimal | undefined}
    #[wasm_bindgen(getter, js_name = stepSize)]
    pub fn step_size(&self) -> Option<WasmDecimal> {
        self.0.step_size.map(WasmDecimal)
    }

    /// Minimum valid order quantity from `LOT_SIZE` (`undefined` when absent or `0`).
    /// @returns {Decimal | undefined}
    #[wasm_bindgen(getter, js_name = minQty)]
    pub fn min_qty(&self) -> Option<WasmDecimal> {
        self.0.min_qty.map(WasmDecimal)
    }

    /// Maximum valid order quantity from `LOT_SIZE` (`undefined` when absent or unbounded/`0`).
    /// @returns {Decimal | undefined}
    #[wasm_bindgen(getter, js_name = maxQty)]
    pub fn max_qty(&self) -> Option<WasmDecimal> {
        self.0.max_qty.map(WasmDecimal)
    }
}
