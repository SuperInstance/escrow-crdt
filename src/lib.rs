//! Invariant-preserving coordination: an escrow (bounded-counter) CRDT.
//!
//! Ordinary CRDTs guarantee *convergence*: replicas that have seen the
//! same updates agree. They say nothing about *invariants*. A plain
//! PN-counter shared by three agents with a budget of 100 tokens will
//! happily converge to −140 if each agent spends 80 while partitioned.
//! Convergence was never the hard part; not overdrawing is.
//!
//! This crate implements the escrow construction (O'Neil 1986;
//! Balegas et al., "Putting consistency back into eventual
//! consistency", EuroSys 2015): the budget is divided into *rights*
//! held by replicas. A replica may spend only rights it currently
//! holds, and may transfer rights to another replica. Rights are
//! neither created nor destroyed by spending or transferring, so the
//! invariant
//!
//! ```text
//! total_spent + total_rights_held == initial_budget
//! total_spent <= initial_budget
//! ```
//!
//! holds in *every* reachable state, including states formed by
//! merging replicas that spent concurrently under partition. Merge is
//! componentwise maximum of grow-only counters, hence commutative,
//! associative and idempotent: the usual CRDT laws, plus the
//! invariant the plain counter cannot keep.
//!
//! The price is availability, and it is honest: a replica with no
//! rights cannot spend even if the global budget is unspent elsewhere.
//! That is the fundamental trade (a bounded counter cannot be both
//! always-available and never-negative under partition), made
//! explicit instead of discovered in production.
//!
//! # Example
//!
//! ```
//! use escrow_crdt::EscrowCounter;
//!
//! // 100 tokens split between two agents.
//! let mut a = EscrowCounter::new(&[60, 40], 0);
//! let mut b = EscrowCounter::new(&[60, 40], 1);
//!
//! // Partition: each spends against its own rights.
//! a.try_spend(60).unwrap();
//! b.try_spend(40).unwrap();
//! assert!(a.try_spend(1).is_err()); // no rights left locally
//!
//! // Heal: merge converges and the budget was never overdrawn.
//! a.merge(&b).unwrap();
//! assert_eq!(a.total_spent(), 100);
//! assert_eq!(a.remaining(), 0);
//! assert!(a.audit().holds());
//! ```
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;

/// Identifier of a replica. Ids are positions in the genesis
/// allocation slice: replica `i` starts with `allocation[i]` rights.
pub type ReplicaId = u32;

/// Why an operation was refused. Refusals are the point: an operation
/// that would break the invariant is rejected *locally*, before it
/// can enter the replicated state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscrowError {
    /// Spending or transferring more rights than this replica holds.
    InsufficientRights { held: u64, requested: u64 },
    /// Merging states born from different genesis allocations.
    GenesisMismatch,
    /// Replica id outside the genesis allocation.
    UnknownReplica(ReplicaId),
    /// Zero-amount spend/transfer (almost always a bug upstream).
    ZeroAmount,
    /// Checked arithmetic overflowed `u64`.
    Overflow,
}

impl fmt::Display for EscrowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EscrowError::InsufficientRights { held, requested } => {
                write!(f, "insufficient rights: held {held}, requested {requested}")
            }
            EscrowError::GenesisMismatch => {
                write!(
                    f,
                    "cannot merge counters with different genesis allocations"
                )
            }
            EscrowError::UnknownReplica(r) => write!(f, "unknown replica {r}"),
            EscrowError::ZeroAmount => write!(f, "amount must be positive"),
            EscrowError::Overflow => write!(f, "arithmetic overflow"),
        }
    }
}
impl std::error::Error for EscrowError {}

/// Result of auditing a state against the conservation invariant.
/// An audit is a checkable claim about a state someone handed you;
/// it does not trust the path that produced the state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audit {
    pub initial_budget: u64,
    pub total_spent: u64,
    pub total_rights: u64,
    /// Rights held per replica; negative entries would mean the
    /// state was not produced by legal operations.
    pub rights: Vec<i128>,
}

impl Audit {
    /// The invariant: conservation holds and no replica is negative.
    pub fn holds(&self) -> bool {
        self.total_spent as u128 + self.total_rights as u128 == self.initial_budget as u128
            && self.rights.iter().all(|&r| r >= 0)
            && self.total_spent <= self.initial_budget
    }
}

