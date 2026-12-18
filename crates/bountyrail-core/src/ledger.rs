//! Multi-escrow in-memory/JSON ledger with audit events and protocol revenue accounting.

use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};
use crate::{Amount, CreateParamsV2, Escrow, EscrowError, PayoutSplit, Slot, WorkReceipt};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditEvent {
    Created { escrow_id: String, sponsor: String, amount: Amount },
    Funded { escrow_id: String, amount: Amount },
    Claimed { escrow_id: String, claimant: String, net: Amount, fee: Amount },
    Disputed { escrow_id: String, reason: String },
    Refunded { escrow_id: String, sponsor: String, amount: Amount },
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct EscrowLedger {
    pub escrows: BTreeMap<String, Escrow>,
    pub protocol_fees_collected: Amount,
    pub total_settled_volume: Amount,
    pub events: Vec<AuditEvent>,
}

impl EscrowLedger {
    pub fn open_and_fund(&mut self, params: CreateParamsV2) -> Result<&Escrow, EscrowError> {
        let id = params.id.clone();
        let sponsor = params.sponsor.clone();
        let amount = params.amount;
        let mut e = Escrow::create_v2(params)?;
        e.fund()?;
        self.events.push(AuditEvent::Created {
            escrow_id: id.clone(),
            sponsor,
            amount,
        });
        self.events.push(AuditEvent::Funded {
            escrow_id: id.clone(),
            amount,
        });
        self.escrows.insert(id.clone(), e);
        Ok(self.escrows.get(&id).unwrap())
    }

    pub fn claim_with_receipt(
        &mut self,
        escrow_id: &str,
        claimant: impl Into<String>,
        receipt: &WorkReceipt,
    ) -> Result<PayoutSplit, EscrowError> {
        let claimant = claimant.into();
        let e = self
            .escrows
            .get_mut(escrow_id)
            .ok_or(EscrowError::NotFunded)?;
        let split = e.claim_receipt(claimant.clone(), receipt)?;
        self.protocol_fees_collected += split.protocol_fee;
        self.total_settled_volume += split.gross_amount;
        self.events.push(AuditEvent::Claimed {
            escrow_id: escrow_id.to_string(),
            claimant,
            net: split.claimant_net,
            fee: split.protocol_fee,
        });
        Ok(split)
    }

    pub fn refund(&mut self, escrow_id: &str, now_slot: Slot) -> Result<Amount, EscrowError> {
        let e = self
            .escrows
            .get_mut(escrow_id)
            .ok_or(EscrowError::NotFunded)?;
        let sponsor = e.sponsor.clone();
        let amount = e.refund(now_slot)?;
        self.events.push(AuditEvent::Refunded {
            escrow_id: escrow_id.to_string(),
            sponsor,
            amount,
        });
        Ok(amount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ReceiptPolicy;

    #[test]
    fn ledger_tracks_volume_fees_and_events() {
        let mut ledger = EscrowLedger::default();
        let r = WorkReceipt {
            bounty_id: "b-1".into(),
            artifact_uri: "https://github.com/org/repo/pull/7".into(),
            tests_passed: 24,
            tests_failed: 0,
            git_sha: "1111111111111111111111111111111111111111".into(),
        };
        ledger
            .open_and_fund(CreateParamsV2 {
                id: "b-1".into(),
                sponsor: "SponsorA".into(),
                arbitrator: None,
                result_commitment: r.commitment(),
                amount: 1_000_000_000, // 1000 USDC
                fee_bps: 150,          // 1.5%
                created_slot: 100,
                timeout_slot: 500,
                policy: ReceiptPolicy::default(),
                memo: "PR #7".into(),
            })
            .unwrap();
        let split = ledger.claim_with_receipt("b-1", "AgentX", &r).unwrap();
        assert_eq!(split.protocol_fee, 15_000_000);
        assert_eq!(ledger.protocol_fees_collected, 15_000_000);
        assert_eq!(ledger.total_settled_volume, 1_000_000_000);
        assert_eq!(ledger.events.len(), 3);
    }
}
