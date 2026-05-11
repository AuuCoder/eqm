//! Equium reference CLI miner.
//!
//! Polling-based loop (M3 minimum): fetch config → solve current challenge →
//! submit `mine` ix → wait for confirmation → repeat. Upgrades to WebSocket
//! `accountSubscribe` planned for M4 once browser miner needs the same plumbing.
//!
//! Usage:
//!   equium-miner --rpc-url http://127.0.0.1:8899 \
//!                --keypair ~/.config/solana/id.json \
//!                --max-blocks 100

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::SystemTime;
use std::time::{Duration, Instant};

use anchor_lang::prelude::AccountMeta;
use anchor_lang::{AccountDeserialize, InstructionData, ToAccountMetas};
use anchor_spl::associated_token::get_associated_token_address_with_program_id;
use anyhow::{anyhow, Context, Result};
use clap::{Parser, ValueEnum};
use equihash_core::challenge::{build_input, solution_hash};
use equihash_core::solver::solve;
use equihash_core::target::hash_under_target;
use equium::state::{EquiumConfig, CONFIG_SEED, VAULT_SEED};
use rand::RngCore;
use serde::Serialize;
use solana_client::rpc_client::RpcClient;
use solana_sdk::commitment_config::CommitmentConfig;
use solana_sdk::compute_budget::ComputeBudgetInstruction;
use solana_sdk::instruction::Instruction;
use solana_sdk::pubkey::Pubkey;
use solana_sdk::signature::{read_keypair_file, write_keypair_file, Keypair, Signer};
use solana_sdk::system_program;
use solana_sdk::sysvar;
use solana_sdk::transaction::Transaction;

#[derive(Parser, Debug)]
#[command(version, about = "Equium reference CPU miner")]
struct Args {
    /// RPC endpoint URL. Defaults to the public mainnet endpoint, which
    /// rate-limits aggressively under sustained load — use a Helius / Triton
    /// key for real mining.
    #[arg(long, default_value = "https://api.mainnet-beta.solana.com")]
    rpc_url: String,

    /// Path to a keypair JSON for the miner wallet.
    #[arg(long, visible_alias = "wallet")]
    keypair: Option<PathBuf>,

    /// Import a wallet directly from a private key string.
    ///
    /// Supports Solana base58 secret keys and hex strings. Hex can be either
    /// a 32-byte secret seed or a 64-byte full keypair byte array.
    #[arg(long)]
    private_key: Option<String>,

    /// Force the private key string format. Defaults to auto-detect.
    #[arg(long, default_value = "auto")]
    private_key_encoding: PrivateKeyEncoding,

    /// Generate a new Solana keypair file at the given path and exit.
    #[arg(long, value_name = "PATH")]
    generate_keypair: Option<PathBuf>,

    /// Override the program ID. Defaults to the value compiled into `equium`.
    #[arg(long)]
    program_id: Option<String>,

    /// Stop after N successful blocks (0 = run forever).
    #[arg(long, default_value_t = 0u64)]
    max_blocks: u64,

    /// Compute-unit limit per `mine` tx. Plan: 1.4M.
    #[arg(long, default_value_t = 1_400_000u32)]
    cu_limit: u32,

    /// Cap on nonce attempts per round before giving up and re-fetching state.
    #[arg(long, default_value_t = 4096u64)]
    max_nonces_per_round: u64,

    /// Append structured miner events to a JSONL file.
    #[arg(long)]
    events_jsonl: Option<PathBuf>,

    /// Write the latest miner status snapshot to a JSON file.
    #[arg(long)]
    status_json: Option<PathBuf>,
}

// ANSI styling shortcuts. Colors are picked to look good against either a
// warm cream (recording) or default dark terminal. The palette is intentionally
// simple — magenta/rose for brand, gold for highlights, sage for wins.
const C_RESET: &str = "\x1b[0m";
const C_DIM: &str = "\x1b[2m";
const C_BOLD: &str = "\x1b[1m";
const C_ROSE: &str = "\x1b[35m"; // brand
const C_ROSE_B: &str = "\x1b[1;35m";
const C_GOLD: &str = "\x1b[33m";
const C_GOLD_B: &str = "\x1b[1;33m";
const C_SAGE: &str = "\x1b[32m";
const C_SAGE_B: &str = "\x1b[1;32m";
const C_TEAL: &str = "\x1b[36m";
const C_GRAY: &str = "\x1b[90m";

