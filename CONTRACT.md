# escrow-crdt — contract

Invariant-preserving escrow CRDT: replicas spend from one shared budget
under partition and merge without ever overdrawing it. Zero dependencies, MIT.

## Public surface

```rust
pub type ReplicaId = u32;
pub enum EscrowError { /* typed refusals, implements std::error::Error */ }
pub struct Audit { /* conservation reading: total in = spent + remaining */ }
pub struct EscrowCounter { /* per-replica escrowed allowances, mergeable */ }
pub struct BoundedPool { /* the shared pool replicas draw escrow from */ }
```

## Invariants guaranteed

- The shared budget is never overdrawn, under partition, crash-retry, or
  duplicate completion reports: a replica can only spend escrow it holds,
  and merges are monotone (CRDT join), so re-delivery is idempotent.
- Conservation is auditable: `Audit` accounts spent + remaining against
  the declared total; nothing is created or lost in a merge.

## Refusals / errors

- Spending beyond held escrow is a typed `EscrowError`, never a silent
  overdraft or a panic. Refusal is the contract: re-escrow or wait for merge.

## When NOT to use

Not a general-purpose CRDT (text, counters, sets) and not Byzantine
agreement: replicas only spend from one shared budget under partition and
merge without overdrawing it. If replicas are adversarial, this is the
wrong tool; if there is no shared invariant to preserve, a plain counter
CRDT is simpler.

## Not this? Look next

- One process, hard spend cap, no replicas? `escrow-budget`.
- Metering a VM/job's fuel rather than a shared allowance? `fuel-meter`.
- Proving a pipeline conserved its total after the fact? `conservation-core`.

## Goes with

Recipe 02 (safe multi-agent delegation): escrow-crdt + escrow-budget +
conservation-core — delegate portions of one allowance to helpers that may
crash, retry, and double-report, with an audit reading at the end.

## Help improve / expand

Add a partition-merge property test (random split/merge schedules, budget
never overdrawn, audit always balances); done = `cargo test` green.
