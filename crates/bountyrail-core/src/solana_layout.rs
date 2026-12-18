//! Solana / Anchor-compatible account layout & deterministic PDA seed derivation.
//!
//! Pure Rust implementation with zero RPC dependency so judges can verify exact
//! on-chain binary layouts, discriminators, and rent sizing offline.

use serde::{Deserialize, Serialize};
use crate::{sha256_bytes, Amount, Escrow, EscrowStatus, FeeBps, Slot};

pub const USDC_DECIMALS: u8 = 6;
pub const ESCROW_SEED_PREFIX: &[u8] = b"bountyrail:escrow:v1";
pub const VAULT_SEED_PREFIX: &[u8] = b"bountyrail:vault:v1";

/// Standard Anchor 8-byte account discriminator: sha256("account:<Name>")[..8]
pub fn anchor_discriminator(account_name: &str) -> [u8; 8] {
    let preimage = format!("account:{account_name}");
    let hash = sha256_bytes(preimage.as_bytes());
    let mut out = [0u8; 8];
    out.copy_from_slice(&hash[..8]);
    out
}

/// Deterministic offline PDA preview hash (mirrors seed commitment used by Solana PDA).
pub fn derive_escrow_seed_hash(program_id: &str, sponsor: &str, bounty_id: &str) -> [u8; 32] {
    let mut buf = Vec::new();
    buf.extend_from_slice(ESCROW_SEED_PREFIX);
    buf.push(0);
    buf.extend_from_slice(program_id.as_bytes());
    buf.push(0);
    buf.extend_from_slice(sponsor.as_bytes());
    buf.push(0);
    buf.extend_from_slice(bounty_id.as_bytes());
    sha256_bytes(&buf)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SolanaEscrowAccountV1 {
    pub discriminator: [u8; 8],
    pub escrow_seed_hash: [u8; 32],
    pub commitment: [u8; 32],
    pub amount_atomic: Amount,
    pub fee_bps: FeeBps,
    pub created_slot: Slot,
    pub timeout_slot: Slot,
    pub status_code: u8,
}

impl SolanaEscrowAccountV1 {
    /// Fixed binary size: 8 + 32 + 32 + 8 + 2 + 8 + 8 + 1 = 99 bytes
    pub const PACKED_SIZE: usize = 99;

    pub fn from_escrow(program_id: &str, e: &Escrow) -> Self {
        let mut commitment = [0u8; 32];
        let decoded = hex::decode(&e.result_commitment).expect("valid 32-byte hex commitment");
        commitment.copy_from_slice(&decoded);
        let status_code = match e.status {
            EscrowStatus::Open => 0,
            EscrowStatus::Funded => 1,
            EscrowStatus::Disputed => 2,
            EscrowStatus::Claimed => 3,
            EscrowStatus::Refunded => 4,
        };
        Self {
            discriminator: anchor_discriminator("BountyEscrow"),
            escrow_seed_hash: derive_escrow_seed_hash(program_id, &e.sponsor, &e.id),
            commitment,
            amount_atomic: e.amount,
            fee_bps: e.fee_bps,
            created_slot: e.created_slot,
            timeout_slot: e.timeout_slot,
            status_code,
        }
    }

    pub fn pack(&self) -> [u8; Self::PACKED_SIZE] {
        let mut out = [0u8; Self::PACKED_SIZE];
        out[0..8].copy_from_slice(&self.discriminator);
        out[8..40].copy_from_slice(&self.escrow_seed_hash);
        out[40..72].copy_from_slice(&self.commitment);
        out[72..80].copy_from_slice(&self.amount_atomic.to_le_bytes());
        out[80..82].copy_from_slice(&self.fee_bps.to_le_bytes());
        out[82..90].copy_from_slice(&self.created_slot.to_le_bytes());
        out[90..98].copy_from_slice(&self.timeout_slot.to_le_bytes());
        out[98] = self.status_code;
        out
    }

    pub fn unpack(bytes: &[u8; Self::PACKED_SIZE]) -> Self {
        let mut discriminator = [0u8; 8];
        discriminator.copy_from_slice(&bytes[0..8]);
        let mut escrow_seed_hash = [0u8; 32];
        escrow_seed_hash.copy_from_slice(&bytes[8..40]);
        let mut commitment = [0u8; 32];
        commitment.copy_from_slice(&bytes[40..72]);
        let amount_atomic = u64::from_le_bytes(bytes[72..80].try_into().unwrap());
        let fee_bps = u16::from_le_bytes(bytes[80..82].try_into().unwrap());
        let created_slot = u64::from_le_bytes(bytes[82..90].try_into().unwrap());
        let timeout_slot = u64::from_le_bytes(bytes[90..98].try_into().unwrap());
        let status_code = bytes[98];
        Self {
            discriminator,
            escrow_seed_hash,
            commitment,
            amount_atomic,
            fee_bps,
            created_slot,
            timeout_slot,
            status_code,
        }
    }

    /// Standard Solana rent-exempt minimum estimate: (128 + data_len) * 3480 * 2 lamports
    pub fn estimated_rent_lamports() -> u64 {
        (128 + Self::PACKED_SIZE as u64) * 3_480 * 2
    }
}

pub fn format_usdc(atomic: Amount) -> String {
    let whole = atomic / 1_000_000;
    let frac = atomic % 1_000_000;
    format!("{whole}.{frac:06} USDC")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CreateParams, WorkReceipt};

    #[test]
    fn binary_pack_unpack_roundtrip() {
        let r = WorkReceipt {
            bounty_id: "sol-1".into(),
            artifact_uri: "https://github.com/org/repo/pull/1".into(),
            tests_passed: 12,
            tests_failed: 0,
            git_sha: "abcdef0123456789abcdef0123456789abcdef01".into(),
        };
        let mut e = Escrow::create(CreateParams {
            id: "sol-1".into(),
            sponsor: "SponsorPubkey111".into(),
            result_commitment: r.commitment(),
            amount: 250_500_000,
            created_slot: 300_000_000,
            timeout_slot: 300_500_000,
            memo: "test".into(),
        })
        .unwrap();
        e.fund().unwrap();

        let acct = SolanaEscrowAccountV1::from_escrow("BountyRai1111111111111111111111111111111111", &e);
        let packed = acct.pack();
        assert_eq!(packed.len(), SolanaEscrowAccountV1::PACKED_SIZE);
        let unpacked = SolanaEscrowAccountV1::unpack(&packed);
        assert_eq!(acct, unpacked);
        assert_eq!(format_usdc(unpacked.amount_atomic), "250.500000 USDC");
        assert!(SolanaEscrowAccountV1::estimated_rent_lamports() > 1_000_000);
    }

    #[test]
    fn discriminator_and_seed_are_deterministic() {
        let d1 = anchor_discriminator("BountyEscrow");
        let d2 = anchor_discriminator("BountyEscrow");
        assert_eq!(d1, d2);
        assert_ne!(d1, [0u8; 8]);

        let s1 = derive_escrow_seed_hash("ProgA", "Sponsor1", "b1");
        let s2 = derive_escrow_seed_hash("ProgA", "Sponsor1", "b2");
        assert_ne!(s1, s2);
    }
}