const LOGO: &str = r#"
   ███████╗ ██████╗ ██╗   ██╗██╗██╗   ██╗███╗   ███╗
   ██╔════╝██╔═══██╗██║   ██║██║██║   ██║████╗ ████║
   █████╗  ██║   ██║██║   ██║██║██║   ██║██╔████╔██║
   ██╔══╝  ██║▄▄ ██║██║   ██║██║██║   ██║██║╚██╔╝██║
   ███████╗╚██████╔╝╚██████╔╝██║╚██████╔╝██║ ╚═╝ ██║
   ╚══════╝ ╚══▀▀═╝  ╚═════╝ ╚═╝ ╚═════╝ ╚═╝     ╚═╝"#;

const RULE: &str = "   ────────────────────────────────────────────────────";

#[derive(Clone)]
struct OutputPaths {
    events_jsonl: Option<PathBuf>,
    status_json: Option<PathBuf>,
}

#[derive(Clone, Serialize)]
struct MinerEvent {
    ts_unix_ms: u64,
    kind: String,
    wallet: String,
    program_id: String,
    rpc_url: String,
    network: String,
    round_height: Option<u64>,
    reward_eqm: Option<String>,
    attempt: Option<u32>,
    solve_ms: Option<u64>,
    hashrate_hps: Option<f64>,
    signature: Option<String>,
    detail: Option<String>,
    blocks_mined: Option<u64>,
    total_mined_eqm: Option<String>,
}

