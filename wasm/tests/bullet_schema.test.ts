/**
 * Tests for bullet_schema codegen: namespace factories, plain-object args, and string union enums.
 *
 * These test the CallMessage factory codegen from `wasm/codegen/bullet_schema/`.
 */

import {
  Admin,
  BulletSdkError,
  Keeper,
  Public,
  User,
  Vault,
  Warp,
} from "../pkg/node";
import type {
  AmendOrderArgs,
  BackstopLiquidatePerpPositionArgs,
  BackstopLiquidatePerpPositionArgsV1,
  BalanceBucket,
  CancelOrderArgs,
  CreateVaultArgs,
  DegenAction,
  InitAssetInfoArgsV1,
  MarkPriceUpdateArgs,
  NewOrderArgs,
  NewTriggerOrderArgs,
  NewTwapOrderArgs,
  OraclePriceUpdateArgs,
  OraclePriceUpdateWithPythProofArgs,
  OrderType,
  Side,
  StrategicDepositorCap,
  Tpsl,
  TpslPair,
  TriggerDirection,
  TriggerPriceCondition,
  UpdateAssetInfoArgsV1,
  UpdateGlobalConfigArgsV1,
  UpdateVaultConfigArgs,
  UpdateVaultConfigArgsV1,
  VaultDepositPolicyArgs,
} from "../pkg/node";

const textEncoder = new TextEncoder();
const PYTH_PRIMARY_WITHOUT_QUOTE = textEncoder.encode("pyth-primary-no-quote-v1");
const PYTH_PRIMARY_WITH_QUOTE = textEncoder.encode("pyth-primary-with-quote-v1");
const PYTH_QUOTE = textEncoder.encode("pyth-quote-v1");

const ADDRESS = "11111111111111111111111111111111";

const tp = (): Tpsl => ({
  orderPrice: "55000.0",
  triggerPrice: "54000.0",
  priceCondition: "Mark",
  orderType: "Limit",
});
const sl = (): Tpsl => ({
  orderPrice: "45000.0",
  triggerPrice: "46000.0",
  priceCondition: "Oracle",
  orderType: "ImmediateOrCancel",
});
const limitBuy = (): NewOrderArgs => ({
  price: "51000.0",
  size: "0.1",
  side: "Bid",
  orderType: "Limit",
  reduceOnly: false,
});
const amendArgs = (): AmendOrderArgs => ({
  cancel: { orderId: 100n },
  place: limitBuy(),
});
const nowMicros = () => BigInt(Date.now()) * 1000n;

function expectValidationError(fn: () => unknown): BulletSdkError {
  try {
    fn();
  } catch (err: unknown) {
    expect(err).toBeInstanceOf(BulletSdkError);
    const sdkErr = err as BulletSdkError;
    expect(sdkErr.is("validation")).toBe(true);
    return sdkErr;
  }
  throw new Error("expected BulletSdkError with kind 'validation'");
}

describe("namespace modules exist", () => {
  test.each<[string, object, string[]]>([
    ["User", User, [
      "deposit", "withdraw", "placeOrders", "cancelOrders", "amendOrders",
      "createTriggerOrders", "createTwapOrder", "cancelTwapOrder", "createPositionTpsl",
      "delegateUser", "createVault", "depositToVault", "delegateUserV2", "revokeDelegationV1",
    ]],
    ["Public", Public, [
      "applyFunding", "liquidatePerpPositions", "executeTriggerOrders",
      "accrueBorrowLendInterest", "executeTwapOrders", "activateTwapOrders",
    ]],
    ["Admin", Admin, [
      "initPerpMarket", "updatePerpMarket", "initAssetInfoV1", "updateAssetInfoV1",
      "haltPerpMarket", "cancelOrders", "cancelTriggerOrders", "updateGlobalConfigV1",
      "updateAdmin", "deposit",
    ]],
    ["Keeper", Keeper, [
      "updateOraclePrices", "updateOraclePricesWithPythProofs", "updateMarkPrices",
      "updateFunding", "updateUserFeeTier",
    ]],
    ["Vault", Vault, [
      "updateVaultConfig", "updateVaultConfigV1", "processWithdrawalQueue",
      "whitelistDepositor", "delegateVaultUser", "setDepositPolicy",
    ]],
    ["Warp", Warp, ["transferRemote"]],
  ])("%s namespace has its methods", (_name, namespace, methods) => {
    for (const method of methods) {
      expect(typeof (namespace as Record<string, unknown>)[method], method).toBe("function");
    }
  });
});

