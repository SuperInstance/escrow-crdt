//! Three agents share a 1,000,000-token API budget. The network
//! partitions; each keeps working against its own escrowed rights;
//! on heal the books balance exactly and nobody overdrew.
use escrow_crdt::EscrowCounter;

fn main() {
    let alloc = [500_000, 300_000, 200_000];
    let mut agents: Vec<EscrowCounter> = (0..3).map(|i| EscrowCounter::new(&alloc, i)).collect();

    // Partitioned work: deterministic pseudo-random spends.
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut refused = 0;
    for round in 0..10_000 {
        let i = (round % 3) as usize;
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let want = 1 + state % 400;
        if agents[i].try_spend(want).is_err() {
            refused += 1;
            // Ask a peer for rights when we next meet; here, agent 0
            // tops up whoever is dry if it still holds rights.
            if i != 0 {
                let _ = agents[0].transfer(i as u32, 10_000);
                let top = agents[0].clone();
                agents[i].merge(&top).unwrap();
            }
        }
    }

    // Heal: full gossip.
    for _ in 0..2 {
        let snap = agents.clone();
        for a in agents.iter_mut() {
            for s in &snap {
                a.merge(s).unwrap();
            }
        }
    }
    let a = &agents[0];
    println!("budget        {}", a.initial_budget());
    println!("spent         {}", a.total_spent());
    println!("remaining     {}", a.remaining());
    println!("refused local spends (no rights): {refused}");
    println!("audit holds   {}", a.audit().holds());
    println!(
        "converged     {}",
        agents.iter().all(|x| x.fingerprint() == a.fingerprint())
    );
    assert!(a.audit().holds() && a.total_spent() <= a.initial_budget());
}