#[derive(Clone, Serialize)]
struct MinerStatus {
    updated_at_ms: u64,
    wallet: String,
    program_id: String,
    rpc_url: String,
    network: String,
    state: String,
    current_round: Option<u64>,
    current_reward_eqm: Option<String>,
    last_signature: Option<String>,
    last_error: Option<String>,
    last_event: Option<String>,
    last_hashrate_hps: Option<f64>,
    last_solve_ms: Option<u64>,
    last_attempt: Option<u32>,
    blocks_mined: u64,
    total_mined_eqm: String,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum PrivateKeyEncoding {
    Auto,
    Base58,
    Hex,
}

fn main() -> Result<()> {
    // Initialize a quiet env_logger only for crate-internal modules; the
    // miner itself uses println! for fully-controlled formatting.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"))
        .format(|buf, record| {
            use std::io::Write;
            writeln!(buf, "{}{}{}  {}", C_GRAY, record.level(), C_RESET, record.args())
        })
        .init();

    let args = Args::parse();

    if let Some(path) = &args.generate_keypair {
        generate_keypair_file(path)?;
        return Ok(());
    }

    let program_id: Pubkey = match &args.program_id {
        Some(s) => Pubkey::from_str(s).context("invalid --program-id")?,
        None => equium::ID,
    };
    let miner_kp = load_signer(&args)?;
    let miner = miner_kp.pubkey();

    let rpc = RpcClient::new_with_commitment(args.rpc_url.clone(), CommitmentConfig::confirmed());

    let (config_pda, _) = Pubkey::find_program_address(&[CONFIG_SEED], &program_id);
    let (vault_pda, _) = Pubkey::find_program_address(&[VAULT_SEED], &program_id);

    let network_label = network_label_from_url(&args.rpc_url);
    let wallet_label = miner.to_string();
    let program_label = program_id.to_string();
    let outputs = OutputPaths {
        events_jsonl: args.events_jsonl.clone(),
        status_json: args.status_json.clone(),
    };
    let mut status = MinerStatus {
        updated_at_ms: now_unix_ms(),
        wallet: wallet_label.clone(),
        program_id: program_label.clone(),
        rpc_url: args.rpc_url.clone(),
        network: network_label.to_string(),
        state: "starting".to_string(),
        current_round: None,
        current_reward_eqm: None,
        last_signature: None,
        last_error: None,
        last_event: Some("startup".to_string()),
        last_hashrate_hps: None,
        last_solve_ms: None,
        last_attempt: None,
        blocks_mined: 0,
        total_mined_eqm: "0".to_string(),
    };

    print_boot(&miner, &program_id, network_label);
    write_status_snapshot(&outputs, &status);

    let mut blocks_mined = 0u64;
    let started_at = Instant::now();

    // The mint determines which token program (classic SPL or Token-2022)
    // to talk to. Read it once at startup; if the mint is ever changed
    // off-chain (it shouldn't be once authority is revoked) the miner can
    // be restarted.
    let token_program_id = {
        let cfg = fetch_config(&rpc, &config_pda)
            .with_context(|| format!("fetch config at {}", config_pda))?;
        let mint_acct = rpc.get_account(&cfg.mint).with_context(|| {
            format!("fetch mint {} for token program detection", cfg.mint)
        })?;
        mint_acct.owner
    };
    let mut current_height: u64 = u64::MAX;
    let mut try_in_round: u32 = 0;
    let mut total_nonces: u64 = 0;
    let mut total_reward_base: u64 = 0;
    // Empty-round watchdog. If the chain doesn't move for ROUND_STALL_SECS
    // seconds, the round has stalled — fire `advance_empty_round`. Cooldown
    // prevents us from spamming tx fees if our call is racing other miners.
    const ROUND_STALL_SECS: u64 = 75;
    const ADVANCE_COOLDOWN_SECS: u64 = 30;
    let mut last_height_change_at = Instant::now();
    let mut last_advance_attempt_at: Option<Instant> = None;

    loop {
        let cfg = fetch_config(&rpc, &config_pda)
            .with_context(|| format!("fetch config at {}", config_pda))?;
        let miner_ata = derive_ata(&miner, &cfg.mint, &token_program_id);

        if cfg.block_height != current_height {
            current_height = cfg.block_height;
            try_in_round = 0;
            last_height_change_at = Instant::now();
            last_advance_attempt_at = None;
            println!();
            println!(
                "   {}round #{}{}   {}reward {} EQM{}   {}target 0x{}…{}",
                C_BOLD, cfg.block_height, C_RESET,
                C_DIM, format_reward(cfg.current_epoch_reward), C_RESET,
                C_DIM, hex::encode(&cfg.current_target[..4]), C_RESET,
            );
            println!("{}{}{}", C_GRAY, RULE, C_RESET);
            status.updated_at_ms = now_unix_ms();
            status.state = "mining".to_string();
            status.current_round = Some(cfg.block_height);
            status.current_reward_eqm = Some(format_reward(cfg.current_epoch_reward));
            status.last_event = Some("round_started".to_string());
            status.last_error = None;
            write_status_snapshot(&outputs, &status);
            append_event(
                &outputs,
                MinerEvent {
                    ts_unix_ms: now_unix_ms(),
                    kind: "round_started".to_string(),
                    wallet: wallet_label.clone(),
                    program_id: program_label.clone(),
                    rpc_url: args.rpc_url.clone(),
                    network: network_label.to_string(),
                    round_height: Some(cfg.block_height),
                    reward_eqm: Some(format_reward(cfg.current_epoch_reward)),
                    attempt: None,
                    solve_ms: None,
                    hashrate_hps: None,
                    signature: None,
                    detail: Some(format!("target_prefix={}", hex::encode(&cfg.current_target[..4]))),
                    blocks_mined: Some(blocks_mined),
                    total_mined_eqm: Some(format_reward(total_reward_base)),
                },
            );
        }

        // Empty-round watchdog: if the round has stalled, try to advance it
        // ourselves. The on-chain instruction requires ROUND_TIMEOUT_SLOTS
        // (≈60s) of slot-elapsed time; we wait a bit longer for safety, and
        // back off ADVANCE_COOLDOWN_SECS between attempts so racing miners
        // don't all spam fees.
        let stall_for = last_height_change_at.elapsed();
        let cooled_down = last_advance_attempt_at
            .map(|t| t.elapsed() >= Duration::from_secs(ADVANCE_COOLDOWN_SECS))
            .unwrap_or(true);
        if stall_for >= Duration::from_secs(ROUND_STALL_SECS) && cooled_down {
            println!(
                "   {}round stalled {}s — calling advance_empty_round{}",
                C_GRAY,
                stall_for.as_secs(),
                C_RESET
            );
            last_advance_attempt_at = Some(Instant::now());
            match submit_advance_empty_round(&rpc, &miner_kp, &program_id, &config_pda) {
                Ok(sig) => {
                    println!(
                        "     {}↳ advanced empty round{}   {}sig {}{}",
                        C_SAGE, C_RESET, C_GRAY, short_sig(&sig), C_RESET
                    );
                    status.updated_at_ms = now_unix_ms();
                    status.last_event = Some("advance_empty_round".to_string());
                    status.last_signature = Some(sig.clone());
                    status.last_error = None;
                    write_status_snapshot(&outputs, &status);
                    append_event(
                        &outputs,
                        MinerEvent {
                            ts_unix_ms: now_unix_ms(),
                            kind: "advance_empty_round".to_string(),
                            wallet: wallet_label.clone(),
                            program_id: program_label.clone(),
                            rpc_url: args.rpc_url.clone(),
                            network: network_label.to_string(),
                            round_height: status.current_round,
                            reward_eqm: status.current_reward_eqm.clone(),
                            attempt: None,
                            solve_ms: None,
                            hashrate_hps: None,
                            signature: Some(sig),
                            detail: Some("round watchdog advanced a stalled round".to_string()),
                            blocks_mined: Some(blocks_mined),
                            total_mined_eqm: Some(format_reward(total_reward_base)),
                        },
                    );
                }
                Err(e) => {
                    let reason = if e.to_string().contains("RoundStillActive") {
                        "another miner beat us to it"
                    } else {
                        "couldn't advance"
                    };
                    println!("     {}↳ {}{}", C_GRAY, reason, C_RESET);
                    status.updated_at_ms = now_unix_ms();
                    status.last_event = Some("advance_empty_round_failed".to_string());
                    status.last_error = Some(reason.to_string());
                    write_status_snapshot(&outputs, &status);
                }
            }
            // Next config fetch will pick up the new height (if our call
            // landed). Skip the solve this iteration.
            continue;
        }

        let solve_started = Instant::now();
        let input = build_input(
            &cfg.current_challenge,
            &miner.to_bytes(),
            cfg.block_height,
        );
        let mut rng = rand::thread_rng();
        let mut counter = 0u64;
        let solution = solve(cfg.equihash_n, cfg.equihash_k, &input, || {
            counter += 1;
            if counter > args.max_nonces_per_round {
                return None;
            }
            let mut nonce = [0u8; 32];
            rng.fill_bytes(&mut nonce);
            Some(nonce)
        });

        let solution = match solution {
            Ok(s) => s,
            Err(_) => {
                println!("   {}solver gave up; refreshing{}", C_GRAY, C_RESET);
                status.updated_at_ms = now_unix_ms();
                status.last_event = Some("solver_refresh".to_string());
                status.last_error = Some("solver_gave_up".to_string());
                write_status_snapshot(&outputs, &status);
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
        };
        let solve_ms = solve_started.elapsed().as_millis() as u64;
        try_in_round += 1;
        total_nonces = total_nonces.saturating_add(counter);

        let session_secs = started_at.elapsed().as_secs_f64().max(0.001);
        let hashrate = total_nonces as f64 / session_secs;

        // Off-chain target check — saves an RPC roundtrip for solutions
        // that the on-chain verifier would reject as AboveTarget.
        let cand_hash = solution_hash(&solution.soln_indices, &input);
        if !hash_under_target(&cand_hash, &cfg.current_target) {
            println!(
                "     {}· try #{}{}   {}above target{}        {}{}ms{}   {}{}{}",
                C_GRAY, try_in_round, C_RESET,
                C_DIM, C_RESET,
                C_DIM, solve_ms, C_RESET,
                C_GOLD, fmt_hashrate(hashrate), C_RESET,
            );
            status.updated_at_ms = now_unix_ms();
            status.last_event = Some("above_target".to_string());
            status.last_attempt = Some(try_in_round);
            status.last_solve_ms = Some(solve_ms);
            status.last_hashrate_hps = Some(hashrate);
            status.last_error = Some("above_target".to_string());
            write_status_snapshot(&outputs, &status);
            continue;
        }

        match submit_mine(
            &rpc,
            &miner_kp,
            &program_id,
            &config_pda,
            &cfg,
            &vault_pda,
            &miner_ata,
            &token_program_id,
            &solution.nonce,
            solution.soln_indices.clone(),
            args.cu_limit,
        ) {
            Ok(sig) => {
                blocks_mined += 1;
                total_reward_base = total_reward_base.saturating_add(cfg.current_epoch_reward);
                println!(
                    "     {}✓ MINED!{}   {}+{} EQM{}     {}try #{}{}   {}{}ms{}   {}{}{}",
                    C_SAGE_B, C_RESET,
                    C_BOLD, format_reward(cfg.current_epoch_reward), C_RESET,
                    C_DIM, try_in_round, C_RESET,
                    C_DIM, solve_ms, C_RESET,
                    C_GOLD_B, fmt_hashrate(hashrate), C_RESET,
                );
                println!("       {}sig {}{}", C_GRAY, short_sig(&sig), C_RESET);
                println!();
                println!(
                    "   {}total mined{}  {}{} EQM{}   {}·{}   {}blocks{}  {}{}{}   {}·{}   {}uptime{}  {}{}{}",
                    C_DIM, C_RESET,
                    C_BOLD, format_reward(total_reward_base), C_RESET,
                    C_GRAY, C_RESET,
                    C_DIM, C_RESET, C_BOLD, blocks_mined, C_RESET,
                    C_GRAY, C_RESET,
                    C_DIM, C_RESET, C_BOLD, fmt_uptime(session_secs), C_RESET,
                );
                status.updated_at_ms = now_unix_ms();
                status.state = "mining".to_string();
                status.last_event = Some("block_mined".to_string());
                status.last_signature = Some(sig.clone());
                status.last_error = None;
                status.last_attempt = Some(try_in_round);
                status.last_solve_ms = Some(solve_ms);
                status.last_hashrate_hps = Some(hashrate);
                status.blocks_mined = blocks_mined;
                status.total_mined_eqm = format_reward(total_reward_base);
                write_status_snapshot(&outputs, &status);
                append_event(
                    &outputs,
                    MinerEvent {
                        ts_unix_ms: now_unix_ms(),
                        kind: "block_mined".to_string(),
                        wallet: wallet_label.clone(),
                        program_id: program_label.clone(),
                        rpc_url: args.rpc_url.clone(),
                        network: network_label.to_string(),
                        round_height: Some(cfg.block_height),
                        reward_eqm: Some(format_reward(cfg.current_epoch_reward)),
                        attempt: Some(try_in_round),
                        solve_ms: Some(solve_ms),
                        hashrate_hps: Some(hashrate),
                        signature: Some(sig),
                        detail: None,
                        blocks_mined: Some(blocks_mined),
                        total_mined_eqm: Some(format_reward(total_reward_base)),
                    },
                );
            }
            Err(e) => {
                let reason = classify_submit_err(&e.to_string());
                println!(
                    "     {}· try #{}{}   {}{}{}        {}{}ms{}   {}{}{}",
                    C_GRAY, try_in_round, C_RESET,
                    C_DIM, reason, C_RESET,
                    C_DIM, solve_ms, C_RESET,
                    C_GOLD, fmt_hashrate(hashrate), C_RESET,
                );
                status.updated_at_ms = now_unix_ms();
                status.last_event = Some("submit_failed".to_string());
                status.last_attempt = Some(try_in_round);
                status.last_solve_ms = Some(solve_ms);
                status.last_hashrate_hps = Some(hashrate);
                status.last_error = Some(reason.to_string());
                write_status_snapshot(&outputs, &status);
                append_event(
                    &outputs,
                    MinerEvent {
                        ts_unix_ms: now_unix_ms(),
                        kind: "submit_failed".to_string(),
                        wallet: wallet_label.clone(),
                        program_id: program_label.clone(),
                        rpc_url: args.rpc_url.clone(),
                        network: network_label.to_string(),
                        round_height: Some(cfg.block_height),
                        reward_eqm: Some(format_reward(cfg.current_epoch_reward)),
                        attempt: Some(try_in_round),
                        solve_ms: Some(solve_ms),
                        hashrate_hps: Some(hashrate),
                        signature: None,
                        detail: Some(reason.to_string()),
                        blocks_mined: Some(blocks_mined),
                        total_mined_eqm: Some(format_reward(total_reward_base)),
                    },
                );
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
        }

        if args.max_blocks > 0 && blocks_mined >= args.max_blocks {
            let elapsed = started_at.elapsed().as_secs_f64();
            println!();
            println!(
                "   {}session complete{}  ·  {} blocks  ·  avg latency {:.1}s  ·  {}",
                C_ROSE_B, C_RESET,
                args.max_blocks,
                elapsed / blocks_mined as f64,
                fmt_hashrate(hashrate),
            );
            status.updated_at_ms = now_unix_ms();
            status.state = "completed".to_string();
            status.last_event = Some("session_complete".to_string());
            status.last_error = None;
            write_status_snapshot(&outputs, &status);
            append_event(
                &outputs,
                MinerEvent {
                    ts_unix_ms: now_unix_ms(),
                    kind: "session_complete".to_string(),
                    wallet: wallet_label,
                    program_id: program_label,
                    rpc_url: args.rpc_url,
                    network: network_label.to_string(),
                    round_height: status.current_round,
                    reward_eqm: status.current_reward_eqm.clone(),
                    attempt: status.last_attempt,
                    solve_ms: status.last_solve_ms,
                    hashrate_hps: status.last_hashrate_hps,
                    signature: status.last_signature.clone(),
                    detail: Some(format!("avg_latency_sec={:.1}", elapsed / blocks_mined as f64)),
                    blocks_mined: Some(blocks_mined),
                    total_mined_eqm: Some(format_reward(total_reward_base)),
                },
            );
            return Ok(());
        }
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn append_event(outputs: &OutputPaths, event: MinerEvent) {
    let Some(path) = &outputs.events_jsonl else {
        return;
    };

    if let Some(parent) = path.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            eprintln!("warn: create event dir {}: {}", parent.display(), err);
            return;
        }
    }

    let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) else {
        eprintln!("warn: open events file failed: {}", path.display());
        return;
    };
    let Ok(line) = serde_json::to_string(&event) else {
        eprintln!("warn: serialize event failed");
        return;
    };
    if let Err(err) = writeln!(file, "{line}") {
        eprintln!("warn: write event failed {}: {}", path.display(), err);
    }
}

fn write_status_snapshot(outputs: &OutputPaths, status: &MinerStatus) {
    let Some(path) = &outputs.status_json else {
        return;
    };

    if let Some(parent) = path.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            eprintln!("warn: create status dir {}: {}", parent.display(), err);
            return;
        }
    }

