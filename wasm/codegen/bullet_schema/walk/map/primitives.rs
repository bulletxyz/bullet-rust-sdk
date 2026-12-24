//! Mapping for immediate primitive types (bool, u8, u16, etc.).

use super::super::super::Primitive;
use super::ParamMapping;

/// Map an immediate primitive to its serde/TS type and conversion.
pub fn map_primitive(prim: &Primitive) -> ParamMapping {
    match prim {
        Primitive::Bool => ParamMapping::simple("bool", "boolean", "{v}"),
        Primitive::ByteArray { len } => bytes_mapping(byte_array_conversion(*len)),
        Primitive::ByteVec => bytes_mapping("{v}.0"),
        Primitive::U8 => ParamMapping::simple("u8", "number", "{v}"),
        Primitive::U16 => ParamMapping::simple("u16", "number", "{v}"),
        Primitive::U32 => ParamMapping::simple("u32", "number", "{v}"),
        Primitive::U64 => ParamMapping::simple("u64", "bigint | number", "{v}"),
        Primitive::I16 => ParamMapping::simple("i16", "number", "{v}"),
        Primitive::I64 => ParamMapping::simple("i64", "bigint | number", "{v}"),
        Primitive::U128 => u128_mapping(),
        Primitive::String => ParamMapping::simple("String", "string", "{v}.into()"),
    }
}

/// Map an immediate primitive from the raw schema `Primitive` type.
pub fn map_immediate(prim: &sov_universal_wallet::schema::Primitive) -> ParamMapping {
    use sov_universal_wallet::schema::Primitive as P;
    use sov_universal_wallet::ty::IntegerType;

    match prim {
        P::Boolean => ParamMapping::simple("bool", "boolean", "{v}"),
        P::ByteArray { len, .. } => bytes_mapping(byte_array_conversion(*len)),
        P::ByteVec { .. } => bytes_mapping("{v}.0"),
        P::String => ParamMapping::simple("String", "string", "{v}.into()"),
        P::Integer(IntegerType::u8, _) => ParamMapping::simple("u8", "number", "{v}"),
        P::Integer(IntegerType::u16, _) => ParamMapping::simple("u16", "number", "{v}"),
        P::Integer(IntegerType::u32, _) => ParamMapping::simple("u32", "number", "{v}"),
        P::Integer(IntegerType::u64, _) => ParamMapping::simple("u64", "bigint | number", "{v}"),
        P::Integer(IntegerType::i16, _) => ParamMapping::simple("i16", "number", "{v}"),
        P::Integer(IntegerType::i64, _) => ParamMapping::simple("i64", "bigint | number", "{v}"),
        P::Integer(IntegerType::u128, _) => u128_mapping(),
        other => panic!("Unsupported immediate primitive: {other:?}"),
    }
}

fn bytes_mapping(conversion: impl Into<String>) -> ParamMapping {
    ParamMapping {
        serde_type: "JsBytes".into(),
        serde_attrs: Vec::new(),
        ts_type: "Uint8Array".into(),
        conversion: conversion.into(),
        is_optional: false,
        validate_js_type: None,
    }
}

fn u128_mapping() -> ParamMapping {
    ParamMapping::simple("JsU128", "bigint | number | string", "{v}.0")
}

fn byte_array_conversion(len: usize) -> String {
    format!(
        "{{v}}.0.try_into().map_err(|v: Vec<u8>| format!(\"expected {len}-byte array, got {{}}\", v.len()))?"
    )
}
