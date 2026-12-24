//! Emit TypeScript string literal union types and serde enums with `into_domain()`.

use heck::ToShoutySnakeCase;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};

use super::super::SchemaEnum;

pub fn emit_enum(e: &SchemaEnum) -> TokenStream {
    let type_name = format_ident!("{}", e.type_name);
    let js_enum_name = format_ident!("Js{}", e.type_name);
    let ts_const_name = format_ident!("TS_ENUM_{}", e.type_name.to_shouty_snake_case());

    let union_members = e
        .variants
        .iter()
        .map(|v| format!("\"{v}\""))
        .collect::<Vec<_>>()
        .join(" | ");
    let ts_decl = format!("export type {} = {union_members};\n", e.type_name);

    let variant_idents: Vec<_> = e.variants.iter().map(|v| format_ident!("{}", v)).collect();
    let match_arms: Vec<TokenStream> = variant_idents
        .iter()
        .map(|v| {
            quote! { #js_enum_name::#v => #type_name::#v }
        })
        .collect();

    quote! {
        #[wasm_bindgen(typescript_custom_section)]
        const #ts_const_name: &'static str = #ts_decl;

        #[derive(Clone, Copy, serde::Deserialize)]
        enum #js_enum_name {
            #(#variant_idents,)*
        }

        impl #js_enum_name {
            fn into_domain(self) -> #type_name {
                match self {
                    #(#match_arms,)*
                }
            }
        }
    }
}
