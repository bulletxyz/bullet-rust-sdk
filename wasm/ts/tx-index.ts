import rawInit from "./bullet_rust_sdk_wasm.js";
import { createSingleFlightInit } from "./init.js";
import { createTxClientWithInit } from "./tx-client.js";
import type { CreateTxClientOptions, TxClient } from "./tx-client.js";

const init = createSingleFlightInit(rawInit);

export async function createTxClient(
  options: CreateTxClientOptions,
): Promise<TxClient> {
  return createTxClientWithInit(options, {
    ensureInit: async () => {
      await init();
    },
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
export { init as default };
