import { BulletSdkError } from "./bullet-sdk-error.js";
import type { JsonValue } from "./bullet-sdk-error.js";
import {
  Transaction,
  TxContext,
  buildSolanaLedgerSignableBytes,
  encodeSolanaLedgerTransaction,
  encodeSolanaOffchainTransaction,
  extractMessageId,
} from "./bullet_rust_sdk_wasm.js";
import type {
  CallMessage,
  SolanaLedgerTransaction,
  SolanaOffchainTransaction,
} from "./bullet_rust_sdk_wasm.js";

export interface ModuleRef {
  readonly name: string;
}

export interface LedgerEvent {
  readonly key: string;
  readonly module: ModuleRef;
  readonly number: bigint;
  readonly txHash: string | undefined;
  readonly type: string;
  readonly value: string;
}

export interface TxReceipt {
  readonly result: string;
}

export interface SubmitTxResponse {
  readonly id: string;
  readonly status: string;
  readonly events: LedgerEvent[];
  readonly receipt: TxReceipt | undefined;
  readonly txNumber: bigint | undefined;
  readonly messageId: string | undefined;
}

export interface SubmitOffchainOptions {
  url?: string;
  signal?: AbortSignal;
  timeoutMs?: number;
  credentials?: RequestCredentials;
}

export interface PrepareTransactionOptions {
  maxFee?: bigint;
  priorityFeeBips?: bigint;
  gasLimit?: readonly [bigint, bigint];
  window?: bigint;
  generation?: bigint;
  nonce?: bigint;
  addressOverride?: string;
}

export interface PreparedTransaction {
  readonly messageBytes: Uint8Array;
  readonly chainHash: Uint8Array;
  ledgerSignableBytes(pubKey: Uint8Array): Uint8Array;
  encodeOffchain(signature: Uint8Array, pubKey: Uint8Array): string;
  encodeLedger(pubKey: Uint8Array, signature: Uint8Array): string;
}

export interface CreateTxClientOptions {
  baseUrl: string;
  userActions?: string[];
  fetch?: typeof globalThis.fetch;
  timeoutMs?: number;
  credentials?: RequestCredentials;
  schemaJson?: string;
}

export interface TxClient {
  readonly txContext: TxContext;
  readonly baseUrl: string;
  readonly chainId: bigint;
  readonly chainHash: Uint8Array;
  readonly chainName: string;
  refreshSchema(): Promise<void>;
  prepareTransaction(
    callMessage: CallMessage,
    options?: PrepareTransactionOptions,
  ): PreparedTransaction;
  submitOffchainBody(
    body: string,
    options?: SubmitOffchainOptions,
  ): Promise<SubmitTxResponse>;
  sendOffChainTransaction(
    tx: SolanaOffchainTransaction,
    options?: SubmitOffchainOptions,
  ): Promise<SubmitTxResponse>;
  sendLedgerTransaction(
    tx: SolanaLedgerTransaction,
    options?: SubmitOffchainOptions,
  ): Promise<SubmitTxResponse>;
  dispose(): void;
  [Symbol.dispose](): void;
}

interface InternalInitOptions {
  ensureInit: () => Promise<void>;
}

const DEFAULT_TIMEOUT_MS = 30_000;
const DISPOSE_SYMBOL: typeof Symbol.dispose =
  typeof Symbol.dispose === "symbol"
    ? Symbol.dispose
    : (Symbol.for("Symbol.dispose") as unknown as typeof Symbol.dispose);

