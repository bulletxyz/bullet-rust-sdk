use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
fn start() {
    console_error_panic_hook::set_once();
}

#[cfg(feature = "full")]
pub mod client;
pub mod errors;
#[cfg(feature = "full")]
pub mod generated;
#[cfg(feature = "full")]
pub mod keypair;
pub mod memo;
#[cfg(feature = "full")]
pub mod metadata;
#[cfg(feature = "full")]
pub mod multisig;
pub mod sub_account;
pub mod transaction_builder;
pub mod tx_context;
pub mod utils;
pub mod vault;
#[cfg(feature = "full")]
pub mod ws;

#[cfg(feature = "full")]
pub use client::*;
pub use errors::*;
#[cfg(feature = "full")]
pub use generated::*;
#[cfg(feature = "full")]
pub use keypair::*;
pub use memo::*;
#[cfg(feature = "full")]
pub use metadata::*;
#[cfg(feature = "full")]
pub use multisig::*;
pub use sub_account::*;
pub use transaction_builder::*;
pub use tx_context::*;
#[cfg(feature = "full")]
pub use utils::decimal::WasmDecimal;
pub use utils::decimal::checked_mul_decimal;
pub use vault::*;
#[cfg(feature = "full")]
pub use ws::client::*;
#[cfg(feature = "full")]
pub use ws::topics::*;
