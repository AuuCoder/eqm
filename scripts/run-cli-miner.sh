#!/usr/bin/env bash

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_PATH="$ROOT_DIR/target/release/equium-miner"
READY_CHECK_BIN="$ROOT_DIR/scripts/check-equium-ready.mjs"
DEFAULT_RPC_URL="https://api.mainnet-beta.solana.com"
ENV_FILE="${EQUIUM_ENV_FILE:-$ROOT_DIR/.env}"

if [[ -f "$ENV_FILE" ]]; then
  set -a
  # shellcheck disable=SC1090
  . "$ENV_FILE"
  set +a
fi

if [[ ! -x "$BIN_PATH" ]]; then
  echo "Building equium-miner in release mode..."
  cargo build -p equium-cli-miner --release
fi

KEYPAIR_PATH="${EQUIUM_KEYPAIR:-}"
if [[ -z "$KEYPAIR_PATH" ]]; then
  KEYPAIR_PATH="${EQUIUM_WALLET:-}"
fi
PRIVATE_KEY="${EQUIUM_PRIVATE_KEY:-}"
PRIVATE_KEY_ENCODING="${EQUIUM_PRIVATE_KEY_ENCODING:-auto}"
if [[ -z "$KEYPAIR_PATH" ]]; then
  if [[ -z "$PRIVATE_KEY" ]]; then
    if [[ $# -lt 1 ]]; then
      echo "Usage: EQUIUM_KEYPAIR=/path/to/id.json $0 [-- extra miner flags]" >&2
      echo "   or: EQUIUM_PRIVATE_KEY=<secret> $0 [-- extra miner flags]" >&2
      echo "   or: $0 /path/to/id.json [-- extra miner flags]" >&2
      exit 1
    fi
    KEYPAIR_PATH="$1"
    shift
  fi
fi

RPC_URL="${EQUIUM_RPC_URL:-$DEFAULT_RPC_URL}"
MAX_BLOCKS="${EQUIUM_MAX_BLOCKS:-0}"
PROGRAM_ID="${EQUIUM_PROGRAM_ID:-}"
STATUS_JSON="${EQUIUM_STATUS_JSON:-}"
EVENTS_JSONL="${EQUIUM_EVENTS_JSONL:-}"
BACKGROUND_MODE="${EQUIUM_BACKGROUND:-0}"
LOG_PATH="${EQUIUM_LOG_PATH:-}"
PREFLIGHT_MODE="${EQUIUM_PREFLIGHT:-auto}"
WAIT_FOR_READY="${EQUIUM_WAIT_FOR_READY:-0}"
READY_POLL_SEC="${EQUIUM_READY_POLL_SEC:-60}"
HAS_RPC_FLAG=0
HAS_MAX_BLOCKS_FLAG=0
HAS_PROGRAM_ID_FLAG=0
HAS_STATUS_JSON_FLAG=0
HAS_EVENTS_JSONL_FLAG=0
HAS_PRIVATE_KEY_FLAG=0
HAS_PRIVATE_KEY_ENCODING_FLAG=0

for arg in "$@"; do
  case "$arg" in
    --rpc-url)
      HAS_RPC_FLAG=1
      ;;
    --max-blocks)
      HAS_MAX_BLOCKS_FLAG=1
      ;;
    --program-id)
      HAS_PROGRAM_ID_FLAG=1
      ;;
    --status-json)
      HAS_STATUS_JSON_FLAG=1
      ;;
    --events-jsonl)
      HAS_EVENTS_JSONL_FLAG=1
      ;;
    --private-key)
      HAS_PRIVATE_KEY_FLAG=1
      ;;
    --private-key-encoding)
      HAS_PRIVATE_KEY_ENCODING_FLAG=1
      ;;
  esac
done

if [[ -n "$KEYPAIR_PATH" && ! -f "$KEYPAIR_PATH" ]]; then
  echo "Keypair not found at $KEYPAIR_PATH"
  echo "Generating a new Solana wallet file..."
  "$BIN_PATH" \
    --keypair "$KEYPAIR_PATH" \
    --generate-keypair "$KEYPAIR_PATH"
  echo "Wallet created. Send a small amount of SOL to this address before mining."
fi

ARGS=()

