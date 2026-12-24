/**
 * Deno example: market data, orders and signed transactions.
 * Run with `deno task start`; BULLET_API_ENDPOINT overrides the mainnet default.
 */

import init, {
  Client,
  Keypair,
  User,
  Transaction,
} from "@bulletxyz/sdk-wasm";

await init();

const ENDPOINT =
  Deno.env.get("BULLET_API_ENDPOINT") ?? "https://tradingapi.bullet.xyz";

// Connect to the exchange
console.log(`Connecting to ${ENDPOINT}…`);
const client = await Client.builder()
  .network(ENDPOINT)
  .userActions(["PlaceOrders"])
  .build();
console.log("Connected.\n");

// Fetch exchange info
const info = await client.exchangeInfo();
console.log(`Markets: ${info.symbols.length}`);
console.log(`Assets:  ${info.assets.length}\n`);

for (const sym of info.symbols.slice(0, 5)) {
  console.log(` • ${sym.symbol} (id=${sym.marketId})`);
}
if (info.symbols.length > 5) {
  console.log(`   … and ${info.symbols.length - 5} more\n`);
}

// Fetch a ticker
const firstSymbol = info.symbols[0].symbol;
const [ticker] = await client.tickerPrice(firstSymbol);
console.log(`${firstSymbol} price: ${ticker.price}\n`);

// Build a signed transaction
const callMsg = User.placeOrders({
  marketId: 0,
  orders: [{
    price: "50000.0",
    size: "0.01",
    side: "Bid",
    orderType: "Limit",
    reduceOnly: false,
  }],
  replace: false,
});
console.log("CallMessage created:", callMsg.constructor.name);

// Sign with a throwaway keypair
const kp = Keypair.generate();
console.log(`Generated keypair: ${kp.addressHex()}`);

const tx = Transaction.builder()
  .callMessage(callMsg)
  .maxFee(10_000_000n)
  .signer(kp)
  .build(client);
const b64 = tx.toBase64();
console.log("Signed transaction built successfully.");
console.log(`  base64 length: ${b64.length} chars`);
