use std::fs;
use std::path::PathBuf;

use bountyrail_core::{
    ledger::EscrowLedger,
    solana_layout::{format_usdc, SolanaEscrowAccountV1},
    sha256_hex, CreateParams, CreateParamsV2, Escrow, ReceiptPolicy, WorkReceipt,
};
use clap::{Parser, Subcommand};

const DEMO_PROGRAM_ID: &str = "BountyRai1111111111111111111111111111111111";

#[derive(Parser, Debug)]
#[command(name = "bountyrail", about = "BountyRail: Solana USDC escrow CLI for AI-agent bounty settlement")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    Commit {
        #[arg(long)]
        receipt: PathBuf,
    },
    VerifyReceipt {
        #[arg(long)]
        receipt: PathBuf,
        #[arg(long)]
        commitment: String,
    },
    Open {
        #[arg(long)]
        id: String,
        #[arg(long)]
        sponsor: String,
        #[arg(long)]
        commitment: String,
        #[arg(long)]
        amount: u64,
        #[arg(long, default_value_t = 100)]
        created_slot: u64,
        #[arg(long, default_value_t = 10000)]
        timeout_slot: u64,
        #[arg(long, default_value = "")]
        memo: String,
        #[arg(long)]
        out: PathBuf,
    },
    Claim {
        #[arg(long)]
        escrow: PathBuf,
        #[arg(long)]
        claimant: String,
        #[arg(long)]
        receipt: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    Refund {
        #[arg(long)]
        escrow: PathBuf,
        #[arg(long)]
        now_slot: u64,
        #[arg(long)]
        out: PathBuf,
    },
    DemoReceipt,
    DemoE2e,
    McpTools,
}

