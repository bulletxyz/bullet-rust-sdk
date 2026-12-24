/**
 * Tests for the fast-bridge deposit memo encoder.
 *
 * The byte layout is the contract between this encoder and the fast-bridge
 * operator's decoder. The same layout is pinned on the Rust side; if the two ever
 * disagreed, the operator would read these bytes as malformed and quietly credit
 * the depositor instead of the person they named.
 *
 * Layout: version(1) | toAddress(32) | Option<u8> subAccountIndex | balance bucket |
 *         u16 marketId little-endian (Iso only)
 */

import { BulletSdkError, Keypair, encodeFastBridgeMemo } from "../pkg/node";
import type { BalanceBucket, FastBridgeBalanceBucket } from "../pkg/node";

// A real address, so the base58 decode under test is exercised rather than stubbed.
const RECIPIENT = Keypair.fromBytes(new Uint8Array(32).fill(7)).address();
const RECIPIENT_BYTES = new Uint8Array(
  Keypair.fromBytes(new Uint8Array(32).fill(7)).publicKey(),
);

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

test('encodes version, address and a master-account bank destination', () => {
  const memo = encodeFastBridgeMemo({
    toAddress: RECIPIENT,
    balance: { type: 'bank' },
  });

  expect(memo.length).toBe(1 + 32 + 1 + 1);
  expect(memo[0]).toBe(1); // the V1 discriminant is the version byte
  expect(Array.from(memo.slice(1, 33))).toEqual(Array.from(RECIPIENT_BYTES));
  expect(memo[33]).toBe(0); // Option::None
  expect(memo[34]).toBe(0); // BalanceBucket::Bank
});

test('encodes a sub-account index as Option::Some', () => {
  const memo = encodeFastBridgeMemo({
    toAddress: RECIPIENT,
    subAccountIndex: 3,
    balance: { type: 'cross' },
  });

  expect(memo.length).toBe(1 + 32 + 2 + 1);
  expect(memo[33]).toBe(1); // Option::Some
  expect(memo[34]).toBe(3); // the index
  expect(memo[35]).toBe(1); // BalanceBucket::Cross
});

test('treats an explicit null sub-account index as the master account', () => {
  const memo = encodeFastBridgeMemo({
    toAddress: RECIPIENT,
    subAccountIndex: null,
    balance: { type: 'cross' },
  });

  expect(memo.length).toBe(1 + 32 + 1 + 1);
  expect(memo[33]).toBe(0); // Option::None
  expect(memo[34]).toBe(1); // BalanceBucket::Cross
});

test('encodes Spot as its own bucket, distinct from Bank and Cross', () => {
  const memo = encodeFastBridgeMemo({
    toAddress: RECIPIENT,
    balance: { type: 'spot' },
  });

  expect(memo.length).toBe(1 + 32 + 1 + 1);
  expect(memo[33]).toBe(0); // Option::None
  expect(memo[34]).toBe(2); // BalanceBucket::Spot
});

test('encodes an Iso market id as little-endian u16', () => {
  const memo = encodeFastBridgeMemo({
    toAddress: RECIPIENT,
    balance: { type: 'iso', marketId: 7 },
  });

  expect(memo.length).toBe(1 + 32 + 1 + 3);
  expect(memo[33]).toBe(0); // Option::None
  expect(memo[34]).toBe(3); // BalanceBucket::Iso
  expect(memo[35]).toBe(7); // market id, low byte first
  expect(memo[36]).toBe(0);
});

test('rejects an Iso destination without a market id', () => {
  expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      balance: { type: 'iso' } as unknown as FastBridgeBalanceBucket,
    }),
  );
});

test.each(['bank', 'cross', 'spot'] as const)(
  'rejects a market id given with the non-Iso bucket %s',
  (type) => {
    const err = expectValidationError(() =>
      encodeFastBridgeMemo({
        toAddress: RECIPIENT,
        balance: { type, marketId: 7 } as unknown as FastBridgeBalanceBucket,
      }),
    );
    expect(err.message).toMatch(/unknown field `marketId`/);
  },
);

test('rejects market id 0 with a non-Iso bucket, like any other market', () => {
  const err = expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      balance: { type: 'cross', marketId: 0 } as unknown as FastBridgeBalanceBucket,
    }),
  );
  expect(err.message).toMatch(/unknown field `marketId`/);
});

test('rejects an explicit null market id on a non-Iso bucket', () => {
  const err = expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      balance: { type: 'cross', marketId: null } as unknown as FastBridgeBalanceBucket,
    }),
  );
  expect(err.message).toMatch(/unknown field `marketId`/);
});

test('rejects unknown top-level fields', () => {
  const err = expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      balance: { type: 'cross' },
      extra: 1,
    } as never),
  );
  expect(err.message).toMatch(/unknown field `extra`/);
});

test.each([
  { type: 'usdcBorrowLendPool' },
  { type: 'usdcPnlPool' },
  { type: 'usdcInsuranceFund' },
  { type: 'degenQueue', marketId: 1 },
] satisfies BalanceBucket[])('rejects unsupported protocol bucket %j', (balance) => {
  expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      balance: balance as unknown as FastBridgeBalanceBucket,
    }),
  );
});

test('rejects an address that is not a real address', () => {
  expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: 'not-an-address',
      balance: { type: 'bank' },
    }),
  );
});

test('rejects a sub-account index that cannot exist', () => {
  // The runtime tracks sub-accounts in a 32-bit mask, so only 0..=31 exist.
  expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      subAccountIndex: 32,
      balance: { type: 'bank' },
    }),
  );
});

test.each([
  ['NaN, as parseInt("") yields', NaN],
  ['a fraction', 3.9],
  ['a value past u32', 2 ** 32 + 3],
  ['infinity', Infinity],
  ['a negative number', -1],
])('rejects %s as a sub-account index', (_label, value) => {
  const err = expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      subAccountIndex: value,
      balance: { type: 'cross' },
    }),
  );
  expect(err.message).toMatch(/whole number/);
});

test.each([
  ['NaN', NaN],
  ['a fraction', 1.5],
  ['a value past u16', 65536],
  ['infinity', Infinity],
  ['a negative number', -1],
])('rejects %s as an Iso market id', (_label, marketId) => {
  const err = expectValidationError(() =>
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      balance: { type: 'iso', marketId },
    }),
  );
  expect(err.message).toMatch(/whole number/);
});

test('still encodes the sub-account indices at the edges of the range', () => {
  expect(
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      subAccountIndex: 0,
      balance: { type: 'cross' },
    })[34],
  ).toBe(0);
  expect(
    encodeFastBridgeMemo({
      toAddress: RECIPIENT,
      subAccountIndex: 31,
      balance: { type: 'cross' },
    })[34],
  ).toBe(31);
});
