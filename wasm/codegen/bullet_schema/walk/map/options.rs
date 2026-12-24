//! Mapping for Option<T>. Prepends `#[serde(default)]` and lifts fallible conversions with
//! `.map(...).transpose()?`.

use super::ParamMapping;

/// Wrap an inner mapping as Option<T>.
pub fn map_option(inner: ParamMapping) -> ParamMapping {
    let serde_type = format!("Option<{}>", inner.serde_type);
    let mut serde_attrs = Vec::with_capacity(inner.serde_attrs.len().saturating_add(1));
    serde_attrs.push("#[serde(default)]".into());
    serde_attrs.extend(inner.serde_attrs.iter().cloned());

    let conversion = build_option_conversion(&inner);

    ParamMapping {
        serde_type,
        serde_attrs,
        ts_type: inner.ts_type,
        conversion,
        is_optional: true,
        validate_js_type: inner.validate_js_type,
    }
}

fn build_option_conversion(inner: &ParamMapping) -> String {
    if inner.serde_type == "String" {
        return build_str_option_conversion(inner);
    }
    if inner.conversion == "{v}" {
        return "{v}".into();
    }

    let inner_expr = inner.conversion.replace("{v}", "v");
    if inner.conversion.starts_with("{ ") || inner.conversion.matches('?').count() > 1 {
        format!("{{v}}.map(|v| -> Result<_, String> {{ Ok({inner_expr}) }}).transpose()?")
    } else if let Some(expr_no_q) = inner_expr.strip_suffix('?') {
        format!("{{v}}.map(|v| {expr_no_q}).transpose()?")
    } else if let Some(converter) = simple_callable(&inner.conversion) {
        // e.g. "ClientOrderId({v})" → "{v}.map(ClientOrderId)"
        // e.g. "UnixTimestampMicros::from_micros({v})" →
        // "{v}.map(UnixTimestampMicros::from_micros)"
        format!("{{v}}.map({converter})")
    } else {
        format!("{{v}}.map(|v| {inner_expr})")
    }
}

/// Extract simple callable conversions like `TypeName({v})` or `Type::function({v})`.
fn simple_callable(conversion: &str) -> Option<&str> {
    let path = conversion.strip_suffix("({v})")?;
    if path.split("::").all(is_rust_ident) {
        Some(path)
    } else {
        None
    }
}

fn is_rust_ident(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn build_str_option_conversion(inner: &ParamMapping) -> String {
    if inner.conversion == "{v}.into()" {
        "{v}.map(Into::into)".into()
    } else if inner.conversion == "parse_addr(&{v})?" {
        "{v}.as_deref().map(parse_addr).transpose()?".into()
    } else if inner.conversion == "parse_dec(&{v})?" {
        "{v}.as_deref().map(parse_dec).transpose()?".into()
    } else if inner.conversion == "parse_surrogate_dec(&{v})?" {
        "{v}.as_deref().map(parse_surrogate_dec).transpose()?".into()
    } else if inner.conversion == "parse_token_id(&{v})?" {
        "{v}.as_deref().map(parse_token_id).transpose()?".into()
    } else if inner.conversion == "from_json(&{v})?" {
        "{v}.as_deref().map(from_json).transpose()?".into()
    } else {
        let inner_expr = inner.conversion.replace("{v}", "s");
        if inner.conversion.starts_with("{ ") || inner.conversion.matches('?').count() > 1 {
            format!(
                "{{v}}.as_deref().map(|s| -> Result<_, String> {{ Ok({inner_expr}) }}).transpose()?"
            )
        } else if let Some(expr_no_q) = inner_expr.strip_suffix('?') {
            format!("{{v}}.as_deref().map(|s| {expr_no_q}).transpose()?")
        } else {
            format!("{{v}}.as_deref().map(|s| {inner_expr})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ParamMapping, map_option};

    #[test]
    fn option_mapping_uses_associated_function_without_redundant_closure() {
        let mapping = map_option(ParamMapping::simple(
            "i64",
            "bigint | number",
            "UnixTimestampMicros::from_micros({v})",
        ));

        assert_eq!(mapping.serde_type, "Option<i64>");
        assert_eq!(mapping.serde_attrs, vec!["#[serde(default)]"]);
        assert_eq!(mapping.ts_type, "bigint | number");
        assert!(mapping.is_optional);
        assert_eq!(
            mapping.conversion,
            "{v}.map(UnixTimestampMicros::from_micros)"
        );
    }

    #[test]
    fn option_mapping_preserves_js_wrapper_conversion() {
        let mapping = map_option(ParamMapping::simple("JsBytes", "Uint8Array", "{v}.0"));

        assert_eq!(mapping.serde_type, "Option<JsBytes>");
        assert_eq!(mapping.serde_attrs, vec!["#[serde(default)]"]);
        assert_eq!(mapping.ts_type, "Uint8Array");
        assert_eq!(mapping.conversion, "{v}.map(|v| v.0)");
    }
}
