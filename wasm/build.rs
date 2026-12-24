#[path = "codegen/mod.rs"]
mod codegen;

use std::fs;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_FULL");
    let full = std::env::var_os("CARGO_FEATURE_FULL").is_some();
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR not set");

    let call_msg_path = Path::new(&out_dir).join("call_message_factories.rs");

    let info = codegen::walk::extract_schema_info_for_groups(if full {
        None
    } else {
        Some(&["User", "Vault"])
    });
    let code = codegen::emit::emit_all(&info);
    fs::write(&call_msg_path, &code).expect("failed to write generated code");

    if !full {
        let tx_schema_path = Path::new(&out_dir).join("tx_schema.json");
        let tx_schema_json = codegen::walk::build_tx_schema_json();
        fs::write(&tx_schema_path, tx_schema_json).expect("failed to write tx schema JSON");
        return;
    }

    let codegen_path = std::env::var("DEP_BULLET_RUST_CODEGEN_CODEGEN_PATH")
        .expect("DEP_BULLET_RUST_CODEGEN_CODEGEN_PATH not set — is bullet-rust-sdk a dependency?");

    let code_model = codegen::progenitor::walk::extract_code_model(Path::new(&codegen_path));
    let progenitor_code = codegen::progenitor::emit::emit_all(&code_model);

    let progenitor_path = Path::new(&out_dir).join("progenitor_wrappers.rs");
    fs::write(&progenitor_path, &progenitor_code).expect("failed to write progenitor wrappers");
}