describe("string literal union types", () => {
  test("union values compile and are accepted by factories", () => {
    const sides: Side[] = ["Bid", "Ask"];
    const orderTypes: OrderType[] = [
      "Limit", "PostOnly", "FillOrKill", "ImmediateOrCancel", "PostOnlySlide", "PostOnlyFront",
    ];
    const directions: TriggerDirection[] = ["GreaterThanOrEqual", "LessThanOrEqual"];
    const conditions: TriggerPriceCondition[] = ["Mark", "Oracle", "LastTrade"];
    expect(sides).toHaveLength(2);
    expect(orderTypes).toHaveLength(6);
    expect(directions).toHaveLength(2);
    expect(conditions).toHaveLength(3);
  });
});

describe("DegenAction", () => {
  test("discriminated union produces typed degen trade messages", () => {
    const open: DegenAction = {
      type: "open",
      size: "5",
      side: "Bid",
      amountToTransfer: "10",
    };
    expect(User.degenTrade({ marketId: 7, action: open })).toBeDefined();

    const close: DegenAction = { type: "close" };
    expect(User.degenTrade({ marketId: 7, action: close, subAccountIndex: 2 })).toBeDefined();
  });

  test("open validates decimal inputs and rejects unknown fields", () => {
    expect(() =>
      User.degenTrade({
        marketId: 7,
        action: { type: "open", size: "invalid", side: "Bid", amountToTransfer: "10" },
      }),
    ).toThrow();
    expect(() =>
      User.degenTrade({
        marketId: 7,
        action: { type: "open", size: "5", side: "Bid", amountToTransfer: "invalid" },
      }),
    ).toThrow();
    expectValidationError(() =>
      User.degenTrade({
        marketId: 7,
        action: {
          type: "open",
          size: "5",
          side: "Bid",
          amountToTransfer: "10",
          extra: 1,
        } as unknown as DegenAction,
      }),
    );
    expectValidationError(() =>
      User.degenTrade({
        marketId: 7,
        action: { type: "close", extra: 1 } as unknown as DegenAction,
      }),
    );
  });
});

