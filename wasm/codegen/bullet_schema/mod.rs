//! Schema-driven codegen for `CallMessage` factories: **walk** the `Transaction` schema into
//! serde-backed plain TS object mappings, then **emit** Rust source + TS declarations.

pub mod emit;
pub mod walk;

use sov_universal_wallet::ty::Ty;

/// One CallMessage action group (User, Public, Keeper, Vault, Admin); emitted as a JS namespace
/// struct with one factory method per variant.
#[derive(Debug)]
pub struct ActionGroup {
    /// e.g. "User".
    pub call_message_variant: String,
    /// The nested action enum, e.g. "UserAction" in
    /// `CallMessage::User(UserAction::Deposit { .. })`.
    pub action_enum: String,
    pub variants: Vec<VariantInfo>,
}

/// A single variant within an action enum (e.g. UserAction::Deposit).
#[derive(Debug)]
pub struct VariantInfo {
    pub variant_name: String,
    pub fields: Vec<MappedField>,
}

/// A field with its resolved serde deserialization type, TS interface type, and conversion
/// expression into the domain type (`{v}` is the local field variable).
#[derive(Debug, Clone)]
pub struct MappedField {
    pub name: String,
    pub serde_type: String,
    pub serde_attrs: Vec<String>,
    pub ts_type: String,
    pub conversion: String,
    pub is_optional: bool,
    /// Inner `StrictJsArgs` target (`JsFoo` or `Vec<JsFoo>`) for recursive unknown-field checks.
    pub validate_js_type: Option<String>,
}

/// A schema struct used as an action parameter (e.g. `NewOrderArgs`); emitted as a TS interface
/// plus a private `JsXxx` serde struct with `into_domain()`.
#[derive(Debug)]
pub struct SchemaStruct {
    pub type_name: String,
    #[allow(dead_code)]
    pub schema_index: usize,
    pub fields: Vec<MappedField>,
}

/// A unit-only schema enum (e.g. `Side`); emitted as a TS string literal union plus a private
/// `JsXxx` serde enum with `into_domain()`.
#[derive(Debug)]
pub struct SchemaEnum {
    pub type_name: String,
    pub schema_index: usize,
    pub variants: Vec<String>,
}

/// Output of walk, input to emit. `structs` and `enums` are the non-primitive types reachable from
/// `action_groups` fields.
#[derive(Debug)]
pub struct SchemaInfo {
    pub action_groups: Vec<ActionGroup>,
    pub structs: Vec<SchemaStruct>,
    pub enums: Vec<SchemaEnum>,
}

/// A raw schema field before mapping to [`MappedField`]. Exactly one of `schema_index` and
/// `primitive` is set.
#[derive(Debug, Clone)]
pub(crate) struct FieldInfo {
    pub name: String,
    pub schema_index: Option<usize>,
    pub primitive: Option<Primitive>,
}

/// Simplified primitive type (mirrors the schema `Primitive`).
#[derive(Debug, Clone)]
pub(crate) enum Primitive {
    Bool,
    ByteArray { len: usize },
    ByteVec,
    U8,
    U16,
    U32,
    U64,
    I16,
    I64,
    U128,
    String,
}

pub(crate) type Types = [Ty<sov_universal_wallet::schema::IndexLinking>];