/// An escrow bounded counter: a shared budget that replicas spend
/// from under partition without ever overdrawing it.
///
/// State is three grow-only components, merged by componentwise max:
///
/// * `spent[i]` — total spent by replica `i` (only `i` increments it),
/// * `transfers[(i, j)]` — total rights `i` has sent to `j`
///   (only `i` increments it).
///
/// Because each component has a single writer and only grows, merge
/// is a join in a semilattice: commutative, associative, idempotent.
/// Rights of replica `i` are derived, never stored:
///
/// ```text
/// rights(i) = allocation[i] + Σ_j transfers[(j, i)]
///             − Σ_j transfers[(i, j)] − spent[i]
/// ```
///
/// A replica spends/transfers only against its current derived
/// rights, and only it can increase its own `spent` / outgoing
/// transfers, while incoming transfers only ever grow. So
/// `rights(i) ≥ 0` in every merged state, and summing over `i` the
/// transfers cancel: `Σ spent + Σ rights = Σ allocation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrowCounter {
    allocation: Vec<u64>,
    me: ReplicaId,
    spent: Vec<u64>,
    transfers: BTreeMap<(ReplicaId, ReplicaId), u64>,
}

impl EscrowCounter {
    /// Create replica `me` of a counter whose genesis allocation is
    /// `allocation` (one entry per replica). Every replica must be
    /// constructed with the *same* allocation; merge enforces it.
    ///
    /// Panics if `me` is out of range or the allocation is empty —
    /// both are programmer errors at genesis, not runtime events.
    pub fn new(allocation: &[u64], me: ReplicaId) -> Self {
        assert!(!allocation.is_empty(), "allocation must not be empty");
        assert!((me as usize) < allocation.len(), "replica id out of range");
        EscrowCounter {
            allocation: allocation.to_vec(),
            me,
            spent: vec![0; allocation.len()],
            transfers: BTreeMap::new(),
        }
    }

    /// This replica's id.
    pub fn replica(&self) -> ReplicaId {
        self.me
    }

    /// Number of replicas in the genesis allocation.
    pub fn replicas(&self) -> usize {
        self.allocation.len()
    }

    /// Total budget fixed at genesis.
    pub fn initial_budget(&self) -> u64 {
        self.allocation.iter().sum()
    }

    /// Rights currently held by replica `r` in this state.
    /// Non-negative in every legally reachable state.
    pub fn rights_of(&self, r: ReplicaId) -> i128 {
        let mut rights = self.allocation[r as usize] as i128;
        for (&(from, to), &amt) in &self.transfers {
            if to == r {
                rights += amt as i128;
            }
            if from == r {
                rights -= amt as i128;
            }
        }
        rights - self.spent[r as usize] as i128
    }

    /// Rights held by this replica — the most it may spend or
    /// transfer right now without coordination.
    pub fn my_rights(&self) -> u64 {
        self.rights_of(self.me).max(0) as u64
    }

    /// Total spent by all replicas as known to this state.
    pub fn total_spent(&self) -> u64 {
        self.spent.iter().sum()
    }

    /// Budget not yet spent (wherever the rights currently sit).
    pub fn remaining(&self) -> u64 {
        self.initial_budget() - self.total_spent()
    }

    /// Spend `amount` of this replica's rights. Refused, with no
    /// state change, if the rights are not held locally — even if
    /// the global budget still has room elsewhere.
    pub fn try_spend(&mut self, amount: u64) -> Result<(), EscrowError> {
        if amount == 0 {
            return Err(EscrowError::ZeroAmount);
        }
        let held = self.my_rights();
        if amount > held {
            return Err(EscrowError::InsufficientRights {
                held,
                requested: amount,
            });
        }
        let slot = &mut self.spent[self.me as usize];
        *slot = slot.checked_add(amount).ok_or(EscrowError::Overflow)?;
        Ok(())
    }

    /// Transfer `amount` rights to replica `to`. The transfer is a
    /// grow-only record; it takes effect for `to` when this state
    /// merges into theirs. Until then the rights are in flight —
    /// held by nobody spendable, counted by the audit as held by
    /// the sender's counterparty entry, never double-counted.
    pub fn transfer(&mut self, to: ReplicaId, amount: u64) -> Result<(), EscrowError> {
        if amount == 0 {
            return Err(EscrowError::ZeroAmount);
        }
        if (to as usize) >= self.allocation.len() {
            return Err(EscrowError::UnknownReplica(to));
        }
        if to == self.me {
            return Ok(()); // transferring to self is a no-op
        }
        let held = self.my_rights();
        if amount > held {
            return Err(EscrowError::InsufficientRights {
                held,
                requested: amount,
            });
        }
        let slot = self.transfers.entry((self.me, to)).or_insert(0);
        *slot = slot.checked_add(amount).ok_or(EscrowError::Overflow)?;
        Ok(())
    }

