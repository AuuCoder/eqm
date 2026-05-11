#!/usr/bin/env node

import { createHash } from "node:crypto";
import { PublicKey, Connection } from "@solana/web3.js";

const DEFAULT_RPC_URL = "https://api.mainnet-beta.solana.com";
const DEFAULT_PROGRAM_ID = "ZKGMUfxiRCXFPnqz9zgqAnuqJy15jk7fKbR4o6FuEQM";
const CONFIG_SEED = Buffer.from("equium-config");
const ACCOUNT_NAME = "EquiumConfig";

function parseArgs(argv) {
  const out = {
    rpcUrl: process.env.EQUIUM_RPC_URL || DEFAULT_RPC_URL,
    programId: process.env.EQUIUM_PROGRAM_ID || DEFAULT_PROGRAM_ID,
    json: false,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--rpc-url" && argv[i + 1]) {
      out.rpcUrl = argv[++i];
    } else if (arg === "--program-id" && argv[i + 1]) {
      out.programId = argv[++i];
    } else if (arg === "--json") {
      out.json = true;
    }
  }

  return out;
}

function accountDiscriminator(name) {
  return createHash("sha256").update(`account:${name}`).digest().subarray(0, 8);
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const programId = new PublicKey(args.programId);
  const [configPda] = PublicKey.findProgramAddressSync([CONFIG_SEED], programId);
  const expectedDisc = accountDiscriminator(ACCOUNT_NAME);
  const connection = new Connection(args.rpcUrl, "confirmed");

  let verdict = {
    ready: false,
    rpcUrl: args.rpcUrl,
    programId: programId.toBase58(),
    configPda: configPda.toBase58(),
    reason: "",
  };

  try {
    const account = await connection.getAccountInfo(configPda, "confirmed");
    if (!account) {
      verdict.reason = "config_account_missing";
    } else if (!account.owner.equals(programId)) {
      verdict.reason = `config_owner_mismatch:${account.owner.toBase58()}`;
    } else if (account.data.length < expectedDisc.length) {
      verdict.reason = "config_data_too_short";
    } else {
      const actualDisc = Buffer.from(account.data.subarray(0, expectedDisc.length));
      if (!actualDisc.equals(expectedDisc)) {
        verdict.reason = `config_discriminator_mismatch:${actualDisc.toString("hex")}`;
      } else {
        verdict.ready = true;
        verdict.reason = "ok";
      }
    }
  } catch (error) {
    verdict.reason = `rpc_error:${error instanceof Error ? error.message : String(error)}`;
  }

  if (args.json) {
    console.log(JSON.stringify(verdict, null, 2));
  } else if (verdict.ready) {
    console.log("Equium mainnet probe: READY");
    console.log(`  rpc: ${verdict.rpcUrl}`);
    console.log(`  program: ${verdict.programId}`);
    console.log(`  config: ${verdict.configPda}`);
  } else {
    console.log("Equium mainnet probe: NOT READY");
    console.log(`  rpc: ${verdict.rpcUrl}`);
    console.log(`  program: ${verdict.programId}`);
    console.log(`  config: ${verdict.configPda}`);
    console.log(`  reason: ${verdict.reason}`);
  }

  process.exit(verdict.ready ? 0 : 2);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