fn main() {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Commit { receipt } => {
            let raw = fs::read_to_string(&receipt).expect("read receipt");
            let parsed: WorkReceipt = serde_json::from_str(&raw).expect("parse receipt");
            println!("{}", parsed.commitment());
        }
        Cmd::VerifyReceipt { receipt, commitment } => {
            let raw = fs::read_to_string(&receipt).expect("read receipt");
            let parsed: WorkReceipt = serde_json::from_str(&raw).expect("parse receipt");
            parsed.validate(&ReceiptPolicy::default()).expect("policy valid");
            let got = parsed.commitment();
            assert_eq!(got, commitment.trim().to_lowercase(), "commitment mismatch");
            println!("VERIFIED commitment={got}");
        }
        Cmd::Open {
            id,
            sponsor,
            commitment,
            amount,
            created_slot,
            timeout_slot,
            memo,
            out,
        } => {
            let mut e = Escrow::create(CreateParams {
                id,
                sponsor,
                result_commitment: commitment,
                amount,
                created_slot,
                timeout_slot,
                memo,
            })
            .expect("create");
            e.fund().expect("fund");
            fs::write(&out, serde_json::to_string_pretty(&e).unwrap()).expect("write");
            println!("funded escrow -> {}", out.display());
        }
        Cmd::Claim {
            escrow,
            claimant,
            receipt,
            out,
        } => {
            let mut e: Escrow =
                serde_json::from_str(&fs::read_to_string(&escrow).expect("read escrow")).expect("parse escrow");
            let raw = fs::read_to_string(&receipt).expect("read receipt");
            let parsed: WorkReceipt = serde_json::from_str(&raw).expect("parse receipt");
            let split = e.claim_receipt(claimant, &parsed).expect("claim");
            fs::write(&out, serde_json::to_string_pretty(&e).unwrap()).expect("write");
            println!(
                "claimed gross={} net={} fee={} -> {}",
                format_usdc(split.gross_amount),
                format_usdc(split.claimant_net),
                format_usdc(split.protocol_fee),
                out.display()
            );
        }
        Cmd::Refund {
            escrow,
            now_slot,
            out,
        } => {
            let mut e: Escrow =
                serde_json::from_str(&fs::read_to_string(&escrow).expect("read escrow")).expect("parse escrow");
            let amt = e.refund(now_slot).expect("refund");
            fs::write(&out, serde_json::to_string_pretty(&e).unwrap()).expect("write");
            println!("refunded {} -> {}", format_usdc(amt), out.display());
        }
        Cmd::DemoReceipt => {
            let r = WorkReceipt {
                bounty_id: "eternal-demo-001".into(),
                artifact_uri: "https://github.com/ghostmss86-afk/bountyrail/pull/1".into(),
                tests_passed: 16,
                tests_failed: 0,
                git_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            };
            println!("{}", serde_json::to_string_pretty(&r).unwrap());
            println!("commitment={}", r.commitment());
            println!("preimage_sha256={}", sha256_hex(&r.canonical_bytes()));
        }
        Cmd::DemoE2e => {
            let mut ledger = EscrowLedger::default();
            let receipt = WorkReceipt {
                bounty_id: "sol-bounty-001".into(),
                artifact_uri: "https://github.com/ghostmss86-afk/bountyrail/pull/1".into(),
                tests_passed: 16,
                tests_failed: 0,
                git_sha: "0123456789abcdef0123456789abcdef01234567".into(),
            };
            ledger
                .open_and_fund(CreateParamsV2 {
                    id: "sol-bounty-001".into(),
                    sponsor: "SponsorSol11111111111111111111111111111111".into(),
                    arbitrator: Some("ArbDao999999999999999999999999999999999999".into()),
                    result_commitment: receipt.commitment(),
                    amount: 500_000_000, // 500 USDC
                    fee_bps: 100,        // 1%
                    created_slot: 300_000_000,
                    timeout_slot: 300_100_000,
                    policy: ReceiptPolicy::default(),
                    memo: "AI agent PR settlement".into(),
                })
                .expect("open_and_fund");

            let split = ledger
                .claim_with_receipt(
                    "sol-bounty-001",
                    "AgentSol2222222222222222222222222222222222",
                    &receipt,
                )
                .expect("claim");

            let acct = SolanaEscrowAccountV1::from_escrow(
                DEMO_PROGRAM_ID,
                ledger.escrows.get("sol-bounty-001").unwrap(),
            );
            let packed = acct.pack();

            // Second escrow demonstrating timeout refund
            ledger
                .open_and_fund(CreateParamsV2 {
                    id: "sol-bounty-002-timeout".into(),
                    sponsor: "SponsorSol11111111111111111111111111111111".into(),
                    arbitrator: None,
                    result_commitment: sha256_hex(b"unclaimed-work"),
                    amount: 100_000_000,
                    fee_bps: 100,
                    created_slot: 300_000_000,
                    timeout_slot: 300_001_000,
                    policy: ReceiptPolicy::default(),
                    memo: "expired task refund".into(),
                })
                .expect("open timeout");
            let refunded = ledger
                .refund("sol-bounty-002-timeout", 300_001_500)
                .expect("refund");

            let out = serde_json::json!({
                "project": "BountyRail",
                "target": "Colosseum Eternal ($25,000 USDC)",
                "claim_flow": {
                    "escrow_id": "sol-bounty-001",
                    "gross": format_usdc(split.gross_amount),
                    "claimant_net": format_usdc(split.claimant_net),
                    "protocol_fee": format_usdc(split.protocol_fee),
                    "commitment": receipt.commitment(),
                },
                "solana_account_v1": {
                    "program_id": DEMO_PROGRAM_ID,
                    "anchor_discriminator_hex": hex::encode(acct.discriminator),
                    "escrow_seed_hash_hex": hex::encode(acct.escrow_seed_hash),
                    "packed_bytes": packed.len(),
                    "estimated_rent_lamports": SolanaEscrowAccountV1::estimated_rent_lamports(),
                },
                "timeout_refund_flow": {
                    "escrow_id": "sol-bounty-002-timeout",
                    "refunded": format_usdc(refunded),
                },
                "ledger_summary": {
                    "total_settled_volume": format_usdc(ledger.total_settled_volume),
                    "protocol_fees_collected": format_usdc(ledger.protocol_fees_collected),
                    "audit_events": ledger.events.len(),
                }
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        }
        Cmd::McpTools => {
            let tools = serde_json::json!({
                "server": "bountyrail-mcp",
                "version": "0.2.0",
                "tools": [
                    {
                        "name": "bountyrail_create_escrow",
                        "description": "Lock Solana USDC in an escrow committed to sha256(WorkReceipt) with receipt policy and slot timeout."
                    },
                    {
                        "name": "bountyrail_verify_receipt",
                        "description": "Validate CI WorkReceipt against ReceiptPolicy (tests_passed, tests_failed==0, 40-hex git_sha) and commitment hash."
                    },
                    {
                        "name": "bountyrail_claim",
                        "description": "Submit verified WorkReceipt preimage to release net USDC to worker agent and protocol fee to treasury."
                    },
                    {
                        "name": "bountyrail_refund",
                        "description": "Refund locked USDC to sponsor after timeout_slot if unclaimed."
                    }
                ]
            });
            println!("{}", serde_json::to_string_pretty(&tools).unwrap());
        }
    }
}
