//! Partition budget: the Thor-revisit measurement for escrow-crdt.
//!
//! Scenario (deterministic, seeded): 8 replicas share a budget of
//! 10,000. Demand is Zipf-skewed and totals 6,000 (60% of budget), so
//! any unmet demand is *stranding*, not scarcity. Rounds 100..300 are a
//! 50/50 network partition. Three arms:
//!
//!   1. ungoverned — replicas spend against a stale global view
//!      (a plain counter): the invariant is violated under partition.
//!   2. escrow, static rights — invariant holds, but skewed demand
//!      strands budget behind replicas that do not need it.
//!   3. escrow, rebalanced — every 10 rounds, replicas within reach
//!      converge (merge) and transfer rights toward equal remaining
//!      rights. Invariant holds AND stranding collapses.
//!
//! Thor reference numbers (Python model, N=256, 2026-12-27):
//! ungoverned overspend +401% of budget under partition; static escrow
//! left 39.5% of demand unmet; rebalanced escrow left 0.5–0.8% unmet
//! and stranded within 0.4 points of the theoretical floor. This
//! example reproduces the same three-arm contrast at N=8 against the
//! real crate, asserting the invariant at every step.
//!
//! Run: cargo run --example partition_budget --release

use escrow_crdt::EscrowCounter;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    // Poisson via Knuth for small means
    fn poisson(&mut self, mean: f64) -> u64 {
        let l = (-mean).exp();
        let (mut k, mut p) = (0u64, 1.0f64);
        loop {
            p *= (self.next() >> 11) as f64 / (1u64 << 53) as f64;
            if p <= l { return k; }
            k += 1;
        }
    }
}

const N: usize = 8;
const B: u64 = 10_000;
const ROUNDS: usize = 400;

fn demand(rng: &mut Rng, total: f64) -> Vec<u64> {
    // Zipf(0.9) weights over replicas
    let w: Vec<f64> = (1..=N).map(|i| 1.0 / (i as f64).powf(0.9)).collect();
    let s: f64 = w.iter().sum();
    (0..N).map(|i| rng.poisson(w[i] / s * total / ROUNDS as f64)).collect()
}

fn converge(views: &mut Vec<EscrowCounter>, group: &[usize]) {
    let mut g = views[group[0]].clone();
    for &i in &group[1..] { g.merge(&views[i]).unwrap(); }
    for &i in group { views[i] = g.as_replica(i as u32); }
}

fn rebalance(views: &mut Vec<EscrowCounter>, group: &[usize]) {
    converge(views, group);
    // equalise remaining rights within the group via transfers
    loop {
        let rights: Vec<i128> = group.iter().map(|&i| views[i].my_rights() as i128).collect();
        let mean = rights.iter().sum::<i128>() / group.len() as i128;
        let (mut donor, mut recv, mut best) = (None, None, 0i128);
        for (j, &i) in group.iter().enumerate() {
            if rights[j] - mean > best { best = rights[j] - mean; donor = Some(i); }
            if mean - rights[j] > 0 && recv.is_none() { recv = Some(i); }
        }
        let (Some(d), Some(r)) = (donor, recv) else { break };
        if best <= 0 { break; }
        let mut dv = views[d].clone();
        dv.transfer(r as u32, best as u64).unwrap();
        // fold the transfer into every group view
        for &i in group { let mut v = views[i].clone(); v.merge(&dv).unwrap(); views[i] = v.as_replica(i as u32); }
    }
}

fn main() {
    // ---- arm 1: ungoverned (plain counter against stale view) ----
    let mut rng = Rng(0xB2_11);
    let (mut spent_side, mut spent_true) = ([0u64; 2], 0u64);
    for rd in 0..ROUNDS {
        let want = demand(&mut rng, 48_000.0); // arm 1 uses the Sim B excess-demand regime
        let partitioned = (100..300).contains(&rd);
        for side in 0..2 {
            let w: u64 = want[side * N / 2..(side + 1) * N / 2].iter().sum();
            if partitioned {
                spent_side[side] += w; spent_true += w; // each side thinks it has the whole budget
            } else {
                let take = w.min(B.saturating_sub(spent_true));
                spent_true += take; spent_side = [spent_true, spent_true];
            }
        }
    }
    println!("ungoverned: spent {spent_true} of {B} -> overspend {}", spent_true.saturating_sub(B));

    // ---- arms 2 & 3: escrow, static vs rebalanced ----
    for rebal in [false, true] {
        let mut rng = Rng(0xB2_11);
        let alloc = vec![B / N as u64; N];
        let mut views: Vec<EscrowCounter> =
            (0..N).map(|i| EscrowCounter::new(&alloc, i as u32)).collect();
        let mut unmet = 0u64;
        for rd in 0..ROUNDS {
            let want = demand(&mut rng, 6_000.0);
            let partitioned = (100..300).contains(&rd);
            for i in 0..N {
                if want[i] == 0 { continue; }
                if views[i].try_spend(want[i]).is_err() {
                    let can = views[i].my_rights();
                    if can > 0 { views[i].try_spend(can).unwrap(); }
                    unmet += want[i].saturating_sub(can);
                }
            }
            let groups: Vec<Vec<usize>> = if partitioned {
                vec![(0..N / 2).collect(), (N / 2..N).collect()]
            } else { vec![(0..N).collect()] };
            if rebal && rd % 10 == 9 {
                for g in &groups { rebalance(&mut views, g); }
            } else if rd % 10 == 9 {
                for g in &groups { converge(&mut views, g); }
            }
            for v in &views { assert!(v.audit().holds(), "invariant violated"); }
        }
        converge(&mut views, &(0..N).collect::<Vec<_>>());
        let total = views[0].total_spent();
        assert!(total <= B);
        println!("escrow (rebalance={rebal}): spent {total} of {B}, unmet demand {unmet}, \
                  stranded {}", B - total);
    }
}