function normalizeBaseUrl(baseUrl: string): string {
  return baseUrl.replace(/\/+$/, "");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function toBigInt(value: unknown, field: string): bigint {
  if (typeof value === "bigint") return value;
  if (typeof value === "number" && Number.isSafeInteger(value)) return BigInt(value);
  if (typeof value === "string" && /^-?\d+$/.test(value)) return BigInt(value);
  throw new BulletSdkError(`Invalid SubmitTxResponse: expected integer for ${field}`, {
    kind: "serialization",
  });
}

function toOptionalBigInt(value: unknown, field: string): bigint | undefined {
  if (value === undefined || value === null) return undefined;
  return toBigInt(value, field);
}

function isStaleChainHashError(error: unknown): boolean {
  if (!(error instanceof BulletSdkError) || !error.is("api")) {
    return false;
  }
  if (error.status === 401) return true;
  if (error.status !== 400) return false;
  const msg = error.message.toLowerCase();
  return msg.includes("chain_hash mismatch") || msg.includes("chain hash mismatch");
}

function parseJsonObject(text: string): Record<string, unknown> | undefined {
  try {
    const parsed: unknown = JSON.parse(text);
    return isRecord(parsed) ? parsed : undefined;
  } catch {
    return undefined;
  }
}

function buildFetchSignal(
  callerSignal: AbortSignal | undefined,
  timeoutMs: number | undefined,
): { signal?: AbortSignal; cleanup?: () => void } {
  const effectiveTimeout = timeoutMs ?? DEFAULT_TIMEOUT_MS;
  const hasTimeout = effectiveTimeout > 0;
  const timeoutSignal =
    hasTimeout && typeof AbortSignal.timeout === "function"
      ? AbortSignal.timeout(effectiveTimeout)
      : undefined;
  if (callerSignal && timeoutSignal && typeof AbortSignal.any === "function") {
    return { signal: AbortSignal.any([callerSignal, timeoutSignal]) };
  }
  if (hasTimeout && ((callerSignal && typeof AbortSignal.any !== "function") || !timeoutSignal)) {
    const controller = new AbortController();
    const onCallerAbort = () => controller.abort(callerSignal?.reason);
    if (callerSignal) {
      if (callerSignal.aborted) {
        onCallerAbort();
        return { signal: controller.signal };
      }
      callerSignal.addEventListener("abort", onCallerAbort, { once: true });
    }
    const timer = setTimeout(() => {
      controller.abort(
        typeof DOMException === "function"
          ? new DOMException("The operation was aborted due to timeout", "TimeoutError")
          : new Error("The operation was aborted due to timeout"),
      );
    }, effectiveTimeout);
    return {
      signal: controller.signal,
      cleanup: () => {
        clearTimeout(timer);
        callerSignal?.removeEventListener("abort", onCallerAbort);
      },
    };
  }
  return { signal: callerSignal ?? timeoutSignal };
}

async function fetchWithErrors(
  fetchImpl: typeof globalThis.fetch,
  url: string,
  init: RequestInit,
  timeoutMs: number | undefined,
  callerSignal: AbortSignal | undefined,
): Promise<Response> {
  const { signal, cleanup } = buildFetchSignal(callerSignal, timeoutMs);
  let response: Response;
  try {
    response = await fetchImpl(url, { ...init, signal });
  } catch (error) {
    throw new BulletSdkError(
      error instanceof Error ? error.message : String(error),
      {
        kind: "http",
        retryable: true,
        cause: error,
      },
    );
  } finally {
    cleanup?.();
  }
  if (!response.ok) {
    const bodyText = await response.text().catch(() => "");
    const parsed = parseJsonObject(bodyText);
    const status = typeof parsed?.status === "number" ? parsed.status : response.status;
    const message =
      typeof parsed?.message === "string"
        ? parsed.message
        : bodyText || `HTTP ${response.status}`;
    const errorId = typeof parsed?.error_id === "string" ? parsed.error_id : undefined;
    const details = parsed?.details as JsonValue | undefined;
    throw new BulletSdkError(message, {
      kind: "api",
      status,
      details,
      errorId,
      retryable: status === 429 || status >= 500,
    });
  }
  return response;
}

export function parseSubmitTxResponse(jsonText: string): SubmitTxResponse {
  const raw = parseJsonObject(jsonText);
  if (!raw || typeof raw.id !== "string" || typeof raw.status !== "string") {
    throw new BulletSdkError("Invalid SubmitTxResponse payload", {
      kind: "serialization",
    });
  }
  const rawEvents = Array.isArray(raw.events) ? raw.events : [];
  const events: LedgerEvent[] = rawEvents.map((item) => {
    if (!isRecord(item) || typeof item.key !== "string" || typeof item.type !== "string") {
      throw new BulletSdkError("Invalid LedgerEvent in SubmitTxResponse", {
        kind: "serialization",
      });
    }
    const moduleName = isRecord(item.module) && typeof item.module.name === "string"
      ? item.module.name
      : "";
    const value =
      typeof item.value === "string" ? item.value : JSON.stringify(item.value ?? null);
    return {
      key: item.key,
      module: { name: moduleName },
      number: toBigInt(item.number, "event.number"),
      txHash: typeof item.tx_hash === "string"
        ? item.tx_hash
        : typeof item.txHash === "string"
          ? item.txHash
          : undefined,
      type: item.type,
      value,
    };
  });
  const receipt =
    isRecord(raw.receipt) && typeof raw.receipt.result === "string"
      ? { result: raw.receipt.result }
      : undefined;
  const txNumber = toOptionalBigInt(raw.tx_number ?? raw.txNumber, "tx_number");
  const messageId = extractMessageId(JSON.stringify(rawEvents));
  return {
    id: raw.id,
    status: raw.status,
    events,
    receipt,
    txNumber,
    messageId,
  };
}

/**
 * Create a lightweight offline-signing client backed by `@bulletxyz/sdk-wasm/tx`.
 * Validates `/rollup/schema` in Rust and keeps `UnsignedTransaction` lifetimes internal.
 */
export async function createTxClientWithInit(
  options: CreateTxClientOptions,
  internal: InternalInitOptions,
): Promise<TxClient> {
  await internal.ensureInit();
  const baseUrl = normalizeBaseUrl(options.baseUrl);
  const fetchImpl = options.fetch ?? globalThis.fetch;

  const fetchSchema = async (): Promise<string> => {
    const response = await fetchWithErrors(
      fetchImpl,
      `${baseUrl}/rollup/schema`,
      {
        method: "GET",
        credentials: options.credentials,
      },
      options.timeoutMs,
      undefined,
    );
    return response.text();
  };

  const schemaJson = options.schemaJson ?? (await fetchSchema());
  const txContext = TxContext.fromSchemaJson(schemaJson, options.userActions);

  const refreshSchema = async (): Promise<void> => {
    const freshSchemaJson = await fetchSchema();
    txContext.refreshSchemaJson(freshSchemaJson);
  };

  const prepareTransaction = (
    callMessage: CallMessage,
    txOptions: PrepareTransactionOptions = {},
  ): PreparedTransaction => {
    let builder = Transaction.builder().callMessage(callMessage);
    if (txOptions.maxFee !== undefined) builder = builder.maxFee(txOptions.maxFee);
    if (txOptions.priorityFeeBips !== undefined) {
      builder = builder.priorityFeeBips(txOptions.priorityFeeBips);
    }
    if (txOptions.gasLimit !== undefined) {
      builder = builder.gasLimit(txOptions.gasLimit[0], txOptions.gasLimit[1]);
    }
    if (txOptions.window !== undefined) builder = builder.window(txOptions.window);
    if (txOptions.generation !== undefined) {
      builder = builder.generation(txOptions.generation);
    }
    if (txOptions.nonce !== undefined) builder = builder.nonce(txOptions.nonce);
    if (txOptions.addressOverride !== undefined) {
      builder = builder.addressOverride(txOptions.addressOverride);
    }

    const unsigned = builder.buildUnsigned(txContext);
    let messageBytes: Uint8Array;
    let chainHash: Uint8Array;
    try {
      messageBytes = unsigned.toMessageBytes();
      chainHash = unsigned.chainHash();
    } finally {
      unsigned.free();
    }

    return {
      messageBytes,
      chainHash,
      ledgerSignableBytes(pubKey: Uint8Array): Uint8Array {
        return buildSolanaLedgerSignableBytes(messageBytes, chainHash, pubKey);
      },
      encodeOffchain(signature: Uint8Array, pubKey: Uint8Array): string {
        return encodeSolanaOffchainTransaction(messageBytes, chainHash, signature, pubKey);
      },
      encodeLedger(pubKey: Uint8Array, signature: Uint8Array): string {
        const signableBytes = buildSolanaLedgerSignableBytes(
          messageBytes,
          chainHash,
          pubKey,
        );
        return encodeSolanaLedgerTransaction(signableBytes, signature);
      },
    };
  };

  const submitOffchainBody = async (
    body: string,
    submitOptions: SubmitOffchainOptions = {},
  ): Promise<SubmitTxResponse> => {
    const url = submitOptions.url ?? `${baseUrl}/api/v1/solanaOffchainTx`;
    try {
      const response = await fetchWithErrors(
        fetchImpl,
        url,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ body }),
          credentials: submitOptions.credentials ?? options.credentials,
        },
        submitOptions.timeoutMs ?? options.timeoutMs,
        submitOptions.signal,
      );
      return parseSubmitTxResponse(await response.text());
    } catch (error) {
      if (isStaleChainHashError(error)) {
        await refreshSchema();
        throw new BulletSdkError(
          "Transaction is outdated - need to re-sign again.",
          {
            kind: "validation",
            retryable: false,
            cause: error,
          },
        );
      }
      throw error;
    }
  };

  let disposed = false;
  const dispose = (): void => {
    if (!disposed) {
      disposed = true;
      txContext.free();
    }
  };

  return {
    txContext,
    baseUrl,
    get chainId(): bigint {
      return txContext.chainId();
    },
    get chainHash(): Uint8Array {
      return txContext.chainHash();
    },
    get chainName(): string {
      return txContext.chainName();
    },
    refreshSchema,
    prepareTransaction,
    submitOffchainBody,
    sendOffChainTransaction(
      tx: SolanaOffchainTransaction,
      submitOptions?: SubmitOffchainOptions,
    ): Promise<SubmitTxResponse> {
      return submitOffchainBody(tx.toBase64(), submitOptions);
    },
    sendLedgerTransaction(
      tx: SolanaLedgerTransaction,
      submitOptions?: SubmitOffchainOptions,
    ): Promise<SubmitTxResponse> {
      return submitOffchainBody(tx.toBase64(), submitOptions);
    },
    dispose,
    [DISPOSE_SYMBOL]: dispose,
  };
}