    let tmp_path = path.with_extension("tmp");
    let Ok(bytes) = serde_json::to_vec_pretty(status) else {
        eprintln!("warn: serialize status failed");
        return;
    };
    if let Err(err) = fs::write(&tmp_path, bytes) {
        eprintln!("warn: write status temp failed {}: {}", tmp_path.display(), err);
        return;
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        eprintln!(
            "warn: rename status temp {} -> {} failed: {}",
            tmp_path.display(),
            path.display(),
            err
        );
    }
}

fn print_boot(miner: &Pubkey, program: &Pubkey, network: &str) {
    println!("{}{}{}", C_ROSE_B, LOGO, C_RESET);
    println!(
        "   {}cpu-mineable on solana{}                            {}$EQM ⛏{}",
        C_DIM, C_RESET, C_GOLD_B, C_RESET
    );
    println!();
    println!("{}{}{}", C_GRAY, RULE, C_RESET);
    println!("   {}miner{}     {}{}{}", C_DIM, C_RESET, C_TEAL, short_pk(miner), C_RESET);
    println!("   {}program{}   {}{}{}", C_DIM, C_RESET, C_TEAL, short_pk(program), C_RESET);
    println!("   {}network{}   {}{}{}", C_DIM, C_RESET, C_TEAL, network, C_RESET);
    println!("{}{}{}", C_GRAY, RULE, C_RESET);
}

