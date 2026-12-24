//! Emit TypeScript interfaces and serde deserialization structs for schema arg types.

use heck::ToShoutySnakeCase;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::super::SchemaStruct;
use super::{
    emit_strict_js_args_impl, field_assignments, format_ts_interface, serde_struct_fields,
};

pub fn emit_struct(s: &SchemaStruct) -> TokenStream {
    let type_name = format_ident!("{}", s.type_name);
    let js_struct_name = format_ident!("Js{}", s.type_name);
    let ts_const_name = format_ident!("TS_STRUCT_{}", s.type_name.to_shouty_snake_case());

    // Some types are generic over Address.
    let inner_type_decl: TokenStream = match s.type_name.as_str() {
        "CreateVaultArgs"
        | "UpdateGlobalConfigArgs"
        | "UpdateGlobalConfigArgsV1"
        | "UpdateUserMarginDiscountArgs"
        | "TradingCreditsArgs"
        | "VaultDepositPolicyArgs"
        | "StrategicDepositorCap" => {
            quote! { #type_name<Address> }
        }
        _ => quote! { #type_name },
    };

    let ts_decl = format_ts_interface(&s.type_name, &s.fields);
    let fields = serde_struct_fields(&s.fields);
    let assignments = field_assignments(&s.fields);
    let strict_impl = emit_strict_js_args_impl(&js_struct_name, &s.type_name, &s.fields);

    quote! {
        #[wasm_bindgen(typescript_custom_section)]
        const #ts_const_name: &'static str = #ts_decl;

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub(crate) struct #js_struct_name {
            #(#fields,)*
        }

        #strict_impl

        impl #js_struct_name {
            pub(crate) fn into_domain(self) -> Result<#inner_type_decl, String> {
                Ok(#type_name {
                    #(#assignments,)*
                })
            }
        }
    }
}
