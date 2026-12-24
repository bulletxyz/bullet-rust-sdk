//! Mapping for enum types.

use std::collections::HashSet;

use super::ParamMapping;

pub fn map_enum(
    type_name: &str,
    all_unit: bool,
    idx: usize,
    enum_indices: &HashSet<usize>,
) -> ParamMapping {
    if type_name == "DegenAction" {
        // DegenAction uses a handwritten discriminated union enum; other data-carrying enums use JSON.
        ParamMapping::simple("JsDegenAction", "DegenAction", "{v}.into_domain()?")
    } else if type_name == "BalanceBucket" {
        ParamMapping {
            serde_type: "JsBalanceBucket".into(),
            serde_attrs: Vec::new(),
            ts_type: "BalanceBucket".into(),
            conversion: "{v}.into_domain()?".into(),
            is_optional: false,
            validate_js_type: Some("JsBalanceBucket".into()),
        }
    } else if all_unit && enum_indices.contains(&idx) {
        ParamMapping::simple(format!("Js{type_name}"), type_name, "{v}.into_domain()")
    } else if all_unit {
        // Not expected for reachable types: accept a string like "Bid", quoted for serde.
        ParamMapping::simple("String", "string", r#"from_json(&format!("\"{}\"", {v}))?"#)
    } else {
        ParamMapping::json_fallback()
    }
}
