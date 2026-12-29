use escrow_crdt::{BoundedPool, EscrowCounter, EscrowError};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn partition_spend_never_overdraws() {
    // The failure a PN-counter cannot prevent: both sides spend the
    // whole budget while partitioned.
    let alloc = [50, 50];
    let mut a = EscrowCounter::new(&alloc, 0);
    let mut b = EscrowCounter::new(&alloc, 1);
    a.try_spend(50).unwrap();
    b.try_spend(50).unwrap();
    a.merge(&b).unwrap();
    b.merge(&a).unwrap();
    assert_eq!(a.total_spent(), 100);
    assert_eq!(a.remaining(), 0);
    assert!(a.audit().holds() && b.audit().holds());
    assert_eq!(a.fingerprint(), b.fingerprint());
}

#[test]
fn spend_beyond_rights_refused_without_state_change() {
    let mut a = EscrowCounter::new(&[10, 90], 0);
    let before = a.fingerprint();
    assert_eq!(
        a.try_spend(11),
        Err(EscrowError::InsufficientRights {
            held: 10,
            requested: 11
        })
    );
    assert_eq!(a.fingerprint(), before);
}

#[test]
fn transfer_moves_spending_power() {
    let alloc = [100, 0];
    let mut a = EscrowCounter::new(&alloc, 0);
    let mut b = EscrowCounter::new(&alloc, 1);
    assert!(b.try_spend(1).is_err());
    a.transfer(1, 30).unwrap();
    b.merge(&a).unwrap();
    assert_eq!(b.my_rights(), 30);
    b.try_spend(30).unwrap();
    a.merge(&b).unwrap();
    assert_eq!(a.total_spent(), 30);
    assert_eq!(a.my_rights(), 70);
    assert!(a.audit().holds());
}

#[test]
fn genesis_mismatch_rejected() {
    let mut a = EscrowCounter::new(&[10, 10], 0);
    let b = EscrowCounter::new(&[10, 11], 1);
    assert_eq!(a.merge(&b), Err(EscrowError::GenesisMismatch));
}

#[test]
fn bounded_pool_respects_floor() {
    let alloc = [30, 30];
    let mut a = BoundedPool::new(100, 40, &alloc, 0);
    let mut b = BoundedPool::new(100, 40, &alloc, 1);
    a.try_take(30).unwrap();
    b.try_take(30).unwrap();
    a.merge(&b).unwrap();
    assert_eq!(a.level(), 40);
    assert!(a.audit().holds());
}

/// Property test: random spends/transfers/merges across 5 replicas
/// under arbitrary partition schedules. After every operation the
/// invariant holds in every replica's local view; after full gossip
/// all fingerprints agree (convergence) and spent ≤ budget.
#[test]
fn random_partition_schedules_preserve_invariant() {
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let alloc = [40u64, 25, 15, 10, 10];
        let n = alloc.len();
        let mut reps: Vec<EscrowCounter> = (0..n as u32)
            .map(|i| EscrowCounter::new(&alloc, i))
            .collect();
        for _step in 0..400 {
            let i = rng.below(n as u64) as usize;
            match rng.below(3) {
                0 => {
                    let amt = 1 + rng.below(20);
                    let _ = reps[i].try_spend(amt);
                }
                1 => {
                    let to = rng.below(n as u64) as u32;
                    let amt = 1 + rng.below(20);
                    let _ = reps[i].transfer(to, amt);
                }
                _ => {
                    let j = rng.below(n as u64) as usize;
                    let other = reps[j].clone();
                    reps[i].merge(&other).unwrap();
                }
            }
            for r in &reps {
                assert!(r.audit().holds(), "seed {seed}: {:?}", r.audit());
                assert!(r.total_spent() <= 100);
            }
        }
        // Full gossip: merge everyone into everyone, twice.
        for _ in 0..2 {
            let snapshot = reps.clone();
            for r in reps.iter_mut() {
                for s in &snapshot {
                    r.merge(s).unwrap();
                }
            }
        }
        let fp = reps[0].fingerprint();
        for r in &reps {
            assert_eq!(r.fingerprint(), fp, "seed {seed} diverged");
            assert!(r.audit().holds());
        }
        // Merge idempotence + commutativity on the converged state.
        let mut x = reps[0].clone();
        x.merge(&reps[1]).unwrap();
        assert_eq!(x.fingerprint(), fp);
    }
}
