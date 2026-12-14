//! Mempool policy: size limits, fee-rate eviction, and block template order.
//! Puzzle reveals have deadlines, so they get their own quota and go first in templates.
use crate::store::reveal_round;
use rime_chain::block::SignedTx;
use rime_chain::chain::MAX_WEIGHT;
use rime_core::hash::H48;
use std::cmp::Ordering;
use std::collections::HashSet;

/// Most ordinary transactions held at once.
pub const MAX_TXS: usize = 1000;
/// Most total weight of ordinary transactions held at once: four full blocks.
pub const MAX_WEIGHT_HELD: usize = 4 * MAX_WEIGHT;
/// Most puzzle reveals held at once. They are never evicted for fee rate.
pub const MAX_REVEALS: usize = 200;

fn is_reveal(t: &SignedTx) -> bool {
    reveal_round(t).is_some()
}

/// Compares fee rates (fee per weight unit) exactly, without division.
fn by_rate(a: &SignedTx, b: &SignedTx) -> Ordering {
    (a.tx.fee as u128 * b.weight() as u128).cmp(&(b.tx.fee as u128 * a.weight() as u128))
}

/// Makes room for `t`, which must already be valid after `pending`. Evicts the lowest fee-rate
/// ordinary transactions that nothing else in the pool spends, as long as each pays a lower rate
/// than `t`. Returns the evicted transaction IDs, or an error if `t` cannot fit.
pub fn admit(pending: &mut Vec<SignedTx>, t: &SignedTx) -> Result<Vec<H48>, String> {
    if is_reveal(t) {
        if pending.iter().filter(|p| is_reveal(p)).count() >= MAX_REVEALS {
            return Err("too many pending puzzle reveals, try again later".into());
        }
        pending.push(t.clone());
        return Ok(vec![]);
    }
    let parents: HashSet<H48> = t.tx.inputs.iter().map(|i| i.prev_txid).collect();
    // Work on a copy so a transaction that still cannot fit evicts nothing.
    let (mut pool, mut evicted) = (pending.clone(), vec![]);
    loop {
        let ordinary = pool.iter().filter(|p| !is_reveal(p));
        let (count, weight) = ordinary.fold((0, 0), |(n, w), p| (n + 1, w + p.weight()));
        if count < MAX_TXS && weight + t.weight() <= MAX_WEIGHT_HELD {
            break;
        }
        let spent: HashSet<H48> = pool.iter().flat_map(|p| p.tx.inputs.iter().map(|i| i.prev_txid)).collect();
        let victim = pool
            .iter()
            .enumerate()
            .filter(|(_, p)| !is_reveal(p))
            .map(|(i, p)| (i, p, p.tx.txid()))
            .filter(|(_, _, id)| !spent.contains(id) && !parents.contains(id))
            .min_by(|a, b| by_rate(a.1, b.1));
        match victim {
            Some((i, p, id)) if by_rate(p, t) == Ordering::Less => {
                pool.remove(i);
                evicted.push(id);
            }
            _ => return Err("mempool full, raise the fee rate or try again later".into()),
        }
    }
    pool.push(t.clone());
    *pending = pool;
    Ok(evicted)
}

/// The order block templates consider transactions: reveals first, then by fee rate.
/// The template retries skipped transactions, so a child sorted before its parent still fits.
pub fn ordered(pending: &[SignedTx]) -> Vec<SignedTx> {
    let mut v = pending.to_vec();
    v.sort_by(|a, b| is_reveal(b).cmp(&is_reveal(a)).then_with(|| by_rate(b, a)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use rime_core::tx::{Input, Output, POLICY_V0, Tx};

    fn tx(prev: u8, fee: u64) -> SignedTx {
        SignedTx::new(
            Tx {
                inputs: vec![Input { prev_txid: [prev; 48], prev_index: 0, sequence: 0 }],
                outputs: vec![Output { value: 1, policy_version: POLICY_V0, policy_root: [0; 48] }],
                aux: vec![], lock_height: 0, fee,
            },
            vec![],
        )
    }

    #[test]
    fn evicts_the_cheapest_leaf_only_for_a_better_rate() {
        let mut pool: Vec<SignedTx> = (0..MAX_TXS).map(|i| tx(i as u8, 1_000 + i as u64)).collect();
        assert!(admit(&mut pool, &tx(250, 500)).is_err());
        assert_eq!(pool.len(), MAX_TXS);
        let evicted = admit(&mut pool, &tx(251, 5_000)).unwrap();
        assert_eq!(evicted, vec![tx(0, 1_000).tx.txid()]);
        assert_eq!(pool.len(), MAX_TXS);
        // A transaction spending the cheapest one protects it.
        let cheapest = tx(1, 1_001).tx.txid();
        let mut child = tx(0, 9_000);
        child.tx.inputs[0].prev_txid = cheapest;
        assert_eq!(admit(&mut pool, &child).unwrap(), vec![tx(2, 1_002).tx.txid()]);
    }

    #[test]
    fn higher_rates_come_first() {
        let order = ordered(&[tx(1, 10), tx(2, 30), tx(3, 20)]);
        assert_eq!(order.iter().map(|t| t.tx.fee).collect::<Vec<_>>(), [30, 20, 10]);
    }
}
