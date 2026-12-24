# @bulletxyz/sdk-wasm

`degenResult` messages include decimal-string `roiPercent`, the bonus-inclusive realized PnL
divided by the original wager and multiplied by 100. `"120"` represents 120% ROI.
`wager` is the original committed USDC margin, also encoded as a decimal string.
Both fields are omitted when messages come from older servers; check for their presence before use.

WebAssembly bindings for the [Bullet](https://bullet.xyz) trading API. Works in Node.js, browsers, and Deno.

## Install

```bash
npm install @bulletxyz/sdk-wasm
```

## Quick Start

```typescript
import { Client, Keypair, Transaction, User } from '@bulletxyz/sdk-wasm';

const keypair = Keypair.fromHex('your-private-key');
const client = await Client.builder()
    .network('mainnet')
    .keypair(keypair)
    .build();

const marketId = client.marketId('BTC-USD');
if (marketId === undefined) throw new Error('unknown market');
const response = await Transaction.builder()
    .callMessage(User.placeOrders({
        marketId,
        orders: [{ price: '50000.0', size: '0.1', side: 'Bid', orderType: 'Limit', reduceOnly: false }],
        replace: false,
    }))
    .send(client);
```

For market data without a signer, use `await Client.mainnet()` and typed REST
methods such as `client.tickerPrice('BTC-USD')`. `client.nativeExchangeInfo()` includes
spot and perpetual trading rules; `client.exchangeInfo()` lists futures only.

### Degen trading

Use the discriminated `DegenAction` union to open or close a degen position. The
action is passed directly into the generated call message as a plain object.

`{ type: 'open', ... }` queues an open against the market's degen vault: `'Bid'` opens a long
and `'Ask'` opens a short. It fills at the Degen price of a later run, never
through the orderbook, so no price is given. The size must be non-zero and
aligned to the market's lot size. `amountToTransfer` is the margin, at least
1 USDC, taken from the cross balance when the open is queued and returned if the
entry expires unfilled. `{ type: 'close' }` queues a close that settles at the Degen price
of a later run; it is rejected until the minimum hold (`degenConfig()`) is over.

Follow the queue and the position with `degenPositions(address)` and the Degen
WebSocket topics below.

```typescript
import { User } from '@bulletxyz/sdk-wasm';

const open = User.degenTrade({
    marketId: 7,
    action: { type: 'open', size: '5', side: 'Bid', amountToTransfer: '10' },
});

const close = User.degenTrade({
    marketId: 7,
    action: { type: 'close' },
    subAccountIndex: 2,
});
```

## API Reference

### Client

Use `Client.mainnet()`, `Client.connect(networkOrUrl)`, or the builder shown above.
The installed package's TypeScript declarations describe all methods and parameters.
`client.cancelAndPlaceOrders(marketId, cancels, places, expiryTimestamp?, subAccountIndex?)`
cancels and places orders in one signed transaction. `places` must not be empty.

By default the client validates every exchange call-message group against the
server schema at connection. `.userActions(['PlaceOrders', 'CancelOrders'])`
limits validation to those user actions and rejects other actions before signing.
Builder settings supply signing defaults; transaction builders can override them.

Use `.endpoint(url)` to target an alternate host while keeping the network's
auth domain (for example `Client.builder().network(Network.Mainnet).endpoint('https://tradingapi-algo.bullet.xyz').keypair(keypair).build()`).
When a keypair is configured, REST requests automatically attach a cached
`Authorization: Bullet ...` header that refreshes before expiry; `client.authHeader()`
exposes the current value. Native Rust WebSockets attach it on connect and reconnect;
browser WebSockets cannot send custom upgrade headers.

When trading with a delegate keypair, pass `.masterAddress(address)` so
`client.accountAddress()` and account read helpers (`myOpenOrders`, `myAccount`,
`myBalances`, `myPositionRisk`, `myUserTrades`) target the master account.
If `masterAddress` is unset, `await client.resolveAccountAddress()` queries
`GET /api/v1/delegateOf` for the signer and falls back to the signer address when
it is not a delegate.

`client.symbols()`, `client.symbolInfo(symbol)`, and `client.symbolInfoById(marketId)`
include `Decimal` filter getters: `tickSize`, `minPrice`, `maxPrice`, `stepSize`,
`minQty`, and `maxQty` (`undefined` when absent or unbounded/`0` in the raw filter).

### Slim offline subpath (`@bulletxyz/sdk-wasm/tx`)

Browser apps that already talk to the Trading API via `fetch` can import
`@bulletxyz/sdk-wasm/tx` instead of the full package. It omits `Client`, `Keypair`,
WebSockets, `Decimal`, and non-user/vault action groups while keeping all protocol,
schema validation, Solana encoding, memo, and vault logic in Rust; the TypeScript wrapper handles HTTP and receipt parsing.

```typescript
import { createTxClient, User } from '@bulletxyz/sdk-wasm/tx';

// Automatically runs single-flight WASM initialization in the browser.
const txClient = await createTxClient({
    baseUrl: 'https://tradingapi.bullet.xyz',
    userActions: ['PlaceOrders', 'CancelOrders'],
});

const prepared = txClient.prepareTransaction(User.placeOrders({
    marketId: 0,
    orders: [{ price: '50000.0', size: '0.1', side: 'Bid', orderType: 'Limit', reduceOnly: false }],
    replace: false,
}));
const signature = await wallet.signMessage(prepared.messageBytes);
const body = prepared.encodeOffchain(signature, wallet.publicKey.toBytes());
const receipt = await txClient.submitOffchainBody(body);
```

### Errors

Fallible WASM calls throw `BulletSdkError`, a JavaScript `Error` subclass with
standard `cause` forwarding, `err.is(kind)` type narrowing, and parseable SDK metadata.

```typescript
import { BulletSdkError } from '@bulletxyz/sdk-wasm';

try {
    await client.accountBalance(address);
} catch (err) {
    if (err instanceof BulletSdkError) {
        err.kind       // 'api' | 'http' | 'websocket' | 'validation' | ...
        err.status     // HTTP status when the API returned one
        err.details    // structured JSON details when available
        err.errorId    // server-side correlation id, when present (for support)
        err.retryable  // whether retry/backoff is reasonable
        err.message    // human-readable message
    }
}
```

### Transaction Builder

All transaction construction goes through the builder:

```typescript
// Build and send in one step
const response = await Transaction.builder()
    .callMessage(User.cancelAllOrders())
    .signer(keypair)
    .send(client);

// Build without sending
const tx = Transaction.builder()
    .callMessage(msg)
    .signer(keypair)
    .build(client);

const submitResponse = await client.sendTransaction(tx);
submitResponse.id       // transaction hash
submitResponse.status   // 'submitted' | 'processed' | ...
submitResponse.events   // LedgerEvent[]
```

### Uniqueness (replay protection)

Every transaction carries a uniqueness value. By default the SDK uses
**window-based** uniqueness from a per-client counter that tracks the
millisecond unix timestamp and increments per transaction — a monotonic,
duplicate-free value that needs no chain round-trip and tolerates many
in-flight transactions.

Override it with any one of `.window()`, `.generation()`, or `.nonce()` (these
set the same single uniqueness value, so the last call wins):

```typescript
const tx = Transaction.builder()
    .callMessage(msg)
    .nonce(42n)        // or .generation(n) / .window(n)
    .signer(keypair)
    .send(client);
```

### Executing as another account

By default a transaction executes as the signer's own default address. Use
`.addressOverride(address)` to execute as an account that explicitly authorised
the signer's credential (e.g. a multisig or a delegated account). The override
is signed as part of the transaction and included in both the Borsh payload
(`toBytes()`) and the Solana offchain JSON (`toMessageBytes()`). It takes a
base58 address and throws on an invalid one.

```typescript
const tx = Transaction.builder()
    .callMessage(msg)
    .addressOverride(multisigAddress) // base58 string
    .signer(memberKeypair)
    .build(client);
```

### External Signing

For hardware wallets or external signing services that can sign the standard
Borsh payload:

```typescript
// Build unsigned (chain hash is baked in)
const unsigned = Transaction.builder()
    .callMessage(User.cancelAllOrders())
    .buildUnsigned(client);

// Get signable bytes and sign externally
const signable = unsigned.toBytes();
const display = unsigned.toDisplayMessage(); // optional: show in your own confirmation UI
const signature = myExternalSigner(signable);  // 64-byte Ed25519 signature

// Assemble the signed transaction
const signed = SignedTransaction.fromParts(unsigned, signature, pubKey);
await client.sendTransaction(signed);
```

### UnsignedTransaction

Returned by `Transaction.builder().buildUnsigned(client)`. Contains the
chain hash so signable bytes can be produced without a client reference.

```typescript
unsigned.toBytes()  // Uint8Array — borsh signing payload: version byte, tx, chain hash (signable bytes)
unsigned.toDisplayMessage() // string — human-readable unsigned payload for display only
unsigned.toMessageBytes() // Uint8Array — readable JSON bytes for Solana wallets

// Inverse of toBytes(): rebuild an UnsignedTransaction from stored signable
// bytes (chain name comes from the client; mismatched chain hash is rejected).
UnsignedTransaction.fromBytes(bytes, client) // UnsignedTransaction
```

Use `fromBytes` when a coordinator (e.g. a multisig UI) persists a transaction
as its exact signable bytes and rebuilds it later for display and submission —
the rebuilt bytes are byte-identical to what was signed, so the stored bytes are
the source of truth rather than a separate JSON representation.

`fromBytes` only accepts bytes produced by this signing format. Bytes persisted
by a pre-fork SDK — which had no leading version byte — cannot be rebuilt and
are rejected with a serialization error. The network may still admit a
transaction signed over them while the environment's legacy cutoff is open
(single-signer transactions only), but rebuild those transactions from their
inputs and re-sign them to be safe.

Some external wallets display `signMessage` bytes as raw UTF-8, so `toBytes()`
can look garbled in the wallet confirmation. That is expected: those bytes are
what the network verifies. Use `toDisplayMessage()` in your app UI to show the
transaction contents before asking the wallet to sign `toBytes()`.

For external Solana wallets where the wallet confirmation should show readable
JSON, use the Solana offchain path instead. `toMessageBytes()` returns the
readable JSON payload with `chain_name`, `details.chain_hash_fragment` and
`version` as the domain fields.
`SolanaOffchainTransaction.fromParts(...)` also carries the chain hash required
by the current sequencer offchain authenticator envelope:

```typescript
const unsigned = Transaction.builder()
    .callMessage(User.cancelAllOrders())
    .buildUnsigned(client);

const message = unsigned.toMessageBytes();
const signature = await wallet.signMessage(message);
const pubKey = wallet.publicKey.toBytes(); // 32-byte Solana public key
const tx = SolanaOffchainTransaction.fromParts(unsigned, signature, pubKey);

await client.sendOffChainTransaction(tx);
```

### Signed transactions

`Transaction.builder().build(client)` and `SignedTransaction.fromParts(...)`
produce signed transactions. `toBytes()` serializes the Borsh envelope;
`toBase64()` encodes it for WebSocket submission.

`SolanaOffchainTransaction.fromParts(...)` wraps a signature over
`unsigned.toMessageBytes()`. Submit it with `client.sendOffChainTransaction(tx)`;
its `toBytes()` and `toBase64()` serialize the offchain envelope.

### Multisig

M-of-N multisig over the spec-compliant Solana offchain format (the format
Ledger hardware wallets sign). Every signer signs the same bytes; once the
threshold is met the transaction can be submitted.

```typescript
// 2-of-3 multisig. Keys are canonicalized (sorted) internally, so input
// order never matters.
const config = new MultisigConfig(2, [pubkeyA, pubkeyB, pubkeyC]);

const unsigned = Transaction.builder()
    .callMessage(User.cancelAllOrders())
    .buildUnsigned(client);

// Collect signatures — each signer signs the same signable bytes
const tx = new SolanaLedgerMultisigTransaction(unsigned, config);
const signature = await ledgerWallet.signMessage(tx.signableBytes());
tx.addSignature(pubkeyA, signature);   // validates membership + signature
// ... pass tx.signableBytes() to the other signers ...
tx.addSignature(pubkeyB, signatureB);

// Submit (throws if below threshold)
await client.sendLedgerMultisigTransaction(tx);
```

The signable bytes can also be produced without assembling a transaction:
`unsigned.toLedgerMultisigSignableBytes(config)` (preamble + JSON) and
`unsigned.toMultisigMessageBytes(config)` (JSON payload only).

### Keypair

Use `Keypair.generate()`, `Keypair.fromHex(secret)` or `Keypair.fromBytes(bytes)`.
The secret is 32 bytes; `publicKey()` returns the 32-byte Ed25519 public key and
`sign(bytes)` returns a 64-byte signature. `authToken(network, expiresAtSecs)` and
`authHeader(network, expiresAtSecs)` mint short-lived `Authorization: Bullet ...`
tokens for authenticated REST and WebSocket requests (`expiresAtSecs` is a `bigint`
Unix timestamp in seconds).

### CallMessage Factories

Generated namespaces (`User`, `Public`, `Keeper`, `Vault`, `Admin`, `Warp`)
construct call messages from plain camelCase TypeScript objects and string
literal union enums (`'Bid' | 'Ask'`, `'Limit' | 'PostOnly' | ...`). Unknown
keys on plain-object arguments (including nested arg structs and `DegenAction`)
are rejected at runtime with `BulletSdkError` (`kind: 'validation'`).
Permissionless actions still require a signed transaction. Use the installed
TypeScript declarations for factory interfaces.

`degen_queue` buckets identify protocol credit events; they cannot be used as transfer or bridge destinations.

Use `User.transfer` for balance movement. `from` and `to` are plain objects
with a discriminated `balance` bucket and optional `subAccountIndex`:

```typescript
import { User } from '@bulletxyz/sdk-wasm';

const deposit = User.transfer({
    from: { balance: { type: 'bank' } },
    to: { balance: { type: 'cross' } },
    assetId: 0,
    amount: '1000.0',
    memo: '',
});
```

`User.transfer` from your master `cross` to a vault's master `cross` is also how
you deposit into a vault — pass the vault's address in `toAddress`. It mints
shares at the vault's NAV and charges no fee.

The older `User.deposit`, `User.withdraw`, `User.createSubAccount`,
`User.depositToVault` and `User.cancelQueuedWithdrawal` factories remain for
wire compatibility, but the exchange rejects those actions.

Delegate expiry is encoded as epoch microseconds. If your app stores epoch
milliseconds, pass `BigInt(expiresAtMs) * 1000n` for `expiresAt`.

Read configured delegates with `accountConfig`:

```typescript
const config = await client.accountConfig(address);

for (const delegate of config.delegates) {
    delegate.address
    delegate.name
    delegate.flags
    delegate.expiresAt  // bigint | undefined, epoch microseconds
}
```

`deriveVaultAddress(name)` computes a vault's address from its name. See
[`examples/node/create_vault.ts`](../examples/node/create_vault.ts) for a runnable
vault example.

`User.cancelQueuedWithdrawalV1({ vaultAddress, withdrawalTimestamp? })` cancels the queued
withdrawal whose `timestamp` (from `queuedWithdrawals` on `vault`/`vaults`)
matches, or all of the sender's queued withdrawals from the vault when the
timestamp is omitted.

`deriveSubAccountAddress(master, index)` computes a sub-account's address from
its master address and index (`0-31`). A transfer into a sub-account creates it;
pass `subAccountIndex` on the destination `to` endpoint. To trade there, pass
`subAccountIndex` on order/cancel factories.
Use the derived address for reads such as `client.accountInfo(sub)`.
Out-of-range indices throw.

### Warp Bridge Withdrawals

Bridge withdrawals use a normal typed call message and the same transaction
builder path as exchange user actions:

```typescript
import { Transaction, Warp } from '@bulletxyz/sdk-wasm';

const callMsg = Warp.transferRemote({
    warpRoute: '0x...',          // bytes32 route
    amount: '1000000',
    destinationDomain: 1234,
    gasPaymentLimit: '400000',
    recipient: '0x...',          // bytes32; 20-byte EVM hex is left-padded
    relayer: null,               // or a string / { Standard: string } / { Vm: string }
});

const unsigned = Transaction.builder()
    .callMessage(callMsg)
    .buildUnsigned(client);
```

Use decimal strings for `amount` and `gasPaymentLimit` values above
`Number.MAX_SAFE_INTEGER`; unsafe JavaScript numbers are rejected to avoid
rounding token amounts before signing.

After submission, bridge responses expose the Hyperlane message id when the
Trading API includes it in transaction events:

```typescript
const response = await client.sendOffChainTransaction(tx);
response.messageId  // string | undefined
```

### WebSocket

```typescript
const ws = await client.connectWs();

// Subscribe to topics
await ws.subscribe([
    Topic.aggTrade('BTC-USD'),
    Topic.depth('ETH-USD', OrderbookDepth.D10),
    Topic.bookTicker('SOL-USD'),
    Topic.markPrice('BTC-USD'),
    Topic.degenResults('BTC-USD'),
    Topic.degenPrice('BTC-USD'),
    Topic.userDegenPositions('account-address'),
]);

// Receive messages
const msg = await ws.recv();
if (msg.type === 'orderResult') {
    console.log(msg.data.e, msg.data.results);
} else if (msg.type === 'degenPositionsChanged') {
    // Queue, fill, expiry, or settlement changed the live snapshot.
    const snapshot = await client.degenPositions('account-address');
    console.log(snapshot.positions);
} else if (msg.type === 'degenPositionCompleted') {
    console.log(msg.data.position);
} else if (msg.type === 'degenResult') {
    console.log(msg.data.size, msg.data.realizedPnl, msg.data.closeReason);
} else if (msg.type === 'degenPrice') {
    // The price Degen positions fill and settle at, one message per Degen run.
    console.log(msg.data.symbol, msg.data.run, msg.data.price);
}

// Submit orders via WebSocket (`SUBMIT`)
const tx = Transaction.builder()
    .callMessage(User.placeOrders({
        marketId: 0,
        orders: [{ price: '50000.0', size: '0.1', side: 'Bid', orderType: 'Limit', reduceOnly: false }],
        replace: false,
    }))
    .signer(keypair)
    .build(client);

await ws.submitTx(tx);
```

> **Breaking change (0.1.0):** Order RPC acknowledgements for both `SUBMIT` and legacy `ORDER.*`
> methods (`orderPlace`, `orderCancel`, `orderAmend`, `orderCancelAll`) now emit
> `msg.type === 'orderResult'` instead of `'orderPlace'` / `'orderCancel'` / `'orderAmend'` /
> `'orderCancelAll'`. Inspect `msg.data.e` for the specific action or method tag.

### Managed WebSocket (auto-reconnect)

For long-running bots, prefer `connectWsManaged` — it handles reconnection with
exponential backoff, replays your subscriptions automatically, and sends an
application-level heartbeat ping after 25s of silence (override with
`heartbeatIntervalMs` in `ManagedWsConfig`, or pass `0n` to disable). Sends are
queued; acknowledgements arrive as `message` events. Calls throw when the
command queue is full or the background task has stopped.

```typescript
const ws = await client.connectWsManaged();

ws.subscribe([Topic.depth('BTC-USD', OrderbookDepth.D20)]);

while (true) {
    const evt = await ws.recv();
    if (!evt) break;
    switch (evt.type) {
        case 'message':       handleMessage(evt.message); break;
        case 'reconnecting':  console.log('reconnecting...'); break;
        case 'reconnected':   reconcileState(); break;
        case 'lagged':        console.warn(`dropped ${evt.dropped} events`); reconcileState(); break;
        case 'disconnected':  console.error(evt.reason); return;
    }
}
```

### Decimal

Fixed-precision decimal arithmetic for prices and quantities. Prefer string
inputs such as `Decimal.fromScientific('1.5e2')` to preserve decimal precision.
Checked arithmetic (`checkedAdd`, `checkedSub`, `checkedMul`, `checkedDiv`)
returns `undefined` on failure.

### REST API Methods

`await client.warpRouteLimits(routeId)` returns `availableOutboundAmount` as an unsigned
decimal string in the route's local base units. The amount is shared across the route
and can change before a withdrawal executes.

`await client.degenConfig()` returns the live public Degen configuration. `closeFeeBps` is the
fee every settlement pays, a decimal string in basis points of the entry notional; a position is
liquidated once its margin no longer covers it. `winBonusBps` is integer basis points, a
configured maximum and not a guaranteed payout or available pool balance. `runDelayRuns`, `entryExpiryRuns`, and `timeoutRuns`
are decimal strings counting oracle runs, not seconds. `maxMargin` is the largest margin an open
may carry when it is submitted, a decimal string in USDC; `"0"` means no maximum. A change does
not affect opens that are already queued. `maxFlow` is the most margin a market fills per window
of `flowWindowRuns` oracle runs, `"0"` for no cap; an open past it is returned unfilled.
`minFlow`, `flowLossThreshold` and `flowRecoveryBps` describe how that cap shrinks after a window
the vault lost in and recovers. `markets` lists the markets with a Degen book that the server
knows, each with its `status`, `on` or `close_only`; a close-only market rejects new opens and new
vault deposits. `asOf` is Unix microseconds.

`minMargin` and `maxLeverage` expose protocol limits. Each market also returns its inherited
`maxMargin`, latest `price`, decimal-string `run`, `publishTimestampMicros`, `bonusPool`, and current
`flowCap`, `flowFilled`, `remainingFlow`, and `flowWindowStartRun`. Price/time are null before a
recorded run; cap/window fields are null when flow is disabled or uninitialized. These are
snapshots, not reservations. Subscribe to `Topic.degenPrice(symbol)` before bootstrapping and
retain the newest market/run. The snapshot has no chain execution timestamp.

`flowWindowEndRun` is the exclusive end of the stored window under current settings:
`flowWindowStartRun + flowWindowRuns`. `flowWindowRunsRemaining` is `max(flowWindowEndRun - run, 0)`.
The engine increments the market run before checking rollover, so `"1"` reaches the boundary on
the next run. `"0"` means the boundary is already due under current settings; rollover waits for
a processed run. Both fields are decimal strings, or null without an active cap or when the end
overflows u64. They are not wall-clock deadlines.

Extra API serves historical Degen run samples at `GET /charts/degen-price-history` with
`market_id`, `from_us`, `to_us` and `limit` query parameters. Subscribe to `Topic.degenPrice(symbol)`
before loading history, then reconcile by market/run and source timestamps. History preserves
actual runs and gaps; timestamp and run fields are strings.

`degenConfig()` also exposes queue/action limits, per-market queue counts,
locked vault funds and nullable conservative `freeVaultCapacity` from the archival vault-account
cache, without additional account requests. Missing accounts or snapshots older than 30 seconds
leave it null. These snapshots do not reserve capacity. Position `winPrice`, `availableWinBonus`,
run deadlines/countdowns and cash/credit payout estimates remove the need to embed timing or
funding assumptions in the UI. Run counts remain
strings; missing evidence and overflow remain null.

`degenMarketStats(marketId)` returns indexed Degen OI and notional at its own latest recorded price,
with nullable pricing and explicit source timestamps. `asOf` is the successful background
cache-fetch time; uninitialized or stale snapshots return 503.

The client exposes REST endpoints as typed async methods. Response objects have
typed getters plus `toJSON()` for full JSON serialization.

Arguments are generated in alphabetical order, not in "required first" order, so
a required argument can follow a nullable one — pass `null` or `undefined` for
the ones you do not need (for example `client.orderBook(null, 'BTC-USD')`).
Arguments marked `?` may be omitted entirely.

`degenPositions(address)` returns queued and active V2 Degen positions. Financial
values are `Decimal` objects; use `toString()` when storing or displaying them.
`degenPrice` is the actual valuation price; `pricePnl`, `estimatedCloseFee`, `winCap`, and `winBonus`
explain the unchanged net `unrealizedPnl`. Do not reconstruct price from net PnL. Run fields
`currentRun`, `openedRun`, and `eligibleRun` are decimal strings, with unavailable values null.
Completed-position history and WebSocket receipts include `totalPayout`, nullable recorded
`bonusPaid`, and numeric `fee`. The fee is what settlement retained beyond the capped price result
and bonus, or on liquidation what the price loss left of the wager. REST history uses the recorded
bonus when available; missing bonus evidence falls back to zero and can underreport the fee,
floored at zero. Net realized PnL already includes the fee and bonus; do not subtract the fee again.
Completed receipts require `totalPayout`. `bonusPaid` remains nullable and may be omitted by older
servers.
`winPrice` is the stored win target. `availableWinBonus` is the current pool-funded maximum,
`min(wager × winBonusBps / 10000, bonusPool)`, even before winning. The amount is unreserved
and unguaranteed. Other settlements can change the pool, and only a winning settlement pays a
bonus. `winBonus` remains the bonus included in the current net valuation.
Run deadlines/countdowns are decimal strings, with null on overflow and zero remaining once due.
Cash/credit close estimates preserve token precision and include all bonus in cash. Completed
receipts also include nullable `creditMargin`, `cashMargin`, `creditReturn`, `creditLoss`, and
`cashPayout`, proven from complete transaction evidence; unavailable or conflicting evidence is null.

After a fill, `openTxHash` can join the position to locally retained transaction
inputs such as the user's selected leverage:

```typescript
const snapshot = await client.degenPositions(address);

for (const position of snapshot.positions) {
    const submitted = position.openTxHash
        ? pendingDegenInputsByTxHash.get(position.openTxHash)
        : undefined;

    console.log({
        positionId: position.positionId,
        wager: position.wager.toString(),
        effectiveLeverage: position.effectiveLeverage?.toString(),
        selectedLeverage: submitted?.selectedLeverage,
        openedAt: position.openedAt,
    });
}
```

`openTxHash` and `openedAt` are best-effort and may be `undefined` if the serving
Trading API instance did not observe the fill, including after a restart or a
request routed to another replica. `openedAt`, `updatedAt`, and `asOf` are Unix
microseconds. The `degenPositionsChanged` WebSocket message
is an invalidation signal; refresh `degenPositions(address)` instead of treating
it as a complete position payload.

`dispatchQuote(destinationDomain, gasLimit, recipientAddress, relayer)` returns
the Hyperlane dispatch quote through the Trading API. Pass `gasLimit` as an
unsigned decimal string; the response `amount` is also a decimal string so
values above JavaScript's safe-integer range remain exact.

`userTransfers(action, address, asset, endTime, limit, startTime)` accepts an
optional asset name (for example `'USDC'`) and comma-separated movement kinds
(for example `'DEPOSIT,WITHDRAWAL'`). Both filters are case-insensitive. Empty
action entries are ignored; unknown actions or a wholly empty action filter
return HTTP 400. When upgrading, insert `null` or `undefined` for `asset` before
the existing `endTime`, `limit`, and `startTime` arguments to keep querying all
assets.

`vaultEquity(address)` returns the user's active positions across vaults plus
`totalEquity`. Each position includes `vaultAddress`, `shares`, `equity`, and a
nullable `percentageReturn`.

`vaultEquities()` returns every vault's `equity` (the vault account plus its
sub-vault accounts) and `totalShares` at one `stateSlot`. `equity` is null for a
vault whose pricing is unavailable; otherwise, with `totalShares` above zero,
`equity / totalShares` is the share price (a share-less vault mints its next
deposit at 1). Do not price shares from `account(vaultAddress)`: it omits the
sub-vault accounts.

