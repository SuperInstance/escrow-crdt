# Claim-debt payment — escrow-crdt 0.1.3 (2026-12-28)

Debt (from escrow-governor's `docs/CLAIM-AUDIT.md`): the 0.1.2 README
claims the property test runs "40 seeds × 400 steps", but
`tests/invariants.rs` ran `for seed in 1..40` = 39 seeds.

Payment, by code: the loop is now `for seed in 1..=40u64` (40 seeds).
Evidence: full suite green at 0.1.3 — `cargo test --all-targets` 6/6,
including `random_partition_schedules_preserve_invariant` with seed 40
included (seed 40 passes; no README narrowing was needed).

Re-audit after payment: the README's "40 seeds × 400 steps" claim is
now implemented+tested exactly as written. No other claim changed.