fn generate_keypair_file(path: &PathBuf) -> Result<()> {
    if path.exists() {
        return Err(anyhow!(
            "refusing to overwrite existing keypair: {}",
            path.display()
        ));
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create keypair directory {}", parent.display()))?;
    }

    let keypair = Keypair::new();
    write_keypair_file(&keypair, path)
        .map_err(|e| anyhow!("write keypair {}: {}", path.display(), e))?;

    println!(
        "{}generated keypair{}  {}{}{}",
        C_SAGE_B,
        C_RESET,
        C_TEAL,
        path.display(),
        C_RESET
    );
    println!(
        "   {}pubkey{}    {}{}{}",
        C_DIM,
        C_RESET,
        C_GOLD_B,
        keypair.pubkey(),
        C_RESET
    );
    println!(
        "   {}next{}      fund this wallet with a little SOL before mining",
        C_DIM, C_RESET
    );

    Ok(())
}

fn load_signer(args: &Args) -> Result<Keypair> {
    match (&args.keypair, &args.private_key) {
        (Some(_), Some(_)) => Err(anyhow!(
            "use either --keypair/--wallet or --private-key, not both"
        )),
        (Some(path), None) => read_keypair_file(path)
            .map_err(|e| anyhow!("read keypair {}: {}", path.display(), e)),
        (None, Some(value)) => parse_private_key(value, args.private_key_encoding),
        (None, None) => Err(anyhow!(
            "--keypair/--wallet or --private-key is required unless --generate-keypair is used"
        )),
    }
}

