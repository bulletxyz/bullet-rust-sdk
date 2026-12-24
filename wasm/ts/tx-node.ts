import { readFileSync } from "node:fs";

import { initSync } from "./bullet_rust_sdk_wasm.js";
import type { InitOutput } from "./bullet_rust_sdk_wasm.js";
import { createTxClientWithInit } from "./tx-client.js";
import type { CreateTxClientOptions, TxClient } from "./tx-client.js";

const wasm = readFileSync(
  new URL("./bullet_rust_sdk_wasm_bg.wasm", import.meta.url),
);
const initialized = initSync({ module: wasm });

export default async function init(_input?: unknown): Promise<InitOutput> {
  return initialized;
}

export async function createTxClient(
  options: CreateTxClientOptions,
): Promise<TxClient> {
  return createTxClientWithInit(options, {
    ensureInit: async () => {},
  });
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
export { parseSubmitTxResponse } from "./tx-client.js";
export type {
  CreateTxClientOptions,
  LedgerEvent,
  ModuleRef,
  PrepareTransactionOptions,
  PreparedTransaction,
  SubmitOffchainOptions,
  SubmitTxResponse,
  TxClient,
  TxReceipt,
} from "./tx-client.js";
export * from "./bullet_rust_sdk_wasm.js";
