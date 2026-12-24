//! Map schema types to serde deserialization types, TypeScript types, and conversion expressions.

pub mod enums;
pub mod newtypes;
pub mod options;
pub mod primitives;
pub mod structs;
pub mod vecs;

use std::collections::HashSet;

use sov_universal_wallet::schema::Link;
use sov_universal_wallet::ty::Ty;

use super::super::{FieldInfo, Types};

/// The resolved serde/TS mapping and domain conversion expression for a field.
#[derive(Debug, Clone)]
pub struct ParamMapping {
    pub serde_type: String,
    pub serde_attrs: Vec<String>,
    pub ts_type: String,
    /// Converts the deserialized field into the domain type; `{v}` is the field expression.
    pub conversion: String,
    pub is_optional: bool,
    /// Inner `StrictJsArgs` target (`JsFoo` or `Vec<JsFoo>`) for recursive unknown-field checks.
    pub validate_js_type: Option<String>,
}

impl ParamMapping {
    pub fn simple(
        serde_type: impl Into<String>,
        ts_type: impl Into<String>,
        conversion: impl Into<String>,
    ) -> Self {
        Self {
            serde_type: serde_type.into(),
            serde_attrs: Vec::new(),
            ts_type: ts_type.into(),
            conversion: conversion.into(),
            is_optional: false,
            validate_js_type: None,
        }
    }

    pub fn json_fallback() -> Self {
        Self::simple("String", "string", "from_json(&{v})?")
    }
}

/// Returns a Vec parallel to `fields`.
pub fn map_fields(
    context_name: &str,
    fields: &[FieldInfo],
    types: &Types,
    wrapper_indices: &HashSet<usize>,
    enum_indices: &HashSet<usize>,
) -> Vec<ParamMapping> {
    fields
        .iter()
        .map(|f| map_field(context_name, f, types, wrapper_indices, enum_indices))
        .collect()
}

fn map_field(
    context_name: &str,
    field: &FieldInfo,
    types: &Types,
    wrapper_indices: &HashSet<usize>,
    enum_indices: &HashSet<usize>,
) -> ParamMapping {
    if let Some(prim) = &field.primitive {
        return primitives::map_primitive(prim);
    }

    let idx = field
        .schema_index
        .expect("field must have schema_index or primitive");
    map_by_index(context_name, idx, types, wrapper_indices, enum_indices)
}

pub fn map_by_index(
    context_name: &str,
    idx: usize,
    types: &Types,
    wrapper_indices: &HashSet<usize>,
    enum_indices: &HashSet<usize>,
) -> ParamMapping {
    if let Some(m) = newtypes::try_map_newtype(idx, types) {
        return m;
    }

    let ty = &types[idx];
    match ty {
        Ty::Option { value } => {
            let inner = map_link(context_name, value, types, wrapper_indices, enum_indices);
            options::map_option(inner)
        }

        Ty::Vec { value } => vecs::map_vec(context_name, value, types, wrapper_indices),

        Ty::Struct(s) => structs::map_struct(&s.type_name, idx, wrapper_indices),

        Ty::Enum(e) => {
            let all_unit = e.variants.iter().all(|v| v.value.is_none());
            enums::map_enum(&e.type_name, all_unit, idx, enum_indices)
        }

        Ty::Tuple(t) => {
            if t.fields.len() == 1 {
                map_link(
                    context_name,
                    &t.fields[0].value,
                    types,
                    wrapper_indices,
                    enum_indices,
                )
            } else {
                ParamMapping::json_fallback()
            }
        }

        Ty::Map { .. } | Ty::Array { .. } => ParamMapping::json_fallback(),

        _ => panic!("Unsupported schema type at index {idx}: {ty:?}"),
    }
}

/// Map a `Link` (either ByIndex or Immediate).
fn map_link(
    context_name: &str,
    link: &Link,
    types: &Types,
    wrapper_indices: &HashSet<usize>,
    enum_indices: &HashSet<usize>,
) -> ParamMapping {
    match link {
        Link::ByIndex(i) => map_by_index(context_name, *i, types, wrapper_indices, enum_indices),
        Link::Immediate(prim) => primitives::map_immediate(prim),
        _ => panic!("Unexpected link type"),
    }
}
