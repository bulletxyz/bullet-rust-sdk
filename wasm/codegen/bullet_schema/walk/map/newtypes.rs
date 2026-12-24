//! Mapping for known newtypes (named single-value `Tuple`s in the schema).

use sov_universal_wallet::schema::{Link, Primitive as SchemaPrimitive};
use sov_universal_wallet::ty::{ByteDisplay, IntegerType, Ty};

use super::super::super::Types;
use super::ParamMapping;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum NewtypeKind {
    Address,
    AssetId,
    PositiveDecimal,
    SurrogateDecimal,
    MarketId,
    UnixTimestampMicros,
    ClientOrderId,
    OrderId,
    TriggerOrderId,
    TwapId,
    TokenId,
}

/// Try to map a known newtype. Returns `None` if the type is not a known newtype.
pub fn try_map_newtype(idx: usize, types: &Types) -> Option<ParamMapping> {
    classify(idx, types).map(NewtypeKind::scalar_mapping)
}

pub fn classify(idx: usize, types: &Types) -> Option<NewtypeKind> {
    let kind = match &types[idx] {
        Ty::Tuple(tuple) if tuple.fields.len() == 1 => kind_from_name(tuple.type_name.as_deref()?)?,
        Ty::Struct(s) if s.type_name == "SurrogateDecimal" => NewtypeKind::SurrogateDecimal,
        _ => return None,
    };
    assert!(
        kind_matches_index(kind, idx, types),
        "schema index {idx} is named {kind:?}, but its shape no longer matches the conversion"
    );
    Some(kind)
}

pub fn classify_link(link: &Link, types: &Types) -> Option<NewtypeKind> {
    match link {
        Link::ByIndex(idx) => classify(*idx, types),
        _ => None,
    }
}

fn kind_from_name(name: &str) -> Option<NewtypeKind> {
    match name {
        "Address" => Some(NewtypeKind::Address),
        "AssetId" => Some(NewtypeKind::AssetId),
        "PositiveDecimal" => Some(NewtypeKind::PositiveDecimal),
        "MarketId" => Some(NewtypeKind::MarketId),
        "UnixTimestampMicros" => Some(NewtypeKind::UnixTimestampMicros),
        "ClientOrderId" => Some(NewtypeKind::ClientOrderId),
        "OrderId" => Some(NewtypeKind::OrderId),
        "TriggerOrderId" => Some(NewtypeKind::TriggerOrderId),
        "TwapId" => Some(NewtypeKind::TwapId),
        "TokenId" => Some(NewtypeKind::TokenId),
        _ => None,
    }
}

fn kind_matches_index(kind: NewtypeKind, idx: usize, types: &Types) -> bool {
    match kind {
        NewtypeKind::Address => tuple_inner(idx, types).is_some_and(matches_base58_address),
        NewtypeKind::AssetId | NewtypeKind::MarketId => {
            tuple_inner(idx, types).is_some_and(|link| matches_integer(link, IntegerType::u16))
        }
        NewtypeKind::PositiveDecimal => {
            matches!(tuple_inner(idx, types), Some(Link::ByIndex(inner_idx)) if is_surrogate_decimal(*inner_idx, types))
        }
        NewtypeKind::SurrogateDecimal => is_surrogate_decimal(idx, types),
        NewtypeKind::UnixTimestampMicros => {
            tuple_inner(idx, types).is_some_and(|link| matches_integer(link, IntegerType::i64))
        }
        NewtypeKind::ClientOrderId
        | NewtypeKind::OrderId
        | NewtypeKind::TriggerOrderId
        | NewtypeKind::TwapId => {
            tuple_inner(idx, types).is_some_and(|link| matches_integer(link, IntegerType::u64))
        }
        NewtypeKind::TokenId => {
            matches!(
                tuple_inner(idx, types),
                Some(Link::Immediate(SchemaPrimitive::String))
            )
        }
    }
}

