import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, test, vi } from "vitest";

import fullInit, {
  Decimal,
  SolanaLedgerTransaction as FullSolanaLedgerTransaction,
  SolanaOffchainTransaction as FullSolanaOffchainTransaction,
  Transaction as FullTransaction,
  TxContext as FullTxContext,
  User as FullUser,
  checkedMulDecimal as fullCheckedMulDecimal,
  extractMessageId as fullExtractMessageId,
} from "../pkg/node.js";
import * as txPkg from "../pkg-tx/tx-node.js";
import { createSingleFlightInit } from "../ts/init.js";

const {
  BulletSdkError,
  Transaction,
  TxContext,
  User,
  Vault,
  Warp,
  checkedMulDecimal,
  createTxClient,
  deriveSubAccountAddress,
  deriveVaultAddress,
  encodeFastBridgeMemo,
  extractMessageId,
  parseSubmitTxResponse,
} = txPkg;

const PUBKEY = new Uint8Array(32).fill(7);
const SIGNATURE = new Uint8Array(64).fill(9);
const CHAIN_HASH_HEX = "11".repeat(32);

function loadBuildTxSchemaFile(chainHashHex = CHAIN_HASH_HEX): string {
  const roots = [
    process.env.CARGO_TARGET_DIR,
    fileURLToPath(new URL("../target", import.meta.url)),
    fileURLToPath(new URL("../../target", import.meta.url)),
    fileURLToPath(new URL("../../../target", import.meta.url)),
    fileURLToPath(new URL("../../../../target", import.meta.url)),
  ].filter((p): p is string => Boolean(p));

  const candidates: string[] = [];
  for (const root of roots) {
    const buildDir = resolve(root, "wasm32-unknown-unknown/release/build");
    if (!existsSync(buildDir)) continue;
    for (const entry of readdirSync(buildDir)) {
      if (entry === "bullet-rust-sdk-wasm") {
        // Newer Cargo nests build script outputs under <pkg>/<hash>/out/.
        const pkgDir = join(buildDir, entry);
        for (const hash of readdirSync(pkgDir)) {
          const candidate = join(pkgDir, hash, "out", "tx_schema.json");
          if (existsSync(candidate)) candidates.push(candidate);
        }
      } else if (entry.startsWith("bullet-rust-sdk-wasm-")) {
        const candidate = join(buildDir, entry, "out", "tx_schema.json");
        if (existsSync(candidate)) candidates.push(candidate);
      }
    }
  }
  candidates.sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs);
  const latest = candidates[0];
  if (!latest) {
    throw new Error(
      `tx_schema.json not found under [${roots.join(", ")}]; run just build-wasm-tx first`,
    );
  }
  const schema = JSON.parse(readFileSync(latest, "utf8")) as Record<string, unknown>;
  return JSON.stringify({
    chain_hash: `0x${chainHashHex}`,
    schema,
  });
}

