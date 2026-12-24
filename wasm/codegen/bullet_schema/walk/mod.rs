//! Walk the Transaction schema and map every field to a wasm-bindgen param type.

mod actions;
mod enums;
pub(crate) mod map;
mod structs;

use std::collections::{HashSet, VecDeque};

use bullet_exchange_interface::schema::Schema;
use bullet_exchange_interface::transaction::Transaction;
use sov_universal_wallet::schema::Link;

use super::{
    ActionGroup, FieldInfo, MappedField, Primitive, SchemaInfo, SchemaStruct, VariantInfo,
};

/// Build a compact pre-trimmed `Schema` JSON for the slim `pkg-tx` surface and verify it parses
/// back into `Schema` at build time so runtime validation stays strictly in Rust.
pub fn build_tx_schema_json() -> String {
    let schema = Schema::of_single_type::<Transaction>().expect("failed to build schema");
    let trimmed = bullet_exchange_interface::schema::trim(&schema, &|name, variant| match name {
        "Transaction" => variant == "V0",
        "RuntimeCall" => matches!(variant, "Exchange" | "Warp"),
        "CallMessage" => matches!(variant, "User" | "Vault" | "TransferRemote"),
        "UniquenessData" => matches!(variant, "Nonce" | "Generation" | "Window"),
        _ => true,
    });
    let mut value = serde_json::to_value(&schema).expect("failed to serialize schema");
    let obj = value.as_object_mut().expect("schema JSON must be object");
    obj.insert(
        "types".to_string(),
        serde_json::to_value(trimmed).expect("failed to serialize trimmed types"),
    );
    obj.insert("root_type_indices".to_string(), serde_json::json!([0]));
    obj.insert("templates".to_string(), serde_json::json!([]));
    obj.insert("serde_metadata".to_string(), serde_json::json!([]));
    let json = serde_json::to_string(&value).expect("failed to serialize tx schema JSON");
    serde_json::from_str::<Schema>(&json).expect("tx schema JSON must round-trip into Schema");
    json
}

/// Walk the Transaction schema, optionally restricting `action_groups` (and all reachable structs
/// and enums) to the named `CallMessage` groups.
pub fn extract_schema_info_for_groups(allowed_groups: Option<&[&str]>) -> SchemaInfo {
    let schema = Schema::of_single_type::<Transaction>().expect("failed to build schema");
    let types = schema.types();

    let raw_groups: Vec<_> = actions::extract_action_groups(types)
        .into_iter()
        .filter(|g| {
            allowed_groups.is_none_or(|allowed| allowed.contains(&g.call_message_variant.as_str()))
        })
        .collect();
    let seeds: Vec<usize> = raw_groups
        .iter()
        .flat_map(|g| &g.variants)
        .flat_map(|v| &v.fields)
        .filter_map(|f| f.schema_index)
        .collect();

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    let raw_structs = structs::discover_structs(&seeds, types, &mut visited, &mut queue);
    let enums = enums::discover_enums(&visited, types);

    // Lets the map phase choose per field between a typed wrapper (e.g. `WasmNewOrderArgs`)
    // and a JSON string fallback.
    let wrapper_indices = raw_structs.iter().map(|s| s.schema_index).collect();

    let enum_indices = enums.iter().map(|e| e.schema_index).collect();

    let action_groups = raw_groups
        .into_iter()
        .map(|g| ActionGroup {
            call_message_variant: g.call_message_variant,
            action_enum: g.action_enum,
            variants: g
                .variants
                .into_iter()
                .map(|v| {
                    let variant_name = v.variant_name;
                    let fields = resolve_fields(
                        &variant_name,
                        &v.fields,
                        types,
                        &wrapper_indices,
                        &enum_indices,
                    );
                    VariantInfo {
                        variant_name,
                        fields,
                    }
                })
                .collect(),
        })
        .collect();

    let structs = raw_structs
        .into_iter()
        .map(|s| {
            let type_name = s.type_name;
            let fields = resolve_fields(
                &type_name,
                &s.fields,
                types,
                &wrapper_indices,
                &enum_indices,
            );
            SchemaStruct {
                type_name,
                schema_index: s.schema_index,
                fields,
            }
        })
        .collect();

    SchemaInfo {
        action_groups,
        structs,
        enums,
    }
}

fn resolve_fields(
    context_name: &str,
    fields: &[FieldInfo],
    types: &super::Types,
    wrapper_indices: &HashSet<usize>,
    enum_indices: &HashSet<usize>,
) -> Vec<MappedField> {
    let mappings = map::map_fields(context_name, fields, types, wrapper_indices, enum_indices);
    fields
        .iter()
        .zip(mappings)
        .map(|(f, m)| MappedField {
            name: f.name.clone(),
            serde_type: m.serde_type,
            serde_attrs: m.serde_attrs,
            ts_type: m.ts_type,
            conversion: m.conversion,
            is_optional: m.is_optional,
            validate_js_type: m.validate_js_type,
        })
        .collect()
}

fn field_info_from_link(name: &str, link: &Link) -> FieldInfo {
    match link {
        Link::ByIndex(i) => FieldInfo {
            name: name.to_string(),
            schema_index: Some(*i),
            primitive: None,
        },
        Link::Immediate(prim) => FieldInfo {
            name: name.to_string(),
            schema_index: None,
            primitive: Some(convert_primitive(prim)),
        },
        _ => panic!("Unexpected link type for field {name}"),
    }
}

fn convert_primitive(prim: &sov_universal_wallet::schema::Primitive) -> Primitive {
    use sov_universal_wallet::schema::Primitive as P;
    use sov_universal_wallet::ty::IntegerType;
    match prim {
        P::Boolean => Primitive::Bool,
        P::ByteArray { len, .. } => Primitive::ByteArray { len: *len },
        P::ByteVec { .. } => Primitive::ByteVec,
        P::String => Primitive::String,
        P::Integer(IntegerType::u8, _) => Primitive::U8,
        P::Integer(IntegerType::u16, _) => Primitive::U16,
        P::Integer(IntegerType::u32, _) => Primitive::U32,
        P::Integer(IntegerType::u64, _) => Primitive::U64,
        P::Integer(IntegerType::i16, _) => Primitive::I16,
        P::Integer(IntegerType::i64, _) => Primitive::I64,
        P::Integer(IntegerType::u128, _) => Primitive::U128,
        other => panic!("Unsupported immediate primitive: {other:?}"),
    }
}