fn parse_private_key(input: &str, encoding: PrivateKeyEncoding) -> Result<Keypair> {
    let trimmed = input.trim();
    match encoding {
        PrivateKeyEncoding::Hex => parse_hex_private_key(trimmed),
        PrivateKeyEncoding::Base58 => parse_base58_private_key(trimmed),
        PrivateKeyEncoding::Auto => {
            if looks_like_hex_private_key(trimmed) {
                parse_hex_private_key(trimmed).or_else(|_| parse_base58_private_key(trimmed))
            } else {
                parse_base58_private_key(trimmed).or_else(|_| parse_hex_private_key(trimmed))
            }
        }
    }
}

fn looks_like_hex_private_key(value: &str) -> bool {
    let candidate = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .unwrap_or(value);
    !candidate.is_empty()
        && candidate.len() % 2 == 0
        && matches!(candidate.len(), 64 | 128)
        && candidate.chars().all(|c| c.is_ascii_hexdigit())
}

fn parse_hex_private_key(value: &str) -> Result<Keypair> {
    let candidate = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .unwrap_or(value);
    let bytes = hex::decode(candidate)
        .map_err(|e| anyhow!("invalid hex private key: {}", e))?;
    keypair_from_secret_bytes(&bytes)
}

fn parse_base58_private_key(value: &str) -> Result<Keypair> {
    let bytes = bs58::decode(value)
        .into_vec()
        .map_err(|e| anyhow!("invalid base58 private key: {}", e))?;
    keypair_from_secret_bytes(&bytes)
}

