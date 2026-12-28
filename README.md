# escrow-crdt

**Convergence with the invariant kept.** Replicas spend from a shared
budget under network partition and merge afterwards — and the budget
is never overdrawn, in any interleaving, by construction.

```toml
[dependencies]
escrow-crdt = "0.1"
```

## Why this exists

CRDT libraries (`automerge`, `yrs`) solve *convergence*: replicas that
have seen the same updates agree. They do not solve *invariants*. A
PN-counter shared by agents with a 100-token budget converges
beautifully to −140 if two partitioned agents each spend 80. The
2026-12-27 SuperInstance scouting report
(`synergy-brainstorming/SCOUTING.md`) found no Rust crate for
invariant-preserving coordination: `gossip` last shipped in 2020,
`push-sum` does not exist, and the convergence libraries explicitly
leave budget conservation to you. The escrow construction is known in
the literature (O'Neil's escrow method, 1986; Balegas et al., EuroSys
2015) but was not available as a small, auditable Rust primitive.

## The idea

Divide the budget into **rights** held by replicas at genesis. A
replica may spend only rights it holds, and may transfer rights to a
peer. Spending and transferring neither create nor destroy rights, so

```text
total_spent + total_rights_held == initial_budget
total_spent <= initial_budget
```

holds in every reachable state — including merges of replicas that
spent concurrently while partitioned. State is grow-only
(per-replica spent counters and a transfer matrix, each component
single-writer), merged by componentwise maximum, so merge is
commutative, associative and idempotent: the CRDT laws, plus the
invariant.

## Quick start

```rust
use escrow_crdt::EscrowCounter;

// 100 tokens, genesis-split 60/40 between two agents.
let mut a = EscrowCounter::new(&[60, 40], 0);
let mut b = EscrowCounter::new(&[60, 40], 1);

// Partition: each spends against its own rights.
a.try_spend(60).unwrap();
b.try_spend(40).unwrap();
assert!(a.try_spend(1).is_err()); // refused locally, no state change

// Heal.
a.merge(&b).unwrap();
assert_eq!(a.total_spent(), 100);
assert_eq!(a.remaining(), 0);
assert!(a.audit().holds());
```

Rights can be rebalanced as replicas meet:

```rust
use escrow_crdt::EscrowCounter;
let alloc = [100, 0];
let mut a = EscrowCounter::new(&alloc, 0);
let mut b = EscrowCounter::new(&alloc, 1);
a.transfer(1, 30).unwrap();
b.merge(&a).unwrap();
b.try_spend(30).unwrap();
a.merge(&b).unwrap();
assert_eq!(a.my_rights(), 70);
```

`BoundedPool` states the same invariant as a floor ("inventory never
below 40") for pools, seats and reserves.

## Measured: partition budget (Thor revisit, 2026-12-27)

From the Thor-scale revisit of the CRDT intra-chip research package
(SuperInstance-papers, `white-papers/thor-revisit/01-crdt-thor-revisit.md`).
Seeded Python model, N=256 replicas, budget 10,000, 50/50 partition for
half the run: an ungoverned shared counter overspent the budget by
**+401%** under partition. Escrow overspend: **0** in every arm, by
construction. The falsifiable question was stranding — with demand at
60% of budget, Zipf-skewed: static rights left 39.5% of demand unmet;
gossip-rebalanced rights left **0.5–0.8%** unmet and stranded within
0.4 points of the theoretical floor (the 40% of budget nobody demanded).

The same three-arm contrast runs against this crate at N=8 in
`examples/partition_budget.rs` (ungoverned overspend 24,075 on a 10,000
budget; static escrow unmet 739; rebalanced escrow unmet 0), with the
audit invariant asserted at every step.

## The honest price

Availability. A replica with no rights cannot spend, even if the
global budget is unspent on the far side of a partition. This is not
an implementation gap: no protocol can be always-available under
partition and never-negative (it is the bounded-counter impossibility
behind the escrow literature). What this crate does is make the trade
explicit, local and checkable: refusal happens at the spending
replica, before anything enters the replicated state, and `audit()`
lets any third party verify conservation on a state they were handed
without trusting its history.

## Guarantees, tested

- **Invariant**: property tests drive 5 replicas through random
  spend/transfer/merge schedules (40 seeds × 400 steps) and assert
  conservation and non-negative rights after *every* operation.
- **Convergence**: after full gossip all replica fingerprints agree;
  merge is idempotent.
- **Refusal atomicity**: a refused spend/transfer changes no state.
- **Genesis safety**: merging counters born from different
  allocations is an error, not a silent corruption.

## Limitations

- Fixed replica set fixed at genesis (joining = a new genesis or a
  rights transfer to a pre-allocated slot). Dynamic membership needs
  an epoch protocol on top; not included.
- Rights in flight are unspendable until the transfer merges —
  by design, since double-spending in-flight rights is the bug.
- No Byzantine tolerance: a replica that forges its own spent
  counter downward breaks conservation. `audit()` detects negative
  rights and non-conservation in a presented state, but preventing
  forgery needs signatures (pair with a signed-log crate).
- `fingerprint()` is FNV-1a, a convergence check, not a commitment.

## Not this? Look next

- Single process, need double-spend made a compile error? Use [linear-budget](https://github.com/SuperInstance/linear-budget) (move-only tokens). This crate is the multi-replica half: rights conserved under partition/merge.
- Need a general CRDT (text, sets, maps)? Not here: a bounded counter/pool with escrow rights only. Fixed replica set at genesis; no Byzantine tolerance — a forged spent counter breaks conservation, `audit()` detects but cannot prevent.

## Goes with

Recipe: mint total in [linear-budget](https://github.com/SuperInstance/linear-budget) locally → distribute spending rights as escrow here → replicas spend under partition → merge → `audit()` verifies conservation; audit totals in [conservation-core](https://github.com/SuperInstance/conservation-core) `Ledger`. Rights in flight are unspendable until transfer merges, by design.

## Help improve / expand

- Dynamic membership via epoch protocol: state the genesis/epoch invariant; test join-under-partition cannot overdraw.
- Signed spent counters (Byzantine resistance): name the signature scheme boundary; forgery test must fail audit.
- An interleaving that overdraws falsifies the guarantee — submit the merge order.

## Where this fits

One of the certificate-and-honesty family from the scouting report:
`linear-budget` types the same conservation law inside one process,
`proof-carrying-generation` certifies generated traces,
`mixing-certificates` and `spectral-gap-cert` certify dynamics and
graphs, `manski-bounds` bounds what data can identify. Escrow is the
distributed member: budget conserved across machines that cannot
talk to each other.

Zero dependencies. MIT. `cargo run --example agent_budget` simulates
three agents sharing a million-token budget through a partition.