describe("slim tx subpath (@bulletxyz/sdk-wasm/tx)", () => {
  test("exports User, Vault, Warp, helpers, and excludes heavy full-only classes", () => {
    expect(typeof User.placeOrders).toBe("function");
    expect(typeof Vault.updateVaultConfig).toBe("function");
    expect(typeof Warp.transferRemote).toBe("function");
    expect(typeof deriveVaultAddress).toBe("function");
    expect(typeof deriveSubAccountAddress).toBe("function");
    expect(typeof encodeFastBridgeMemo).toBe("function");
    expect(typeof checkedMulDecimal).toBe("function");
    expect(typeof createTxClient).toBe("function");
    expect("Client" in txPkg).toBe(false);
    expect("Decimal" in txPkg).toBe(false);
    expect("Keypair" in txPkg).toBe(false);
    expect("ManagedWebsocket" in txPkg).toBe(false);
    expect("SolanaOffchainTransaction" in txPkg).toBe(true);
    expect("SolanaLedgerTransaction" in txPkg).toBe(true);
  });

  test("checkedMulDecimal matches full Decimal.checkedMul", () => {
    const a = "123.456789";
    const b = "0.0025";
    const fullResult = new Decimal(a).checkedMul(new Decimal(b))?.toString();
    expect(checkedMulDecimal(a, b)).toBe(fullResult);
    expect(fullCheckedMulDecimal(a, b)).toBe(fullResult);
    expect(checkedMulDecimal("79228162514264337593543950335", "2")).toBeUndefined();
  });

  test("extractMessageId and parseSubmitTxResponse match full pkg", () => {
    const messageId = `0x${"ab".repeat(32)}`;
    const events = [
      {
        key: "warp.transfer",
        module: { name: "warp" },
        number: 1,
        type: "dispatch",
        value: JSON.stringify({ message_id: messageId }),
      },
    ];
    expect(extractMessageId(JSON.stringify(events))).toBe(messageId);
    expect(fullExtractMessageId(JSON.stringify(events))).toBe(messageId);

    const parsed = parseSubmitTxResponse(
      JSON.stringify({
        id: "tx-1",
        status: "accepted",
        events,
        receipt: { result: "ok" },
        tx_number: "42",
      }),
    );
    expect(parsed.id).toBe("tx-1");
    expect(parsed.txNumber).toBe(42n);
    expect(parsed.messageId).toBe(messageId);
  });

  test("single-flight init deduplicates concurrent calls and retries after error", async () => {
    let calls = 0;
    const init = createSingleFlightInit(async () => {
      calls += 1;
      if (calls === 1) throw new Error("network down");
      await Promise.resolve();
      return "ok";
    });

    await expect(init()).rejects.toThrow("network down");
    expect(calls).toBe(1);

    const [a, b] = await Promise.all([init(), init()]);
    expect(a).toBe("ok");
    expect(b).toBe("ok");
    expect(calls).toBe(2);
  });

  test("offline schema validation, encoding parity with full pkg, and stale chain_hash refresh", async () => {
    const schemaJson = loadBuildTxSchemaFile(CHAIN_HASH_HEX);
    const refreshedJson = loadBuildTxSchemaFile("22".repeat(32));

    const fullCtx = FullTxContext.fromSchemaJson(schemaJson);
    const txCtx = TxContext.fromSchemaJson(schemaJson);
    expect(txCtx.chainId()).toBe(fullCtx.chainId());
    expect(txCtx.chainName()).toBe(fullCtx.chainName());
    expect(Array.from(txCtx.chainHash())).toEqual(Array.from(fullCtx.chainHash()));

    // Verify Rust pre-trimmed schema rejects modified selected variant.
    const mutated = JSON.parse(schemaJson) as {
      schema: { types: Array<{ Enum?: { type_name: string; variants: Array<{ name: string; discriminant: number }> } }> };
    };
    const userAction = mutated.schema.types.find((t) => t.Enum?.type_name === "UserAction");
    const placeOrders = userAction?.Enum?.variants.find((v) => v.name === "PlaceOrders");
    if (!placeOrders) throw new Error("missing PlaceOrders variant in schema");
    placeOrders.discriminant = 250;
    expect(() =>
      TxContext.fromSchemaJson(JSON.stringify(mutated), ["PlaceOrders"]),
    ).toThrow(/Schema outdated/i);

    // Byte-for-byte parity between pkg-tx and pkg.
    const placeOrdersArgs = {
      marketId: 0,
      orders: [{
        price: "50000.25",
        size: "0.1",
        side: "Bid" as const,
        orderType: "Limit" as const,
        reduceOnly: false,
      }],
      replace: false,
    };
    const fullUnsigned = FullTransaction.builder()
      .callMessage(FullUser.placeOrders(placeOrdersArgs))
      .window(123456n)
      .buildUnsignedWithContext(fullCtx);

    const txUnsigned = Transaction.builder()
      .callMessage(User.placeOrders(placeOrdersArgs))
      .window(123456n)
      .buildUnsigned(txCtx);

    expect(Array.from(txUnsigned.toMessageBytes())).toEqual(
      Array.from(fullUnsigned.toMessageBytes()),
    );
    expect(Array.from(txUnsigned.toLedgerSignableBytes(PUBKEY))).toEqual(
      Array.from(fullUnsigned.toLedgerSignableBytes(PUBKEY)),
    );

    let submits = 0;
    const mockFetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/rollup/schema")) {
        return new Response(refreshedJson, { status: 200 });
      }
      submits += 1;
      if (submits === 1) {
        return new Response(
          JSON.stringify({ status: 400, message: "chain_hash mismatch" }),
          { status: 400 },
        );
      }
      return new Response(
        JSON.stringify({ id: "tx-9", status: "accepted", events: [] }),
        { status: 200 },
      );
    });

    const client = await createTxClient({
      baseUrl: "https://example.invalid",
      schemaJson,
      fetch: mockFetch,
    });
    const prepared = client.prepareTransaction(
      User.placeOrders(placeOrdersArgs),
      { window: 123456n },
    );
    expect(Array.from(prepared.messageBytes)).toEqual(
      Array.from(fullUnsigned.toMessageBytes()),
    );
    expect(prepared.encodeOffchain(SIGNATURE, PUBKEY)).toBe(
      FullSolanaOffchainTransaction.fromParts(
        FullTransaction.builder()
          .callMessage(FullUser.placeOrders(placeOrdersArgs))
          .window(123456n)
          .buildUnsignedWithContext(fullCtx),
        SIGNATURE,
        PUBKEY,
      ).toBase64(),
    );
    expect(prepared.encodeLedger(PUBKEY, SIGNATURE)).toBe(
      FullSolanaLedgerTransaction.fromParts(
        FullTransaction.builder()
          .callMessage(FullUser.placeOrders(placeOrdersArgs))
          .window(123456n)
          .buildUnsignedWithContext(fullCtx),
        PUBKEY,
        SIGNATURE,
      ).toBase64(),
    );

    try {
      await client.submitOffchainBody(prepared.encodeOffchain(SIGNATURE, PUBKEY));
      throw new Error("expected outdated error");
    } catch (err) {
      expect(err).toBeInstanceOf(BulletSdkError);
      expect((err as InstanceType<typeof BulletSdkError>).is("validation")).toBe(true);
    }
    expect(Array.from(client.chainHash)).toEqual(Array.from(new Uint8Array(32).fill(0x22)));

    const ok = await client.submitOffchainBody(prepared.encodeOffchain(SIGNATURE, PUBKEY));
    expect(ok.id).toBe("tx-9");

    client.dispose();
    client.dispose();
    if (typeof Symbol.dispose === "symbol") {
      client[Symbol.dispose]();
    }
  });

  test("default init() is exported as an isomorphic no-op on Node entrypoints", async () => {
    expect(typeof fullInit).toBe("function");
    expect(typeof txPkg.default).toBe("function");
    await expect(fullInit()).resolves.toBeDefined();
    await expect(txPkg.default()).resolves.toBeDefined();
  });

  test("parseSubmitTxResponse rejects unsafe numeric integers", () => {
    expect(() =>
      parseSubmitTxResponse(
        JSON.stringify({
          id: "tx-unsafe",
          status: "accepted",
          events: [],
          tx_number: Number.MAX_SAFE_INTEGER + 2,
        }),
      ),
    ).toThrow(/expected integer for tx_number/i);
  });

  test("createTxClient enforces timeout when AbortSignal.any is unavailable", async () => {
    const schemaJson = loadBuildTxSchemaFile(CHAIN_HASH_HEX);
    const originalAny = AbortSignal.any;
    Object.defineProperty(AbortSignal, "any", {
      value: undefined,
      configurable: true,
      writable: true,
    });
    try {
      const mockFetch = vi.fn(
        (_input: RequestInfo | URL, init?: RequestInit) =>
          new Promise<Response>((_resolve, reject) => {
            init?.signal?.addEventListener(
              "abort",
              () => reject(init.signal?.reason ?? new Error("aborted")),
              { once: true },
            );
          }),
      );
      const client = await createTxClient({
        baseUrl: "https://example.invalid",
        schemaJson,
        fetch: mockFetch,
        timeoutMs: 25,
      });
      const callerController = new AbortController();
      await expect(
        client.submitOffchainBody("AA==", { signal: callerController.signal }),
      ).rejects.toMatchObject({ kind: "http" });
      client.dispose();
    } finally {
      Object.defineProperty(AbortSignal, "any", {
        value: originalAny,
        configurable: true,
        writable: true,
      });
    }
  });
});