fn keypair_from_secret_bytes(bytes: &[u8]) -> Result<Keypair> {
    match bytes.len() {
        32 => {
            let mut seed = [0u8; 32];
            seed.copy_from_slice(bytes);
            Ok(Keypair::new_from_array(seed))
        }
        64 => Keypair::try_from(bytes)
            .map_err(|e| anyhow!("invalid 64-byte private key: {}", e)),
        other => Err(anyhow!(
            "private key must decode to 32 bytes (seed) or 64 bytes (full keypair), got {} bytes",
            other
        )),
    }
}

fn network_label_from_url(url: &str) -> &'static str {
    if url.contains("mainnet") {
        "solana mainnet"
    } else if url.contains("devnet") {
        "solana devnet"
    } else if url.contains("testnet") {
        "solana testnet"
    } else if url.contains("127.0.0.1") || url.contains("localhost") {
        "solana localnet"
    } else {
        "solana custom"
    }
}

fn fmt_hashrate(hashes_per_sec: f64) -> String {
    if hashes_per_sec >= 1000.0 {
        format!("{:.1} kH/s", hashes_per_sec / 1000.0)
    } else {
        format!("{:.1} H/s", hashes_per_sec)
    }
}

fn fmt_uptime(seconds: f64) -> String {
    let total = seconds as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{}:{:02}", m, s)
    }
}

fn short_pk(pk: &Pubkey) -> String {
    let s = pk.to_string();
    format!("{}…{}", &s[..4], &s[s.len() - 4..])
}

fn short_sig(s: &str) -> String {
    if s.len() <= 12 {
        return s.to_string();
    }
    format!("{}…{}", &s[..6], &s[s.len() - 6..])
}

fn format_reward(base_units: u64) -> String {
    let whole = base_units / 1_000_000;
    let frac = base_units % 1_000_000;
    if frac == 0 {
        format!("{}", whole)
    } else {
        format!("{}.{:06}", whole, frac).trim_end_matches('0').to_string()
    }
}