Each item returned by `vaultDepositors` includes held, queued, and total shares
plus equity including the main vault account and its vault-owned sub-accounts.
All pages and pricing come from one committed rollup state version, reported as
`stateSlot`. `stateUpdatedAt` is when that state was collected (Unix
microseconds, refreshed every 30 seconds by default), not the block time.
`vaultEquity` returns HTTP 503 if the last successful collection is over 90
seconds old; `vaultDepositors` keeps serving last-good rows.

On `vaultDepositors`, history fields (`initialDepositAmount`,
`initialDepositTimestamp`, `remainingCostBasis`, `historyUpdatedAt`,
`historyLastTxNumber`, `historyShares`) come from an optional historical
projection and are null (or undefined in the bindings) when unavailable; stale
history does not block current shares or equity. `historyComplete` means the
projection has complete, valid history, not that it has caught up with the live
position.

`percentageReturn` must be displayed as an **estimated unrealized return**. On
`vaultDepositors`, `percentageReturnIsEstimate` is true whenever it is non-null.
`percentageReturn` is null when history is older than 30 minutes, live and
historical shares differ, remaining cost basis is zero, or arithmetic overflows.
On `vaultDepositors`, it is also null when the state collection is older than 90
seconds; `vaultEquity` returns HTTP 503 instead. It is not lifetime cash-flow
return and excludes realized withdrawals.

## Platform Support

| Platform | Import |
|----------|--------|
| Node.js  | `import { Client } from '@bulletxyz/sdk-wasm'` |
| Deno     | `import { Client } from '@bulletxyz/sdk-wasm'` |
| Browser  | `import init, { Client } from '@bulletxyz/sdk-wasm'` then `await init()` |

## License

MIT
