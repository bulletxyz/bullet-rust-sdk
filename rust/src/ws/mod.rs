pub mod client;
pub mod managed;
pub mod models;
pub mod topics;

pub use client::{WebsocketConfig, WebsocketHandle};
pub use managed::{
    ManagedWebsocket, ManagedWsConfig, ManagedWsError, ManagedWsReceiver, ManagedWsSender, WsEvent,
};
pub use models::{
    CompletedDegenPosition, DegenPositionCompletedEventType, DegenPositionCompletedMessage,
    DegenPositionsChangedEventType, DegenPositionsChangedMessage, DegenPriceEventType,
    DegenPriceMessage, DegenResultEventType, DegenResultMessage, MarketStatusEntry,
    MarketStatusEventType, MarketStatusMessage, OrderResultMessage, ServerMessage, TaggedMessage,
};
pub use topics::{KlineInterval, OrderbookDepth, Topic};
