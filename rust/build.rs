use std::env;
use std::fs;
use std::path::PathBuf;

use progenitor::TypePatch;
use schemars::schema::{InstanceType, SchemaObject};
use serde_json::{Value, json};

use codegen::merge_response_arms;

mod codegen;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_CLIENT");
    if env::var_os("CARGO_FEATURE_CLIENT").is_none() {
        return Ok(());
    }

    println!("cargo:rerun-if-changed=openapi.json");

    // Always build from the committed openapi.json (`just refresh-spec` updates it).
    let spec_json = include_str!("openapi.json");

    // Parse and apply workarounds
    let mut spec: Value = serde_json::from_str(spec_json)?;

    // Convert OpenAPI 3.1 to 3.0 format
    // Change version from 3.1.0 to 3.0.0
    if let Some(openapi) = spec.get_mut("openapi") {
        *openapi = Value::String("3.0.0".to_string());
    }
    convert_nullable_types(&mut spec);
    fix_tuple_schemas(&mut spec);

    // Generate client code using progenitor
    let mut settings = progenitor::GenerationSettings::default();
    settings.with_conversion(
        SchemaObject {
            instance_type: Some(InstanceType::String.into()),
            format: Some("decimal".to_string()),
            ..Default::default()
        },
        "rust_decimal::Decimal",
        [progenitor::TypeImpl::Display, progenitor::TypeImpl::FromStr].into_iter(),
    );
    settings.with_patch(
        "PaginatedResponseCompletedDegenPositionDataItem",
        TypePatch::default()
            .with_derive("PartialEq")
            .with_derive("Eq"),
    );
    settings.with_inner_type(syn::parse_str("crate::auth::RestAuth")?);
    settings.with_pre_hook_async(syn::parse_str("crate::auth::attach_auth_header")?);
    let mut generator = progenitor::Generator::new(&settings);

    // Make progenitor generate `Error<types::ApiErrorResponse>` for all 4XX/5XX statuses.
    ensure_error_responses(&mut spec);

    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    let spec: openapiv3::OpenAPI = serde_json::from_value(spec.clone()).map_err(|e| {
        let debug_path = out_dir.join("openapi-debug.json");
        let _ = fs::write(
            &debug_path,
            serde_json::to_string_pretty(&spec).unwrap_or_default(),
        );
        format!(
            "Failed to parse OpenAPI spec: {e}. Saved debug output to {}",
            debug_path.display()
        )
    })?;
    let tokens = generator.generate_tokens(&spec)?;
    let mut ast = syn::parse2(tokens)?;
    merge_response_arms(&mut ast);
    let content = prettyplease::unparse(&ast);

    let out_path = out_dir.join("codegen.rs");
    fs::write(&out_path, &content)?;

    // Expose the codegen path to downstream crates via `links` metadata.
    // Downstream build scripts receive this as DEP_BULLET_RUST_CODEGEN_CODEGEN_PATH.
    println!("cargo:codegen_path={}", out_path.display());
    Ok(())
}

/// Fix OpenAPI 3.1 tuple schemas (items: false + prefixItems)
/// Convert to OpenAPI 3.0 format by removing prefixItems and setting items to the first type
fn fix_tuple_schemas(v: &mut Value) {
    match v {
        Value::Object(map) => {
            // Check for tuple schema pattern: items: false + prefixItems
            if let Some(Value::Bool(false)) = map.get("items")
                && let Some(_prefix_items) = map.remove("prefixItems")
            {
                // For simplicity, use the first item type or make it generic
                // Since both elements are strings in our case, we can use string
                map.insert("items".to_string(), json!({"type": "string"}));
            }

            // Recurse into all values
            for val in map.values_mut() {
                fix_tuple_schemas(val);
            }
        }
        Value::Array(arr) => {
            for val in arr.iter_mut() {
                fix_tuple_schemas(val);
            }
        }
        _ => {}
    }
}

