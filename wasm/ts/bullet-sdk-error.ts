export type BulletSdkErrorKind =
  | "api"
  | "http"
  | "websocket"
  | "validation"
  | "serialization"
  | "network"
  | "unknown";

export type JsonValue =
  | string
  | number
  | boolean
  | null
  | JsonValue[]
  | { [key: string]: JsonValue };

export type BulletSdkErrorDetails = JsonValue;

export interface BulletSdkErrorDetailsByKind {
  api: JsonValue;
  http: {
    cause?: string;
  };
  websocket: {
    code?: number;
    reason?: string;
  };
  validation: {
    field?: string;
    reason?: string;
  };
  serialization: {
    reason?: string;
  };
  network: {
    url?: string;
    reason?: string;
  };
  unknown: JsonValue;
}

export type BulletSdkErrorStatus<K extends BulletSdkErrorKind> = K extends "api"
  ? number
  : undefined;

export type BulletSdkErrorOptions<
  K extends BulletSdkErrorKind = BulletSdkErrorKind,
> = {
  status?: BulletSdkErrorStatus<K>;
  details?: BulletSdkErrorDetailsByKind[K];
  /** Server-side correlation id for support (only set for `kind === "api"`). */
  errorId?: string;
  retryable?: boolean;
  cause?: unknown;
} & ("unknown" extends K ? { kind?: K } : { kind: K });

export class BulletSdkError<
  K extends BulletSdkErrorKind = BulletSdkErrorKind,
> extends Error {
  readonly kind: K;
  readonly status?: BulletSdkErrorStatus<K>;
  readonly details?: BulletSdkErrorDetailsByKind[K];
  /** Server-side correlation id for support (only set for `kind === "api"`). */
  readonly errorId?: string;
  readonly retryable: boolean;

  constructor(
    message: string,
    ...args: "unknown" extends K
      ? [options?: BulletSdkErrorOptions<K>]
      : [options: BulletSdkErrorOptions<K>]
  ) {
    const options = (args[0] ?? {}) as BulletSdkErrorOptions<K>;
    super(
      message,
      options.cause !== undefined ? { cause: options.cause } : undefined,
    );
    this.name = "BulletSdkError";
    this.kind = (options.kind ?? "unknown") as K;
    this.status = options.status;
    this.details = options.details;
    this.errorId = options.errorId;
    this.retryable = options.retryable ?? false;
  }

  is<T extends BulletSdkErrorKind>(kind: T): this is BulletSdkError<T> {
    return (this.kind as BulletSdkErrorKind) === kind;
  }
}
