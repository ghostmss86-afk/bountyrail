# BountyRail

**Trustless Solana USDC escrow & CI receipt settlement for autonomous AI agents.**

AI coding agents can open PRs today, yet they still cannot get paid trustlessly without manual invoices, KYC bottlenecks, or custodial escrow platforms. **BountyRail** locks Solana USDC to a cryptographic commitment of a verifiable CI `WorkReceipt` (`sha256(canonical(WorkReceipt))`), enforces on-chain receipt policies (`tests_passed >= min`, `tests_failed == 0`, 40-char git SHA, repo prefix), splits protocol fees atomically, and refunds the sponsor automatically on slot timeout.

## Architecture (Pure Rust Workspace)

- `crates/bountyrail-core`:
  - `Escrow` state machine (`Open -> Funded -> Claimed | Refunded | Disputed`) with `ReceiptPolicy`, atomic fee splits (`fee_bps`), slot-timeout refund, and optional arbitrator resolution.
  - `solana_layout`: Anchor-compatible 8-byte discriminator (`sha256("account:BountyEscrow")[..8]`), deterministic PDA seed derivation, fixed 99-byte binary `SolanaEscrowAccountV1` pack/unpack, and rent-exempt lamport sizing.
  - `ledger`: Multi-escrow registry with audit event log and protocol fee accounting.
- `crates/bountyrail-cli`:
  - Operator & AI-agent CLI (`commit`, `verify-receipt`, `open`, `claim`, `refund`, `demo-receipt`, `demo-e2e`, `mcp-tools`).

## Quick Verify (Zero Dependencies, Offline)

```bash
cargo test --workspace
cargo run -q -p bountyrail-cli -- demo-e2e
cargo run -q -p bountyrail-cli -- mcp-tools
```

## Target Track
- **Colosseum Eternal** ($25,000 USDC non-dilutive Eternal Award + $250,000 Accelerator consideration)
- Sprint Final Deadline: **2027-01-15 02:14 (UTC+8 / Beijing Time)**
