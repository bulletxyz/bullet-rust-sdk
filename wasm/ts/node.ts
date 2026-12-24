import { readFileSync } from "node:fs";

import { initSync } from "./bullet_rust_sdk_wasm.js";
import type { InitOutput } from "./bullet_rust_sdk_wasm.js";

const wasm = readFileSync(
  new URL("./bullet_rust_sdk_wasm_bg.wasm", import.meta.url),
);
const initialized = initSync({ module: wasm });

export default async function init(_input?: unknown): Promise<InitOutput> {
  return initialized;
}

export { BulletSdkError } from "./bullet-sdk-error.js";
export type {
  BulletSdkErrorDetails,
  BulletSdkErrorDetailsByKind,
  BulletSdkErrorKind,
  BulletSdkErrorOptions,
  BulletSdkErrorStatus,
  JsonValue,
} from "./bullet-sdk-error.js";
export * from "./bullet_rust_sdk_wasm.js";
