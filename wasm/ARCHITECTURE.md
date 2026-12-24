# WASM codegen

`rust/build.rs` generates the REST client from committed `rust/openapi.json`
with Progenitor and exposes its output through Cargo `links` metadata.
`wasm/build.rs` reads that output, parses it with `syn`, and generates the REST
types and client methods under `OUT_DIR`. Do not edit generated wrappers.

Call-message factories come from the `bullet-exchange-interface` schema through
`wasm/codegen/bullet_schema/`: they emit TypeScript string literal unions,
plain camelCase interfaces (for arg structs and factory argument objects),
private `Js*` serde structs/enums, and `StrictJsArgs::validate_keys` checks
(since `serde-wasm-bindgen` ignores `#[serde(deny_unknown_fields)]` on structs).
`DegenAction` uses a handwritten internally tagged discriminated union
(`{ type: "open"; ... } | { type: "close" }`).
REST wrappers come from `wasm/codegen/progenitor/`.
Handwritten Rust interop lives in `wasm/src/` and must mirror the Rust public API.

Two npm subpaths build from the same crate:
- `@bulletxyz/sdk-wasm` (`wasm/pkg/`, default `full` feature): REST client, WebSockets, signing,
  `Decimal`, and all exchange action groups.
- `@bulletxyz/sdk-wasm/tx` (`wasm/pkg-tx/`, `--no-default-features`): offline transaction
  building/encoding for `User`, `Vault`, and `Warp`, validated in Rust against a build-time
  pre-trimmed `tx_schema.json` so `Schema::of_single_type` and HTTP/WS crates are dropped.

Runtime wrappers (`BulletSdkError`, single-flight `init()`, and `createTxClient()`) live in
`wasm/ts/` and are compiled by `tsc` against the generated `.d.ts` files (`tsconfig.{pkg,tx}.json`).

After changing the REST schema, rebuild both crates. After changing either public
API, update the [npm usage guide](README.md) and keep its JSDoc current.