fn tuple_inner(idx: usize, types: &Types) -> Option<&Link> {
    match &types[idx] {
        Ty::Tuple(tuple) if tuple.fields.len() == 1 => Some(&tuple.fields[0].value),
        _ => None,
    }
}

fn matches_base58_address(link: &Link) -> bool {
    matches!(
        link,
        Link::Immediate(SchemaPrimitive::ByteArray { len: 32, display })
            if matches!(display, ByteDisplay::Base58)
    )
}

fn matches_integer(link: &Link, expected: IntegerType) -> bool {
    matches!(
        link,
        Link::Immediate(SchemaPrimitive::Integer(kind, _)) if *kind == expected
    )
}

fn is_surrogate_decimal(idx: usize, types: &Types) -> bool {
    matches!(&types[idx], Ty::Struct(s) if s.type_name == "SurrogateDecimal")
}

impl NewtypeKind {
    pub fn scalar_mapping(self) -> ParamMapping {
        match self {
            NewtypeKind::Address => ParamMapping::simple("String", "string", "parse_addr(&{v})?"),
            NewtypeKind::AssetId => ParamMapping::simple("u16", "number", "AssetId({v})"),
            NewtypeKind::PositiveDecimal => {
                ParamMapping::simple("String", "string", "parse_dec(&{v})?")
            }
            NewtypeKind::SurrogateDecimal => {
                ParamMapping::simple("String", "string", "parse_surrogate_dec(&{v})?")
            }
            NewtypeKind::MarketId => ParamMapping::simple("u16", "number", "MarketId({v})"),
            NewtypeKind::UnixTimestampMicros => ParamMapping::simple(
                "i64",
                "bigint | number",
                "UnixTimestampMicros::from_micros({v})",
            ),
            NewtypeKind::ClientOrderId => {
                ParamMapping::simple("u64", "bigint | number", "ClientOrderId({v})")
            }
            NewtypeKind::OrderId => ParamMapping::simple("u64", "bigint | number", "OrderId({v})"),
            NewtypeKind::TriggerOrderId => {
                ParamMapping::simple("u64", "bigint | number", "TriggerOrderId({v})")
            }
            NewtypeKind::TwapId => ParamMapping::simple("u64", "bigint | number", "TwapId({v})"),
            NewtypeKind::TokenId => {
                ParamMapping::simple("String", "string", "parse_token_id(&{v})?")
            }
        }
    }

    pub fn vec_mapping(self) -> Option<ParamMapping> {
        let m = match self {
            NewtypeKind::Address => ParamMapping::simple(
                "Vec<String>",
                "Array<string>",
                "{v}.iter().map(|s| parse_addr(s)).collect::<Result<Vec<_>, _>>()?",
            ),
            NewtypeKind::AssetId => ParamMapping::simple(
                "Vec<u16>",
                "Array<number>",
                "{v}.into_iter().map(AssetId).collect()",
            ),
            NewtypeKind::MarketId => ParamMapping::simple(
                "Vec<u16>",
                "Array<number>",
                "{v}.into_iter().map(MarketId).collect()",
            ),
            NewtypeKind::ClientOrderId => ParamMapping::simple(
                "Vec<u64>",
                "Array<bigint | number>",
                "{v}.into_iter().map(ClientOrderId).collect()",
            ),
            NewtypeKind::OrderId => ParamMapping::simple(
                "Vec<u64>",
                "Array<bigint | number>",
                "{v}.into_iter().map(OrderId).collect()",
            ),
            NewtypeKind::TriggerOrderId => ParamMapping::simple(
                "Vec<u64>",
                "Array<bigint | number>",
                "{v}.into_iter().map(TriggerOrderId).collect()",
            ),
            NewtypeKind::TwapId => ParamMapping::simple(
                "Vec<u64>",
                "Array<bigint | number>",
                "{v}.into_iter().map(TwapId).collect()",
            ),
            NewtypeKind::PositiveDecimal
            | NewtypeKind::SurrogateDecimal
            | NewtypeKind::UnixTimestampMicros
            | NewtypeKind::TokenId => return None,
        };
        Some(m)
    }
}