// Each row must cross the wasm boundary without throwing.
describe("factories accept plain objects and string unions", () => {
  test.each<[string, () => unknown]>([
    // Simple factory methods.
    ["User.deposit", () => User.deposit({ assetId: 0, amount: "100.0" })],
    ["User.withdraw", () => User.withdraw({ assetId: 0, amount: "50.5" })],
    ["User.transfer — bank to cross", () => User.transfer({
      from: { balance: { type: "bank" } satisfies BalanceBucket },
      to: { balance: { type: "cross" } satisfies BalanceBucket, subAccountIndex: 2 },
      assetId: 0,
      amount: "10.5",
      memo: "",
    })],
    ["User.transfer — spot to iso", () => User.transfer({
      from: { balance: { type: "spot" } satisfies BalanceBucket },
      to: { balance: { type: "iso", marketId: 42 } satisfies BalanceBucket },
      assetId: 0,
      amount: "5.25",
      memo: "",
    })],
    ["User.createSubAccount", () => User.createSubAccount({ index: 1 })],
    ["User.cancelMarketOrders", () => User.cancelMarketOrders({ marketId: 0 })],
    ["User.cancelAllOrders — omitted", () => User.cancelAllOrders()],
    ["User.cancelAllOrders — empty object", () => User.cancelAllOrders({})],
    ["User.cancelAllOrders — with subAccountIndex", () => User.cancelAllOrders({ subAccountIndex: 1 })],
    ["User.delegateUser", () => User.delegateUser({ delegate: ADDRESS, name: "my-delegate" })],
    ["User.delegateUserV2 — bigint expiresAt", () => User.delegateUserV2({
      delegate: ADDRESS,
      name: "my-delegate",
      flags: 7,
      subAccountIndex: 2,
      expiresAt: 1_700_000_000_000_000n,
    })],
    ["User.delegateUserV2 — safe number expiresAt", () => User.delegateUserV2({
      delegate: ADDRESS,
      name: "my-delegate",
      flags: 7,
      subAccountIndex: 2,
      expiresAt: 1_700_000_000_000_000,
    })],
    ["User.revokeDelegationV1", () => User.revokeDelegationV1({
      delegate: ADDRESS,
      subAccountIndex: 2,
    })],
    ["User.cancelQueuedWithdrawalV1 — one", () => User.cancelQueuedWithdrawalV1({
      vaultAddress: ADDRESS,
      withdrawalTimestamp: 1_700_000_000_000_000n,
    })],
    ["User.cancelQueuedWithdrawalV1 — all", () => User.cancelQueuedWithdrawalV1({
      vaultAddress: ADDRESS,
    })],
    ["Warp.transferRemote", () => Warp.transferRemote({
      warpRoute: `0x${"11".repeat(32)}`,
      amount: "12345678901234567890",
      destinationDomain: 1234,
      gasPaymentLimit: "400000",
      recipient: `0x${"22".repeat(32)}`,
      relayer: ADDRESS,
    })],
    ["Public.applyFunding", () => Public.applyFunding({ addresses: [] })],
    ["Public.accrueBorrowLendInterest", () => Public.accrueBorrowLendInterest()],
    ["Public.executeTriggerOrders", () => Public.executeTriggerOrders({ marketId: 0 })],
    ["Admin.haltPerpMarket", () => Admin.haltPerpMarket({
      marketId: 0,
      settlementPrice: "50000.0",
    })],
    ["Admin.unhaltPerpMarket", () => Admin.unhaltPerpMarket({ marketId: 0 })],
    ["Keeper.updateFunding", () => Keeper.updateFunding({ marketIds: [0, 1, 2] })],
    // Array and nested object params.
    ["User.placeOrders — bigint and number clientOrderId", () => User.placeOrders({
      marketId: 0,
      orders: [
        { price: "50000.0", size: "0.1", side: "Bid", orderType: "Limit", reduceOnly: false },
        {
          price: "49000.0",
          size: "0.2",
          side: "Ask",
          orderType: "PostOnly",
          reduceOnly: true,
          clientOrderId: 42n,
        },
        {
          price: "48000.0",
          size: "0.3",
          side: "Bid",
          orderType: "Limit",
          reduceOnly: false,
          clientOrderId: 43,
        },
      ],
      replace: false,
    })],
    ["User.placeOrders — empty array", () => User.placeOrders({
      marketId: 0,
      orders: [],
      replace: false,
    })],
    ["User.cancelOrders — orderId and clientOrderId", () => User.cancelOrders({
      marketId: 0,
      orders: [
        { orderId: 100n } satisfies CancelOrderArgs,
        { clientOrderId: 200 } satisfies CancelOrderArgs,
      ],
    })],
    ["User.amendOrders", () => User.amendOrders({ marketId: 0, orders: [amendArgs()] })],
    ["User.createTriggerOrders", () => User.createTriggerOrders({
      marketId: 0,
      triggerOrders: [{
        side: "Bid",
        orderPrice: "50000.0",
        triggerPrice: "49000.0",
        triggerDirection: "LessThanOrEqual",
        priceCondition: "Mark",
        orderType: "Limit",
        size: "0.5",
      } satisfies NewTriggerOrderArgs],
    })],
    ["User.backstopLiquidatePerpPositionsV1", () => User.backstopLiquidatePerpPositionsV1({
      address: ADDRESS,
      positions: [{
        marketId: 0,
        size: "1.0",
        liquidatorSide: "Bid",
        takeoverPrice: "99.5",
      } satisfies BackstopLiquidatePerpPositionArgsV1],
      subAccountIndex: 2,
    })],
    ["BackstopLiquidatePerpPositionArgs", () => User.backstopLiquidatePerpPositions({
      address: ADDRESS,
      positions: [{ marketId: 0, size: "1.0" } satisfies BackstopLiquidatePerpPositionArgs],
    })],
    ["User.createVault", () => User.createVault({
      name: "My Vault",
      description: "Test vault",
      leader: ADDRESS,
      depositAssetIds: [0],
      withdrawAssetId: 0,
      withdrawLockupPeriodHours: 24,
      whitelistDeposits: false,
      profitSharePercentage: 10,
      withdrawalFeeBps: 0,
      depositLimit: "1000000",
    } satisfies CreateVaultArgs)],
    ["Admin.initAssetInfoV1", () => Admin.initAssetInfoV1({
      assetId: 1,
      assetName: "USDC",
      decimals: 6,
      withdrawFee: "0.01",
      tokenId: "USDC",
      pythLazerFeedId: 101,
      pythLazerQuoteFeedId: 102,
    } satisfies InitAssetInfoArgsV1)],
    ["Admin.updateAssetInfoV1", () => Admin.updateAssetInfoV1({
      assetId: 1,
      withdrawFee: "0.02",
      pythLazerFeedId: 201,
      pythLazerQuoteFeedId: 202,
    } satisfies UpdateAssetInfoArgsV1)],
    ["Admin.updateGlobalConfigV1 with trusted signers JSON", () => {
      const signer = Array.from({ length: 32 }, (_, i) => i);
      return Admin.updateGlobalConfigV1({
        pythLazerTrustedSigners: JSON.stringify([signer]),
      } satisfies UpdateGlobalConfigArgsV1);
    }],
    ["Keeper.updateOraclePrices", () => Keeper.updateOraclePrices({
      prices: [
        { assetId: 0, oraclePrice: "50000.0" } satisfies OraclePriceUpdateArgs,
        { assetId: 1, oraclePrice: "3000.0" } satisfies OraclePriceUpdateArgs,
      ],
      publishTimestamp: nowMicros(),
    })],
    ["Keeper.updateOraclePricesWithPythProofs — without quote", () =>
      Keeper.updateOraclePricesWithPythProofs({
        prices: [{
          assetId: 0,
          primaryMessage: PYTH_PRIMARY_WITHOUT_QUOTE,
        } satisfies OraclePriceUpdateWithPythProofArgs],
        publishTimestamp: nowMicros(),
      }),
    ],
    ["Keeper.updateOraclePricesWithPythProofs — with quote", () =>
      Keeper.updateOraclePricesWithPythProofs({
        prices: [{
          assetId: 1,
          primaryMessage: PYTH_PRIMARY_WITH_QUOTE,
          quoteMessage: PYTH_QUOTE,
        } satisfies OraclePriceUpdateWithPythProofArgs],
        publishTimestamp: nowMicros(),
      }),
    ],
    ["Keeper.updateMarkPrices", () => Keeper.updateMarkPrices({
      prices: [{
        marketId: 0,
        medianCexPrice: "50000.0",
        diffEma: "0.001",
      } satisfies MarkPriceUpdateArgs],
      publishTimestamp: nowMicros(),
    })],
    // Direct struct params.
    ["User.createPositionTpsl", () => User.createPositionTpsl({
      marketId: 0,
      tpslPair: { tp: tp(), sl: sl() } satisfies TpslPair,
    })],
    ["User.createTwapOrder", () => User.createTwapOrder({
      marketId: 0,
      twapOrderArgs: {
        side: "Bid",
        totalSize: "100.0",
        reduceOnly: false,
        totalDurationSeconds: 3600n,
      } satisfies NewTwapOrderArgs,
    })],
    ["Vault.updateVaultConfig", () => Vault.updateVaultConfig({
      vaultAddress: ADDRESS,
      args: {
        depositLimit: "1000.0",
        withdrawLockupPeriodHours: 24,
        profitSharePercentage: 10,
      } satisfies UpdateVaultConfigArgs,
    })],
    ["Vault.updateVaultConfigV1 with withdrawal fee", () => Vault.updateVaultConfigV1({
      vaultAddress: ADDRESS,
      args: {
        depositLimit: "1000.0",
        withdrawLockupPeriodHours: 24,
        profitSharePercentage: 10,
        withdrawalFeeBps: 5,
      } satisfies UpdateVaultConfigArgsV1,
    })],
    ["Vault.updateVaultConfigV1 with all fields omitted", () => Vault.updateVaultConfigV1({
      vaultAddress: ADDRESS,
      args: {},
    })],
    ["Vault.setDepositPolicy with empty strategic caps", () => Vault.setDepositPolicy({
      vaultAddress: ADDRESS,
      policy: {
        defaultUserDepositCap: "1000.0",
        strategicCaps: [],
      } satisfies VaultDepositPolicyArgs,
    })],
    ["Vault.setDepositPolicy with strategic caps", () => Vault.setDepositPolicy({
      vaultAddress: ADDRESS,
      policy: {
        defaultUserDepositCap: "1000.0",
        strategicCaps: [{ userAddress: ADDRESS, cap: "50000.0" } satisfies StrategicDepositorCap],
      },
    })],
    ["Vault.setDepositPolicy clearing with null", () => Vault.setDepositPolicy({
      vaultAddress: ADDRESS,
      policy: null,
    })],
    ["Vault.setDepositPolicy clearing with undefined", () => Vault.setDepositPolicy({
      vaultAddress: ADDRESS,
    })],
    // Same method names in different namespaces, with different signatures.
    ["Admin.deposit", () => Admin.deposit({
      userAddress: ADDRESS,
      assetId: 0,
      amount: "100.0",
    })],
    ["Admin.cancelOrders", () => Admin.cancelOrders({ cancels: `[[0, 1, "${ADDRESS}"]]` })],
    ["Admin.cancelTriggerOrders", () => Admin.cancelTriggerOrders({
      cancels: `[[0, 1, "${ADDRESS}"]]`,
    })],
  ])("%s", (_name, build) => {
    expect(build()).toBeDefined();
  });
});

