//! Mapping for named struct types.

use std::collections::HashSet;

use super::ParamMapping;

pub fn map_struct(type_name: &str, idx: usize, wrapper_indices: &HashSet<usize>) -> ParamMapping {
    assert!(
        !type_name.starts_with("__SovVirtualWallet_"),
        "Unexpected internal struct at index {idx}: {type_name}"
    );

    if wrapper_indices.contains(&idx) {
        let js_name = format!("Js{type_name}");
        ParamMapping {
            serde_type: js_name.clone(),
            serde_attrs: Vec::new(),
            ts_type: type_name.into(),
            conversion: "{v}.into_domain()?".into(),
            is_optional: false,
            validate_js_type: Some(js_name),
        }
    } else {
        // Not expected for reachable types: JSON fallback.
        ParamMapping::json_fallback()
    }
}