if [[ -n "$PRIVATE_KEY" ]]; then
  if [[ $HAS_PRIVATE_KEY_FLAG -eq 0 ]]; then
    ARGS+=(--private-key "$PRIVATE_KEY")
  fi
  if [[ $HAS_PRIVATE_KEY_ENCODING_FLAG -eq 0 ]]; then
    ARGS+=(--private-key-encoding "$PRIVATE_KEY_ENCODING")
  fi
else
  ARGS+=(--keypair "$KEYPAIR_PATH")
fi

if [[ $HAS_RPC_FLAG -eq 0 ]]; then
  ARGS+=(--rpc-url "$RPC_URL")
fi

if [[ $HAS_MAX_BLOCKS_FLAG -eq 0 ]]; then
  ARGS+=(--max-blocks "$MAX_BLOCKS")
fi

if [[ -n "$PROGRAM_ID" && $HAS_PROGRAM_ID_FLAG -eq 0 ]]; then
  ARGS+=(--program-id "$PROGRAM_ID")
fi

if [[ -n "$STATUS_JSON" && $HAS_STATUS_JSON_FLAG -eq 0 ]]; then
  ARGS+=(--status-json "$STATUS_JSON")
fi

if [[ -n "$EVENTS_JSONL" && $HAS_EVENTS_JSONL_FLAG -eq 0 ]]; then
  ARGS+=(--events-jsonl "$EVENTS_JSONL")
fi

should_run_preflight() {
  case "$PREFLIGHT_MODE" in
    1|true|TRUE|yes|YES)
      return 0
      ;;
    0|false|FALSE|no|NO)
      return 1
      ;;
  esac

  if [[ "$RPC_URL" == *"127.0.0.1"* || "$RPC_URL" == *"localhost"* ]]; then
    return 1
  fi

  if [[ "$RPC_URL" == *"devnet"* || "$RPC_URL" == *"testnet"* ]]; then
    return 1
  fi

  if [[ -n "$PROGRAM_ID" && "$PROGRAM_ID" != "ZKGMUfxiRCXFPnqz9zgqAnuqJy15jk7fKbR4o6FuEQM" ]]; then
    return 1
  fi

  return 0
}

if should_run_preflight; then
  READY_CHECK_ARGS=(node "$READY_CHECK_BIN" --rpc-url "$RPC_URL")
  if [[ -n "$PROGRAM_ID" ]]; then
    READY_CHECK_ARGS+=(--program-id "$PROGRAM_ID")
  fi

  if [[ "$WAIT_FOR_READY" == "1" ]]; then
    echo "Waiting for Equium mainnet config to become ready..."
    until "${READY_CHECK_ARGS[@]}"; do
      echo "Retrying in ${READY_POLL_SEC}s..."
      sleep "$READY_POLL_SEC"
    done
  else
    if ! "${READY_CHECK_ARGS[@]}"; then
      echo "Preflight check failed. Miner will not start until the Equium mainnet config is ready." >&2
      echo "Set EQUIUM_WAIT_FOR_READY=1 to keep polling automatically." >&2
      exit 1
    fi
  fi
fi

if [[ "$BACKGROUND_MODE" == "1" ]]; then
  STATE_DIR="${EQUIUM_STATE_DIR:-/tmp/equium-miner}"
  mkdir -p "$STATE_DIR"
  PID_FILE="${EQUIUM_PID_FILE:-$STATE_DIR/miner.pid}"
  if [[ -z "$LOG_PATH" ]]; then
    LOG_PATH="$STATE_DIR/stdout.log"
  fi
  if [[ -z "$STATUS_JSON" && $HAS_STATUS_JSON_FLAG -eq 0 ]]; then
    ARGS+=(--status-json "$STATE_DIR/status.json")
  fi
  if [[ -z "$EVENTS_JSONL" && $HAS_EVENTS_JSONL_FLAG -eq 0 ]]; then
    ARGS+=(--events-jsonl "$STATE_DIR/events.jsonl")
  fi

  nohup "$BIN_PATH" "${ARGS[@]}" "$@" >>"$LOG_PATH" 2>&1 &
  PID=$!
  echo "$PID" >"$PID_FILE"
  echo "Miner started in background"
  echo "  pid: $PID"
  echo "  log: $LOG_PATH"
  if [[ -f "$PID_FILE" ]]; then
    echo "  pid_file: $PID_FILE"
  fi
  exit 0
fi

exec "$BIN_PATH" "${ARGS[@]}" "$@"
