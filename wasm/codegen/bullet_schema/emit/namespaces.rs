//! Emit namespace structs (User, Public, Admin, Keeper, Vault) with plain-object factories.

use heck::{ToLowerCamelCase, ToShoutySnakeCase, ToSnakeCase};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::super::{ActionGroup, MappedField, VariantInfo};
use super::{
    emit_strict_js_args_impl, field_assignments, format_ts_interface, serde_struct_fields,
};

fn namespace_doc(name: &str) -> &'static str {
    match name {
        "User" => "User trading operations (deposit, withdraw, orders, vaults, etc.).",
        "Public" => "Permissionless operations anyone can call (liquidations, funding, etc.).",
        "Keeper" => "Keeper-only operations (oracle prices, funding rates, fee tiers, etc.).",
        "Vault" => "Vault leader operations (config, withdrawals, delegation, etc.).",
        "Admin" => "Admin-only operations (market init, global config, force actions, etc.).",
        _ => "Exchange operations.",
    }
}

pub fn emit_namespace(group: &ActionGroup) -> TokenStream {
    let ns = format_ident!("{}", group.call_message_variant);
    let doc = namespace_doc(&group.call_message_variant);

    let mut helper_items = Vec::new();
    let mut methods = Vec::new();
    for v in &group.variants {
        let (helper, method) = emit_factory(group, v);
        if let Some(helper) = helper {
            helper_items.push(helper);
        }
        methods.push(method);
    }

    quote! {
        #(#helper_items)*

        #[doc = #doc]
        #[wasm_bindgen]
        pub struct #ns;

        #[wasm_bindgen]
        impl #ns {
            #(#methods)*
        }
    }
}

fn single_struct_field(variant: &VariantInfo) -> Option<&MappedField> {
    let [field] = variant.fields.as_slice() else {
        return None;
    };
    if !field.is_optional
        && !field.serde_type.starts_with("Vec<")
        && field.validate_js_type.as_deref() == Some(field.serde_type.as_str())
    {
        Some(field)
    } else {
        None
    }
}

fn emit_factory(group: &ActionGroup, variant: &VariantInfo) -> (Option<TokenStream>, TokenStream) {
    let rust_fn_name = format_ident!("{}", variant.variant_name.to_snake_case());
    let js_name = variant.variant_name.to_lower_camel_case();
    let action_enum = format_ident!("{}", group.action_enum);
    let cm_variant = format_ident!("{}", group.call_message_variant);
    let variant_name = format_ident!("{}", variant.variant_name);
    let summary = format!("Create the `{}` call message.", variant.variant_name);
    let returns_doc = "@returns {CallMessage}";

    if variant.fields.is_empty() {
        let method = quote! {
            #[doc = #summary]
            #[doc = #returns_doc]
            #[wasm_bindgen(js_name = #js_name)]
            pub fn #rust_fn_name() -> WasmResult<WasmCallMessage> {
                Ok(WasmCallMessage {
                    inner: RuntimeCall::Exchange(CallMessage::#cm_variant(#action_enum::#variant_name {})),
                })
            }
        };
        return (None, method);
    }

    if let Some(field) = single_struct_field(variant) {
        let ts_type = &field.ts_type;
        let js_struct_ident = format_ident!("{}", field.serde_type);
        let field_ident = format_ident!("{}", field.name);
        let param_doc = format!("@param {{{ts_type}}} args - Action arguments.");
        let method = quote! {
            #[doc = #summary]
            #[doc = #param_doc]
            #[doc = #returns_doc]
            #[wasm_bindgen(js_name = #js_name)]
            pub fn #rust_fn_name(
                #[wasm_bindgen(unchecked_param_type = #ts_type)]
                args: JsValue,
            ) -> WasmResult<WasmCallMessage> {
                let parsed: #js_struct_ident = parse_required_args(args)?;
                let #field_ident = parsed.into_domain().map_err(WasmError::validation)?;
                Ok(WasmCallMessage {
                    inner: RuntimeCall::Exchange(CallMessage::#cm_variant(#action_enum::#variant_name {
                        #field_ident,
                    })),
                })
            }
        };
        return (None, method);
    }

    let iface_name = format!("{}{}Args", group.call_message_variant, variant.variant_name);
    let js_struct_name = format_ident!("Js{iface_name}");
    let ts_const_name = format_ident!("TS_ARGS_{}", iface_name.to_shouty_snake_case());
    let ts_decl = format_ts_interface(&iface_name, &variant.fields);
    let fields = serde_struct_fields(&variant.fields);
    let assignments = field_assignments(&variant.fields);
    let all_optional = variant.fields.iter().all(|f| f.is_optional);

    let default_derive = if all_optional {
        quote! { #[derive(Default, serde::Deserialize)] }
    } else {
        quote! { #[derive(serde::Deserialize)] }
    };
    let strict_impl = emit_strict_js_args_impl(&js_struct_name, &iface_name, &variant.fields);

    let helper = quote! {
        #[wasm_bindgen(typescript_custom_section)]
        const #ts_const_name: &'static str = #ts_decl;

        #default_derive
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct #js_struct_name {
            #(#fields,)*
        }

        #strict_impl

        impl #js_struct_name {
            fn into_domain(self) -> Result<#action_enum<Address>, String> {
                Ok(#action_enum::#variant_name {
                    #(#assignments,)*
                })
            }
        }
    };

    let param_doc = if all_optional {
        format!("@param {{{iface_name}}} [args] - Optional action arguments.")
    } else {
        format!("@param {{{iface_name}}} args - Action arguments.")
    };

    let method = if all_optional {
        quote! {
            #[doc = #summary]
            #[doc = #param_doc]
            #[doc = #returns_doc]
            #[wasm_bindgen(js_name = #js_name)]
            pub fn #rust_fn_name(
                #[wasm_bindgen(unchecked_optional_param_type = #iface_name)]
                args: Option<JsValue>,
            ) -> WasmResult<WasmCallMessage> {
                let parsed: #js_struct_name = parse_optional_args(args)?;
                Ok(WasmCallMessage {
                    inner: RuntimeCall::Exchange(CallMessage::#cm_variant(
                        parsed.into_domain().map_err(WasmError::validation)?,
                    )),
                })
            }
        }
    } else {
        quote! {
            #[doc = #summary]
            #[doc = #param_doc]
            #[doc = #returns_doc]
            #[wasm_bindgen(js_name = #js_name)]
            pub fn #rust_fn_name(
                #[wasm_bindgen(unchecked_param_type = #iface_name)]
                args: JsValue,
            ) -> WasmResult<WasmCallMessage> {
                let parsed: #js_struct_name = parse_required_args(args)?;
                Ok(WasmCallMessage {
                    inner: RuntimeCall::Exchange(CallMessage::#cm_variant(
                        parsed.into_domain().map_err(WasmError::validation)?,
                    )),
                })
            }
        }
    };

    (Some(helper), method)
}