/// Convert OpenAPI 3.1 nullable types to 3.0 format
/// OpenAPI 3.1 uses `type: ["string", "null"]` while 3.0 uses `type: "string", nullable: true`
fn convert_nullable_types(v: &mut Value) {
    match v {
        Value::Object(map) => {
            // Check if this is a type field with an array value
            if let Some(Value::Array(types)) = map.get_mut("type") {
                // Check if the array contains "null"
                if types.len() == 2 {
                    let has_null = types.iter().any(|t| t.as_str() == Some("null"));
                    if has_null {
                        // Find the non-null type
                        let actual_type =
                            types.iter().find(|t| t.as_str() != Some("null")).cloned();

                        if let Some(t) = actual_type {
                            // Replace array with single type and add nullable
                            map.insert("type".to_string(), t);
                            map.insert("nullable".to_string(), Value::Bool(true));
                        }
                    }
                }
            }
            // Check if this is a type field with a oneOf null value
            if let Some(Value::Array(types)) = map.get_mut("oneOf") {
                let has_null = types
                    .iter_mut()
                    .any(|t| t.get("type").and_then(|x| x.as_str()) == Some("null"));
                if has_null {
                    types.retain(|t| t.get("type").and_then(|x| x.as_str()) != Some("null"));
                    map.insert("nullable".to_string(), Value::Bool(true));
                }
            }

            // Recurse into all values
            for val in map.values_mut() {
                convert_nullable_types(val);
            }
        }
        Value::Array(arr) => {
            for val in arr.iter_mut() {
                convert_nullable_types(val);
            }
        }
        _ => {}
    }
}

/// Ensure every operation deserializes `ApiErrorResponse` across all `4XX` and `5XX` statuses
/// while keeping any non-`2xx` response that declares a distinct JSON schema.
///
/// Note: `default` responses can't be used because progenitor treats `default` as both
/// success and error, causing `assert!(response_types.len() <= 1)` in progenitor-impl.
fn ensure_error_responses(spec: &mut Value) {
    // 1. Ensure ApiErrorResponse exists in components/schemas
    let has_schema = spec
        .get("components")
        .and_then(|c| c.get("schemas"))
        .and_then(|s| s.get("ApiErrorResponse"))
        .is_some();

    if !has_schema {
        let error_schema = json!({
            "type": "object",
            "required": ["status", "message"],
            "properties": {
                "status": {
                    "type": "integer",
                    "format": "uint16",
                    "description": "HTTP status code"
                },
                "message": {
                    "type": "string",
                    "description": "Human-readable error message"
                },
                "details": {
                    "description": "Optional structured error details",
                    "nullable": true
                }
            }
        });

        if let Some(components) = spec.get_mut("components").and_then(|c| c.as_object_mut())
            && let Some(schemas) = components
                .get_mut("schemas")
                .and_then(|s| s.as_object_mut())
        {
            schemas.insert("ApiErrorResponse".to_string(), error_schema);
        }
    }

    // 2. Replace explicit ApiErrorResponse entries and schema-less non-2xx stubs (e.g. 501)
    //    with 4XX/5XX wildcards so every error status deserializes ApiErrorResponse.
    let error_response = json!({
        "description": "Error response",
        "content": {
            "application/json": {
                "schema": {
                    "$ref": "#/components/schemas/ApiErrorResponse"
                }
            }
        }
    });

    if let Some(paths) = spec.get_mut("paths").and_then(|p| p.as_object_mut()) {
        for path_item in paths.values_mut() {
            if let Some(path_obj) = path_item.as_object_mut() {
                for operation in path_obj.values_mut() {
                    if let Some(operation_obj) = operation.as_object_mut()
                        && let Some(responses) = operation_obj
                            .get_mut("responses")
                            .and_then(|r| r.as_object_mut())
                    {
                        responses.retain(|status_code, resp| {
                            if status_code.starts_with('2') {
                                return true;
                            }
                            let Some(schema) = resp.pointer("/content/application~1json/schema")
                            else {
                                return false;
                            };
                            !schema
                                .get("$ref")
                                .and_then(Value::as_str)
                                .is_some_and(|r| r.ends_with("/ApiErrorResponse"))
                        });
                        responses.insert("4XX".to_string(), error_response.clone());
                        responses.insert("5XX".to_string(), error_response.clone());
                    }
                }
            }
        }
    }
}
