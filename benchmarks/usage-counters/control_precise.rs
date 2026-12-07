mod store;
use std::{
    hint::black_box,
    time::{Duration, Instant, UNIX_EPOCH},
};
use store::SeedableCounterStore;
const CAPS: [u64; 3] = [90, 25, 32];
const WIDTHS: [u64; 3] = [60, 3600, 86400];
const NAMES: [&str; 9] = [
    "function_calls",
    "database_io_bytes",
    "data_egress_bytes",
    "search_query_gb",
    "query_mutation_compute_gbs",
    "action_compute_convex_gbs",
    "action_compute_nodejs_gbs",
    "action_compute_cpu_gbs",
    "ai_gateway_cost_dollars",
];
type Triple = [SeedableCounterStore; 3];
fn empty() -> Triple {
    std::array::from_fn(|i| {
        SeedableCounterStore::new(UNIX_EPOCH, Duration::from_secs(WIDTHS[i]), CAPS[i])
    })
}
fn main() {
    let now = UNIX_EPOCH + Duration::from_secs(32 * 86400 + 12 * 3600);
    let mut stores = empty();
    let iterations = 100_000;
    for store in &mut stores {
        store.add(NAMES[0], now, 1., now);
    }
    let times: Vec<_> = (0..iterations)
        .map(|i| now + Duration::from_nanos(i * 100))
        .collect();
    let before = Instant::now();
    for &t in black_box(&times) {
        for store in &mut stores {
            store.add(NAMES[0], t, 1., t);
        }
    }
    black_box(&stores);
    let ns = before.elapsed().as_nanos();
    for store in &stores {
        assert_eq!(
            store.sum_counter(NAMES[0], &(UNIX_EPOCH..now + Duration::from_secs(86400))),
            1. + iterations as f64
        );
    }
    println!("{{\"case\":\"single_hot\",\"ns\":{ns},\"operations\":{iterations}}}");

    let mut dense = empty();
    for i in 0..3 {
        let w = Duration::from_secs(WIDTHS[i]);
        for j in (0..CAPS[i]).rev() {
            for name in &NAMES {
                dense[i].seed_counter(name, now - j as u32 * w, 0.25, now);
            }
        }
        for name in &NAMES {
            assert_eq!(
                dense[i].sum_counter(name, &(UNIX_EPOCH..now + w)),
                0.25 * CAPS[i] as f64
            );
        }
    }
    let jump = now + Duration::from_secs(45 * 86400);
    let fixtures = 128;
    // Clone only to prepare independent fully populated fixtures. Match map
    // structure and any cached floor; no setup, cloning or whole-store
    // teardown is inside the measured first-write interval.
    let batches = 11;
    let mut measured_ns = 0;
    for _ in 0..batches {
        let mut pool: Vec<_> = (0..fixtures).map(|_| dense.clone()).collect();
        let before = Instant::now();
        for stores in black_box(&mut pool) {
            for store in stores {
                store.add(NAMES[0], jump, 1.25, jump);
            }
        }
        black_box(&pool);
        measured_ns += before.elapsed().as_nanos();
        for stores in &pool {
            for store in stores {
                for (i, &name) in NAMES.iter().enumerate() {
                    assert_eq!(
                        store
                            .sum_counter(name, &(UNIX_EPOCH..now + Duration::from_secs(2 * 86400))),
                        0.
                    );
                    assert_eq!(
                        store.sum_counter(name, &(jump..jump + Duration::from_secs(86400))),
                        if i == 0 { 1.25 } else { 0. }
                    );
                }
            }
        }
    }
    let ns = measured_ns;
    let fixtures = fixtures * batches;
    println!("{{\"case\":\"dense_cold_expiry\",\"ns\":{ns},\"operations\":{fixtures}}}");
}