    /// Merge another replica's state into this one (componentwise
    /// max). Commutative, associative, idempotent. Refuses states
    /// from a different genesis allocation.
    pub fn merge(&mut self, other: &EscrowCounter) -> Result<(), EscrowError> {
        if self.allocation != other.allocation {
            return Err(EscrowError::GenesisMismatch);
        }
        for (a, b) in self.spent.iter_mut().zip(&other.spent) {
            *a = (*a).max(*b);
        }
        for (&k, &v) in &other.transfers {
            let slot = self.transfers.entry(k).or_insert(0);
            *slot = (*slot).max(v);
        }
        Ok(())
    }

    /// A copy of this state re-homed to replica `me`, e.g. to hand
    /// a merged state to another replica or to fork for testing.
    pub fn as_replica(&self, me: ReplicaId) -> EscrowCounter {
        assert!((me as usize) < self.allocation.len());
        let mut c = self.clone();
        c.me = me;
        c
    }

    /// Audit this state against the conservation invariant.
    pub fn audit(&self) -> Audit {
        let rights: Vec<i128> = (0..self.allocation.len() as ReplicaId)
            .map(|r| self.rights_of(r))
            .collect();
        Audit {
            initial_budget: self.initial_budget(),
            total_spent: self.total_spent(),
            total_rights: rights.iter().filter(|&&r| r > 0).map(|&r| r as u64).sum(),
            rights,
        }
    }

    /// Deterministic fingerprint of the replicated state (genesis +
    /// spent + transfers), for convergence checks: two replicas
    /// with equal fingerprints hold equal state. FNV-1a; a
    /// consistency check, not a cryptographic commitment.
    pub fn fingerprint(&self) -> u64 {
        fn mix(h: &mut u64, x: u64) {
            for b in x.to_le_bytes() {
                *h ^= b as u64;
                *h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for &a in &self.allocation {
            mix(&mut h, a);
        }
        for &s in &self.spent {
            mix(&mut h, s);
        }
        for (&(f, t), &amt) in &self.transfers {
            mix(&mut h, f as u64);
            mix(&mut h, t as u64);
            mix(&mut h, amt);
        }
        h
    }
}

/// A budget pool with a *floor*: the counter may never drop below
/// `floor` (e.g. keep a reserve). Equivalent to an escrow counter
/// whose spendable budget is `initial − floor`; provided because
/// "never below X" is how the invariant is usually stated for
/// inventory, seats, and rate budgets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedPool {
    inner: EscrowCounter,
    floor: u64,
}

impl BoundedPool {
    /// Pool of `initial` units, never to drop below `floor`,
    /// genesis-split by `allocation` (must sum to `initial − floor`).
    pub fn new(initial: u64, floor: u64, allocation: &[u64], me: ReplicaId) -> Self {
        assert!(floor <= initial, "floor above initial value");
        assert_eq!(
            allocation.iter().sum::<u64>(),
            initial - floor,
            "allocation must sum to initial - floor"
        );
        BoundedPool {
            inner: EscrowCounter::new(allocation, me),
            floor,
        }
    }

    /// Current pool level as known to this state: `floor + remaining`.
    pub fn level(&self) -> u64 {
        self.floor + self.inner.remaining()
    }

    pub fn floor(&self) -> u64 {
        self.floor
    }
    pub fn my_rights(&self) -> u64 {
        self.inner.my_rights()
    }
    pub fn try_take(&mut self, amount: u64) -> Result<(), EscrowError> {
        self.inner.try_spend(amount)
    }
    pub fn transfer_rights(&mut self, to: ReplicaId, amount: u64) -> Result<(), EscrowError> {
        self.inner.transfer(to, amount)
    }
    pub fn merge(&mut self, other: &BoundedPool) -> Result<(), EscrowError> {
        if self.floor != other.floor {
            return Err(EscrowError::GenesisMismatch);
        }
        self.inner.merge(&other.inner)
    }
    pub fn audit(&self) -> Audit {
        self.inner.audit()
    }
}