describe("runtime validation rejects invalid inputs", () => {
  test("rejects unknown fields at top level", () => {
    const err = expectValidationError(() =>
      User.placeOrders({
        marketId: 0,
        orders: [],
        replace: false,
        extra: true,
      } as never),
    );
    expect(err.message).toMatch(/unknown field `extra`/);
  });

  test("rejects unknown fields nested inside NewOrderArgs", () => {
    const err = expectValidationError(() =>
      User.placeOrders({
        marketId: 0,
        orders: [{
          price: "50000.0",
          size: "0.1",
          side: "Bid",
          orderType: "Limit",
          reduceOnly: false,
          clientOrdrId: 42n,
        }],
        replace: false,
      } as never),
    );
    expect(err.message).toMatch(/unknown field `clientOrdrId`/);
  });

  test("rejects unknown fields nested inside VaultDepositPolicyArgs", () => {
    const err = expectValidationError(() =>
      Vault.setDepositPolicy({
        vaultAddress: ADDRESS,
        policy: {
          defaultUserDepositCap: "1000.0",
          strategicCaps: [{ userAddress: ADDRESS, cap: "50000.0", extra: 1 }],
        },
      } as never),
    );
    expect(err.message).toMatch(/unknown field `extra`/);
  });

  test("rejects invalid enum string with validation error", () => {
    expectValidationError(() =>
      User.placeOrders({
        marketId: 0,
        orders: [{
          price: "50000.0",
          size: "0.1",
          side: "Invalid",
          orderType: "Limit",
          reduceOnly: false,
        }],
        replace: false,
      } as never),
    );
  });

  test("Warp.transferRemote rejects ambiguous relayer tags with validation error", () => {
    const err = expectValidationError(() => Warp.transferRemote({
      warpRoute: `0x${"11".repeat(32)}`,
      amount: "12345678901234567890",
      destinationDomain: 1234,
      gasPaymentLimit: "400000",
      recipient: `0x${"22".repeat(32)}`,
      relayer: {
        Standard: ADDRESS,
        Vm: `0x${"33".repeat(32)}`,
      },
    }));
    expect(err.message).toMatch(/either Standard or Vm/i);
  });

  test("Warp.transferRemote rejects unknown top-level and relayer keys with validation error", () => {
    const topErr = expectValidationError(() =>
      Warp.transferRemote({
        warpRoute: `0x${"11".repeat(32)}`,
        amount: "1000000",
        destinationDomain: 1234,
        gasPaymentLimit: "400000",
        recipient: `0x${"22".repeat(32)}`,
        extraField: true,
      } as unknown as Parameters<typeof Warp.transferRemote>[0]),
    );
    expect(topErr.message).toMatch(/unknown field `extraField` in WarpTransferRemoteArgs/);

    const relayerErr = expectValidationError(() =>
      Warp.transferRemote({
        warpRoute: `0x${"11".repeat(32)}`,
        amount: "1000000",
        destinationDomain: 1234,
        gasPaymentLimit: "400000",
        recipient: `0x${"22".repeat(32)}`,
        relayer: { bogus: ADDRESS },
      } as unknown as Parameters<typeof Warp.transferRemote>[0]),
    );
    expect(relayerErr.message).toMatch(/unknown field `bogus` in WarpTransferRemoteArgs\.relayer/);
  });

  test("degen open rejects zero size with validation error", () => {
    expectValidationError(() =>
      User.degenTrade({
        marketId: 7,
        action: { type: "open", size: "0", side: "Bid", amountToTransfer: "10" },
      }),
    );
  });

  test("invalid decimal rejects with validation error", () => {
    expectValidationError(() => User.deposit({ assetId: 0, amount: "not-a-number" }));
  });

  test("invalid address rejects with validation error", () => {
    expectValidationError(() => User.delegateUser({ delegate: "bad-addr", name: "test" }));
  });

  test("User.transfer rejects unexpected marketId on non-Iso BalanceBucket", () => {
    const err = expectValidationError(() =>
      User.transfer({
        from: { balance: { type: "cross", marketId: 0 } },
        to: { balance: { type: "bank" } },
        assetId: 0,
        amount: "1.0",
        memo: "",
      } as never),
    );
    expect(err.message).toMatch(/unknown field `marketId`/);
  });

  test("User.transfer rejects invalid Iso marketId", () => {
    const err = expectValidationError(() =>
      User.transfer({
        from: { balance: { type: "cross" } },
        to: { balance: { type: "iso", marketId: 1.5 } },
        assetId: 0,
        amount: "1.0",
        memo: "",
      }),
    );
    expect(err.message).toMatch(/whole number/);
  });

  test("User.transfer rejects unknown field on Iso BalanceBucket", () => {
    const err = expectValidationError(() =>
      User.transfer({
        from: { balance: { type: "cross" } },
        to: { balance: { type: "iso", marketId: 1, extra: true } },
        assetId: 0,
        amount: "1.0",
        memo: "",
      } as never),
    );
    expect(err.message).toMatch(/unknown field `extra`/);
  });
});