/// Map a submit error string to a single-word reason.
fn classify_submit_err(s: &str) -> &'static str {
    if s.contains("custom program error: 0x1773") || s.contains("AboveTarget") {
        "above target"
    } else if s.contains("custom program error: 0x1772") || s.contains("InvalidEquihash") {
        "stale challenge"
    } else if s.contains("blockhash not found") || s.contains("BlockhashNotFound") {
        "blockhash expired"
    } else {
        "submit error"
    }
}

/// Derive the ATA for `(owner, mint)` under the given token program. Works
/// for both classic SPL Token and Token-2022 — the address depends on which
/// token program owns the mint.
fn derive_ata(owner: &Pubkey, mint: &Pubkey, token_program_id: &Pubkey) -> Pubkey {
    get_associated_token_address_with_program_id(owner, mint, token_program_id)
}

fn fetch_config(rpc: &RpcClient, config_pda: &Pubkey) -> Result<EquiumConfig> {
    let acct = rpc.get_account(config_pda)?;
    let mut data = acct.data.as_slice();
    let cfg = EquiumConfig::try_deserialize(&mut data)?;
    Ok(cfg)
}

#[allow(clippy::too_many_arguments)]
fn submit_mine(
    rpc: &RpcClient,
    miner_kp: &Keypair,
    program_id: &Pubkey,
    config_pda: &Pubkey,
    cfg: &EquiumConfig,
    vault_pda: &Pubkey,
    miner_ata: &Pubkey,
    token_program_id: &Pubkey,
    nonce: &[u8; 32],
    soln_indices: Vec<u8>,
    cu_limit: u32,
) -> Result<String> {
    let miner = miner_kp.pubkey();
    let accounts = equium::accounts::Mine {
        miner,
        config: *config_pda,
        mint: cfg.mint,
        mineable_vault: *vault_pda,
        miner_ata: *miner_ata,
        token_program: *token_program_id,
        associated_token_program: anchor_spl::associated_token::ID,
        system_program: system_program::ID,
        slot_hashes: sysvar::slot_hashes::ID,
    }
    .to_account_metas(None);
    // anchor-lang re-exports a `solana-program`-flavored AccountMeta; convert.
    let accounts: Vec<AccountMeta> = accounts
        .into_iter()
        .map(|m| AccountMeta {
            pubkey: m.pubkey,
            is_signer: m.is_signer,
            is_writable: m.is_writable,
        })
        .collect();
    let data = equium::instruction::Mine {
        nonce: *nonce,
        soln_indices,
    }
    .data();
    let ix = Instruction {
        program_id: *program_id,
        accounts,
        data,
    };
    let cu_ix = ComputeBudgetInstruction::set_compute_unit_limit(cu_limit);

    let recent = rpc.get_latest_blockhash()?;
    let tx = Transaction::new_signed_with_payer(
        &[cu_ix, ix],
        Some(&miner),
        &[miner_kp],
        recent,
    );
    let sig = rpc.send_and_confirm_transaction(&tx)?;
    Ok(sig.to_string())
}

/// Permissionless on-chain instruction that closes a stalled round. Callable
/// after `ROUND_TIMEOUT_SLOTS` slots have elapsed since the round opened with
/// no winning solution. The caller pays the tx fee; the unminted reward stays
/// in the vault permanently.
fn submit_advance_empty_round(
    rpc: &RpcClient,
    caller_kp: &Keypair,
    program_id: &Pubkey,
    config_pda: &Pubkey,
) -> Result<String> {
    let caller = caller_kp.pubkey();
    let accounts = equium::accounts::AdvanceEmptyRound {
        caller,
        config: *config_pda,
        slot_hashes: sysvar::slot_hashes::ID,
    }
    .to_account_metas(None);
    let accounts: Vec<AccountMeta> = accounts
        .into_iter()
        .map(|m| AccountMeta {
            pubkey: m.pubkey,
            is_signer: m.is_signer,
            is_writable: m.is_writable,
        })
        .collect();
    let data = equium::instruction::AdvanceEmptyRound {}.data();
    let ix = Instruction {
        program_id: *program_id,
        accounts,
        data,
    };

    let recent = rpc.get_latest_blockhash()?;
    let tx = Transaction::new_signed_with_payer(&[ix], Some(&caller), &[caller_kp], recent);
    let sig = rpc.send_and_confirm_transaction(&tx)?;
    Ok(sig.to_string())
}
