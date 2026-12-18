//! BountyRail core: Solana-oriented USDC escrow primitive for AI-agent bounty settlement.
//!
//! Sponsor locks USDC to `sha256(canonical(WorkReceipt))`.
//! Worker agent claims by revealing a valid receipt preimage matching both the commitment
//! and the configured `ReceiptPolicy`. Timeout refunds the sponsor; optional arbitrator
//! resolves disputed escrows.

pub mod ledger;
pub mod solana_layout;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub type Amount = u64;
pub type Slot = u64;
pub type FeeBps = u16;

pub const MAX_FEE_BPS: FeeBps = 1_000; // 10% protocol safety cap

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EscrowStatus {
    Open,
    Funded,
    Disputed,
    Claimed,
    Refunded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptPolicy {
    pub min_tests_passed: u32,
    pub max_tests_failed: u32,
    pub require_full_git_sha: bool,
    pub required_repo_prefix: Option<String>,
}

impl Default for ReceiptPolicy {
    fn default() -> Self {
        Self {
            min_tests_passed: 1,
            max_tests_failed: 0,
            require_full_git_sha: true,
            required_repo_prefix: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayoutSplit {
    pub gross_amount: Amount,
    pub protocol_fee: Amount,
    pub claimant_net: Amount,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Escrow {
    pub id: String,
    pub sponsor: String,
    pub claimant: Option<String>,
    pub arbitrator: Option<String>,
    pub result_commitment: String,
    pub amount: Amount,
    pub fee_bps: FeeBps,
    pub created_slot: Slot,
    pub timeout_slot: Slot,
    pub status: EscrowStatus,
    pub policy: ReceiptPolicy,
    pub memo: String,
    pub dispute_reason: Option<String>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EscrowError {
    #[error("escrow is not open for funding")]
    NotOpen,
    #[error("escrow is not funded")]
    NotFunded,
    #[error("escrow is not disputed")]
    NotDisputed,
    #[error("amount must be > 0")]
    ZeroAmount,
    #[error("fee_bps {0} exceeds safety cap {MAX_FEE_BPS}")]
    FeeTooHigh(FeeBps),
    #[error("timeout slot must be strictly after created slot")]
    BadTimeout,
    #[error("commitment must be 64 lowercase hex chars (sha256)")]
    BadCommitment,
    #[error("result preimage does not match commitment")]
    CommitmentMismatch,
    #[error("timeout not reached yet (now={now}, timeout={timeout})")]
    TimeoutNotReached { now: Slot, timeout: Slot },
    #[error("escrow already terminal: {0:?}")]
    AlreadyTerminal(EscrowStatus),
    #[error("claimant required")]
    MissingClaimant,
    #[error("arbitrator not configured on this escrow")]
    NoArbitrator,
    #[error("unauthorized arbitrator: expected {expected}, got {got}")]
    UnauthorizedArbitrator { expected: String, got: String },
    #[error("receipt policy violated: {0}")]
    PolicyViolation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateParams {
    pub id: String,
    pub sponsor: String,
    pub result_commitment: String,
    pub amount: Amount,
    pub created_slot: Slot,
    pub timeout_slot: Slot,
    pub memo: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateParamsV2 {
    pub id: String,
    pub sponsor: String,
    pub arbitrator: Option<String>,
    pub result_commitment: String,
    pub amount: Amount,
    pub fee_bps: FeeBps,
    pub created_slot: Slot,
    pub timeout_slot: Slot,
    pub policy: ReceiptPolicy,
    pub memo: String,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

pub fn normalize_commitment(hex_str: &str) -> Result<String, EscrowError> {
    let s = hex_str.trim().to_lowercase();
    if s.len() != 64 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(EscrowError::BadCommitment);
    }
    Ok(s)
}

pub fn compute_payout_split(gross_amount: Amount, fee_bps: FeeBps) -> Result<PayoutSplit, EscrowError> {
    if fee_bps > MAX_FEE_BPS {
        return Err(EscrowError::FeeTooHigh(fee_bps));
    }
    let fee = ((gross_amount as u128) * (fee_bps as u128) / 10_000u128) as Amount;
    let net = gross_amount.saturating_sub(fee);
    Ok(PayoutSplit {
        gross_amount,
        protocol_fee: fee,
        claimant_net: net,
    })
}

impl Escrow {
    pub fn create(p: CreateParams) -> Result<Self, EscrowError> {
        Self::create_v2(CreateParamsV2 {
            id: p.id,
            sponsor: p.sponsor,
            arbitrator: None,
            result_commitment: p.result_commitment,
            amount: p.amount,
            fee_bps: 100, // default 1.00% protocol fee
            created_slot: p.created_slot,
            timeout_slot: p.timeout_slot,
            policy: ReceiptPolicy::default(),
            memo: p.memo,
        })
    }

    pub fn create_v2(p: CreateParamsV2) -> Result<Self, EscrowError> {
        if p.amount == 0 {
            return Err(EscrowError::ZeroAmount);
        }
        if p.fee_bps > MAX_FEE_BPS {
            return Err(EscrowError::FeeTooHigh(p.fee_bps));
        }
        if p.timeout_slot <= p.created_slot {
            return Err(EscrowError::BadTimeout);
        }
        let commitment = normalize_commitment(&p.result_commitment)?;
        Ok(Self {
            id: p.id,
            sponsor: p.sponsor,
            claimant: None,
            arbitrator: p.arbitrator,
            result_commitment: commitment,
            amount: p.amount,
            fee_bps: p.fee_bps,
            created_slot: p.created_slot,
            timeout_slot: p.timeout_slot,
            status: EscrowStatus::Open,
            policy: p.policy,
            memo: p.memo,
            dispute_reason: None,
        })
    }

    pub fn fund(&mut self) -> Result<(), EscrowError> {
        match self.status {
            EscrowStatus::Open => {
                self.status = EscrowStatus::Funded;
                Ok(())
            }
            other => Err(EscrowError::AlreadyTerminal(other)),
        }
    }

    pub fn claim(&mut self, claimant: impl Into<String>, preimage: &[u8]) -> Result<Amount, EscrowError> {
        let split = self.claim_with_split(claimant, preimage)?;
        Ok(split.gross_amount)
    }

    pub fn claim_with_split(
        &mut self,
        claimant: impl Into<String>,
        preimage: &[u8],
    ) -> Result<PayoutSplit, EscrowError> {
        if self.status != EscrowStatus::Funded {
            return Err(match self.status {
                EscrowStatus::Open => EscrowError::NotFunded,
                other => EscrowError::AlreadyTerminal(other),
            });
        }
        let got = sha256_hex(preimage);
        if got != self.result_commitment {
            return Err(EscrowError::CommitmentMismatch);
        }
        let claimant = claimant.into();
        if claimant.trim().is_empty() {
            return Err(EscrowError::MissingClaimant);
        }
        let split = compute_payout_split(self.amount, self.fee_bps)?;
        self.claimant = Some(claimant);
        self.status = EscrowStatus::Claimed;
        Ok(split)
    }

    pub fn claim_receipt(
        &mut self,
        claimant: impl Into<String>,
        receipt: &WorkReceipt,
    ) -> Result<PayoutSplit, EscrowError> {
        receipt.validate(&self.policy)?;
        self.claim_with_split(claimant, &receipt.canonical_bytes())
    }

    pub fn open_dispute(&mut self, reason: impl Into<String>) -> Result<(), EscrowError> {
        if self.status != EscrowStatus::Funded {
            return Err(match self.status {
                EscrowStatus::Open => EscrowError::NotFunded,
                other => EscrowError::AlreadyTerminal(other),
            });
        }
        if self.arbitrator.is_none() {
            return Err(EscrowError::NoArbitrator);
        }
        self.dispute_reason = Some(reason.into());
        self.status = EscrowStatus::Disputed;
        Ok(())
    }

    pub fn resolve_dispute(
        &mut self,
        caller: &str,
        release_to_claimant: Option<String>,
    ) -> Result<PayoutSplit, EscrowError> {
        if self.status != EscrowStatus::Disputed {
            return Err(EscrowError::NotDisputed);
        }
        let arb = self.arbitrator.as_deref().ok_or(EscrowError::NoArbitrator)?;
        if caller != arb {
            return Err(EscrowError::UnauthorizedArbitrator {
                expected: arb.to_string(),
                got: caller.to_string(),
            });
        }
        match release_to_claimant {
            Some(claimant) => {
                if claimant.trim().is_empty() {
                    return Err(EscrowError::MissingClaimant);
                }
                let split = compute_payout_split(self.amount, self.fee_bps)?;
                self.claimant = Some(claimant);
                self.status = EscrowStatus::Claimed;
                Ok(split)
            }
            None => {
                self.status = EscrowStatus::Refunded;
                Ok(PayoutSplit {
                    gross_amount: self.amount,
                    protocol_fee: 0,
                    claimant_net: 0,
                })
            }
        }
    }

    pub fn refund(&mut self, now_slot: Slot) -> Result<Amount, EscrowError> {
        if self.status != EscrowStatus::Funded {
            return Err(match self.status {
                EscrowStatus::Open => EscrowError::NotFunded,
                other => EscrowError::AlreadyTerminal(other),
            });
        }
        if now_slot < self.timeout_slot {
            return Err(EscrowError::TimeoutNotReached {
                now: now_slot,
                timeout: self.timeout_slot,
            });
        }
        self.status = EscrowStatus::Refunded;
        Ok(self.amount)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkReceipt {
    pub bounty_id: String,
    pub artifact_uri: String,
    pub tests_passed: u32,
    pub tests_failed: u32,
    pub git_sha: String,
}

impl WorkReceipt {
    pub fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("receipt serializes")
    }

    pub fn commitment(&self) -> String {
        sha256_hex(&self.canonical_bytes())
    }

    pub fn validate(&self, policy: &ReceiptPolicy) -> Result<(), EscrowError> {
        if self.bounty_id.trim().is_empty() {
            return Err(EscrowError::PolicyViolation("bounty_id is empty".into()));
        }
        if self.tests_passed < policy.min_tests_passed {
            return Err(EscrowError::PolicyViolation(format!(
                "tests_passed {} < min_tests_passed {}",
                self.tests_passed, policy.min_tests_passed
            )));
        }
        if self.tests_failed > policy.max_tests_failed {
            return Err(EscrowError::PolicyViolation(format!(
                "tests_failed {} > max_tests_failed {}",
                self.tests_failed, policy.max_tests_failed
            )));
        }
        if policy.require_full_git_sha {
            let s = self.git_sha.trim();
            if s.len() != 40 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(EscrowError::PolicyViolation(
                    "git_sha must be 40 hex chars".into(),
                ));
            }
        }
        if let Some(prefix) = &policy.required_repo_prefix {
            if !self.artifact_uri.starts_with(prefix) {
                return Err(EscrowError::PolicyViolation(format!(
                    "artifact_uri must start with {prefix}"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_receipt() -> WorkReceipt {
        WorkReceipt {
            bounty_id: "gh-issue-998".into(),
            artifact_uri: "https://github.com/example/pr/42".into(),
            tests_passed: 159,
            tests_failed: 0,
            git_sha: "0123456789abcdef0123456789abcdef01234567".into(),
        }
    }

    fn funded_escrow(r: &WorkReceipt) -> Escrow {
        let mut e = Escrow::create(CreateParams {
            id: "esc-1".into(),
            sponsor: "SponsorWallet111111111111111111111111111111".into(),
            result_commitment: r.commitment(),
            amount: 500_000_000, // 500 USDC (6 decimals)
            created_slot: 100,
            timeout_slot: 200,
            memo: "fix issue #998".into(),
        })
        .unwrap();
        e.fund().unwrap();
        e
    }

    #[test]
    fn happy_path_claim_with_receipt_and_fee_split() {
        let r = sample_receipt();
        let mut e = funded_escrow(&r);
        let split = e
            .claim_receipt("AgentWallet22222222222222222222222222222222", &r)
            .unwrap();
        assert_eq!(split.gross_amount, 500_000_000);
        assert_eq!(split.protocol_fee, 5_000_000); // 1% = 5 USDC
        assert_eq!(split.claimant_net, 495_000_000); // 495 USDC
        assert_eq!(e.status, EscrowStatus::Claimed);
        assert_eq!(
            e.claimant.as_deref(),
            Some("AgentWallet22222222222222222222222222222222")
        );
    }

    #[test]
    fn tamper_rejection() {
        let r = sample_receipt();
        let mut e = funded_escrow(&r);
        let mut tampered = r.clone();
        tampered.tests_passed = 160;
        let err = e.claim_receipt("AgentWallet", &tampered).unwrap_err();
        assert_eq!(err, EscrowError::CommitmentMismatch);
        assert_eq!(e.status, EscrowStatus::Funded);
    }

    #[test]
    fn policy_rejects_failing_tests_and_short_sha() {
        let mut r = sample_receipt();
        r.tests_failed = 1;
        let mut e = funded_escrow(&r);
        assert!(matches!(
            e.claim_receipt("AgentWallet", &r),
            Err(EscrowError::PolicyViolation(_))
        ));

        let mut r2 = sample_receipt();
        r2.git_sha = "deadbeef".into();
        let mut e2 = funded_escrow(&r2);
        assert!(matches!(
            e2.claim_receipt("AgentWallet", &r2),
            Err(EscrowError::PolicyViolation(_))
        ));
    }

    #[test]
    fn policy_enforces_repo_prefix() {
        let r = sample_receipt();
        let mut e = Escrow::create_v2(CreateParamsV2 {
            id: "esc-prefix".into(),
            sponsor: "Sponsor".into(),
            arbitrator: None,
            result_commitment: r.commitment(),
            amount: 100_000_000,
            fee_bps: 50,
            created_slot: 10,
            timeout_slot: 20,
            policy: ReceiptPolicy {
                required_repo_prefix: Some("https://github.com/myorg/".into()),
                ..ReceiptPolicy::default()
            },
            memo: "prefix check".into(),
        })
        .unwrap();
        e.fund().unwrap();
        assert!(matches!(
            e.claim_receipt("Agent", &r),
            Err(EscrowError::PolicyViolation(_))
        ));
    }

    #[test]
    fn timeout_refund_boundary() {
        let r = sample_receipt();
        let mut e = funded_escrow(&r);
        assert_eq!(
            e.refund(199),
            Err(EscrowError::TimeoutNotReached {
                now: 199,
                timeout: 200
            })
        );
        assert_eq!(e.refund(200), Ok(500_000_000));
        assert_eq!(e.status, EscrowStatus::Refunded);
        assert_eq!(
            e.claim("Agent", &r.canonical_bytes()),
            Err(EscrowError::AlreadyTerminal(EscrowStatus::Refunded))
        );
    }

    #[test]
    fn dispute_and_arbitration_flow() {
        let r = sample_receipt();
        let mut e = Escrow::create_v2(CreateParamsV2 {
            id: "esc-arb".into(),
            sponsor: "Sponsor".into(),
            arbitrator: Some("ArbDao999".into()),
            result_commitment: r.commitment(),
            amount: 200_000_000,
            fee_bps: 100,
            created_slot: 10,
            timeout_slot: 50,
            policy: ReceiptPolicy::default(),
            memo: "dispute test".into(),
        })
        .unwrap();
        e.fund().unwrap();
        e.open_dispute("CI logs contested").unwrap();
        assert_eq!(e.status, EscrowStatus::Disputed);

        // Unauthorized arbitrator fails
        assert!(matches!(
            e.resolve_dispute("RandomUser", Some("Agent1".into())),
            Err(EscrowError::UnauthorizedArbitrator { .. })
        ));

        // Authorized arbitrator releases to claimant
        let split = e.resolve_dispute("ArbDao999", Some("Agent1".into())).unwrap();
        assert_eq!(split.claimant_net, 198_000_000);
        assert_eq!(e.status, EscrowStatus::Claimed);
    }

    #[test]
    fn rejects_invalid_create_params() {
        let r = sample_receipt();
        assert_eq!(
            Escrow::create(CreateParams {
                id: "z".into(),
                sponsor: "s".into(),
                result_commitment: r.commitment(),
                amount: 0,
                created_slot: 1,
                timeout_slot: 2,
                memo: "".into(),
            }),
            Err(EscrowError::ZeroAmount)
        );
        assert_eq!(
            Escrow::create(CreateParams {
                id: "t".into(),
                sponsor: "s".into(),
                result_commitment: r.commitment(),
                amount: 10,
                created_slot: 10,
                timeout_slot: 10,
                memo: "".into(),
            }),
            Err(EscrowError::BadTimeout)
        );
        assert_eq!(
            Escrow::create(CreateParams {
                id: "c".into(),
                sponsor: "s".into(),
                result_commitment: "not-a-sha256".into(),
                amount: 10,
                created_slot: 1,
                timeout_slot: 2,
                memo: "".into(),
            }),
            Err(EscrowError::BadCommitment)
        );
        assert_eq!(
            compute_payout_split(1_000_000, MAX_FEE_BPS + 1),
            Err(EscrowError::FeeTooHigh(MAX_FEE_BPS + 1))
        );
    }
}
