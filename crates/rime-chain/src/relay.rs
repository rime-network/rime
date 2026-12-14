//! Relay policy: rules stricter than consensus that keep soft-fork extension points unused until activated.
use crate::block::SignedTx;
use crate::chain::MAX_WEIGHT;
use rime_core::policy::Expr;
use rime_core::tx::{Aux, POLICY_V0};
use rime_core::witness::Witness;

/// Largest transaction relayed, so a single transaction cannot fill a block.
pub const MAX_STANDARD_WEIGHT: usize = MAX_WEIGHT / 5;
/// Minimum fee rate relayed, in grains per weight unit. A full block of spam costs 0.2 RIME.
pub const FEE_RATE: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonStandard {
    Weight,
    /// The fee is below [`FEE_RATE`] per weight unit.
    Fee,
    /// An output uses a policy version reserved for future soft forks.
    PolicyVersion,
    /// An aux record has a type reserved for future soft forks.
    AuxType,
    /// A witness reveals an unassigned algorithm, or one that has sunset.
    Algorithm,
}

/// Checks relay policy. Consensus validity is checked separately.
pub fn check(t: &SignedTx, sunset: &[u16]) -> Result<(), NonStandard> {
    if t.weight() > MAX_STANDARD_WEIGHT {
        return Err(NonStandard::Weight);
    }
    if t.tx.fee < t.weight() as u64 * FEE_RATE {
        return Err(NonStandard::Fee);
    }
    if t.tx.outputs.iter().any(|o| o.policy_version != POLICY_V0) {
        return Err(NonStandard::PolicyVersion);
    }
    if t.tx.aux.iter().any(|a| matches!(a, Aux::Other { .. })) {
        return Err(NonStandard::AuxType);
    }
    for w in &t.witnesses {
        if let Witness::Full(r) = w
            && Expr::decode(&r.leaf).is_ok_and(|l| l.has_unknown_alg() || l.uses_any(sunset))
        {
            return Err(NonStandard::Algorithm);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rime_core::tx::{Input, Output, Tx};

    #[test]
    fn reserved_extensions_do_not_relay() {
        let base = Tx {
            inputs: vec![Input { prev_txid: [1; 48], prev_index: 0, sequence: 0 }],
            outputs: vec![Output { value: 1, policy_version: POLICY_V0, policy_root: [2; 48] }],
            aux: vec![], lock_height: 0, fee: 0,
        };
        let check = |tx: &Tx| {
            let mut t = SignedTx::new(tx.clone(), vec![]);
            t.tx.fee = t.weight() as u64 * FEE_RATE;
            check(&t, &[])
        };
        assert_eq!(check(&base), Ok(()));
        let mut cheap = SignedTx::new(base.clone(), vec![]);
        cheap.tx.fee = cheap.weight() as u64 * FEE_RATE - 1;
        assert_eq!(super::check(&cheap, &[]), Err(NonStandard::Fee));
        let mut t = base.clone();
        t.outputs[0].policy_version = 1;
        assert_eq!(check(&t), Err(NonStandard::PolicyVersion));
        let mut t = base.clone();
        t.aux.push(Aux::Other { ty: 9, data: vec![] });
        assert_eq!(check(&t), Err(NonStandard::AuxType));
    }
}
