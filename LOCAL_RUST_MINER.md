# Local Rust Miner Quickstart

This repo already includes a full Rust CPU miner at `clients/cli-miner`.
You do not need the website to mine EQM.

## What it does

- Fetches the current mining round and challenge from Solana RPC
- Solves Equihash locally on your CPU
- Builds and signs the `mine` transaction with your wallet
- Submits the winning solution directly to the Equium program

## Requirements

- Rust `1.95.0` or newer
- A Solana keypair JSON file, or let the helper script create one for you
- A small amount of SOL for transaction fees
- A stable Solana RPC endpoint

The public Solana RPC endpoint is okay for testing, but a private RPC such as
Helius or Triton is strongly recommended for sustained mining.

## Build

```bash
cargo build -p equium-cli-miner --release
```

## Run

Use the helper script:

```bash
./scripts/run-cli-miner.sh ~/.config/solana/id.json
```

If the file does not exist yet, the script now creates a fresh wallet
automatically and prints its public key.

Or provide configuration through environment variables:

```bash
export EQUIUM_KEYPAIR=~/.config/solana/id.json
export EQUIUM_RPC_URL='https://mainnet.helius-rpc.com/?api-key=YOUR_KEY'
./scripts/run-cli-miner.sh
```

`EQUIUM_WALLET` is also accepted as an alias for `EQUIUM_KEYPAIR`.

You can also import directly from a private key string:

```bash
export EQUIUM_PRIVATE_KEY='YOUR_PRIVATE_KEY_STRING'
export EQUIUM_PRIVATE_KEY_ENCODING='auto'
./scripts/run-cli-miner.sh
```

`EQUIUM_PRIVATE_KEY_ENCODING` supports `auto`, `base58`, and `hex`.

For `.env`-based usage, create `.env` from `.env.example` and then run:

```bash
./scripts/run-cli-miner.sh
```

The script loads `$ROOT/.env` automatically. You can override the env file path
with `EQUIUM_ENV_FILE=/path/to/file.env`.

## Mainnet Preflight

By default the run script performs a readiness probe before starting on
mainnet-like RPCs. If the Equium config account is still broken, it exits
early instead of burning time on a failed miner startup.

You can also probe manually:

```bash
node ./scripts/check-equium-ready.mjs --json
```

Or keep polling until the project becomes ready:

```bash
export EQUIUM_WAIT_FOR_READY=1
./scripts/run-cli-miner.sh
```

If you ever need to point the miner at a non-default program deployment, you
can also set:

```bash
export EQUIUM_PROGRAM_ID='YOUR_PROGRAM_ID'
```

## Non-Blocking Mode

Run the miner in the background and read results asynchronously from files:

```bash
export EQUIUM_KEYPAIR=~/.config/solana/id.json
export EQUIUM_RPC_URL='https://mainnet.helius-rpc.com/?api-key=YOUR_KEY'
export EQUIUM_BACKGROUND=1
./scripts/run-cli-miner.sh
```

By default this writes:

- log: `/tmp/equium-miner/stdout.log`
- status snapshot: `/tmp/equium-miner/status.json`
- event stream: `/tmp/equium-miner/events.jsonl`

You can override them with `EQUIUM_LOG_PATH`, `EQUIUM_STATUS_JSON`,
`EQUIUM_EVENTS_JSONL`, and `EQUIUM_STATE_DIR`.

You can forward any extra miner flags to the binary:

```bash
./scripts/run-cli-miner.sh ~/.config/solana/id.json --max-nonces-per-round 8192
```

## Direct binary usage

```bash
./target/release/equium-miner \
  --rpc-url 'https://mainnet.helius-rpc.com/?api-key=YOUR_KEY' \
  --keypair ~/.config/solana/id.json
```

## Notes

- Rewards are sent to the mining wallet's associated token account.
- If the wallet file is auto-created, you still need to fund it with a little
  SOL before mining can submit transactions.
- The keypair file is sensitive. Do not commit it, upload it, or paste it.
- Mining happens on Solana mainnet by default, so every submission is a real
  transaction and consumes a small amount of SOL.
