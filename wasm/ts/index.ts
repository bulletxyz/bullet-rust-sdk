import rawInit from "./bullet_rust_sdk_wasm.js";
import { createSingleFlightInit } from "./init.js";

const init = createSingleFlightInit(rawInit);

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
export { init as default };
