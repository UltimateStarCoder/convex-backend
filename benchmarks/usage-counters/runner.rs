mod store;
use std::{
    collections::BTreeMap,
    hint::black_box,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use store::SeedableCounterStore;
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
const WIDTHS: [i64; 3] = [60, 3600, 86400];
const CAPS: [u64; 3] = [90, 25, 32];
fn at(t: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis((1_000_000_000_000_000_i64 + t) as u64)
}
fn rng(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}
fn mix(a: u64, b: u64) -> u64 {
    a.rotate_left(9)
        .wrapping_add(b)
        .wrapping_mul(0x9e3779b185ebca87)
}

#[derive(Default)]
struct Model {
    m: BTreeMap<String, BTreeMap<i64, f64>>,
}
impl Model {
    fn apply(&mut self, seed: bool, key: &str, mut ts: i64, now: i64, x: f64, w: i64, cap: i64) {
        if seed && ts > now + w {
            return;
        }
        if !seed {
            ts = ts.min(now);
        }
        if ts < 0 {
            return;
        }
        let floor = (now.div_euclid(w) - cap + 1).max(0);
        if ts / w < floor {
            return;
        }
        let v = self
            .m
            .entry(key.to_owned())
            .or_default()
            .entry(ts / w)
            .or_default();
        *v = if seed { v.max(x) } else { *v + x };
        for m in self.m.values_mut() {
            m.retain(|&k, _| k >= floor);
        }
    }
    fn bits(&self) -> BTreeMap<String, Vec<(u64, u64)>> {
        self.m
            .iter()
            .map(|(n, b)| {
                (
                    n.clone(),
                    b.iter().map(|(&k, x)| (k as u64, x.to_bits())).collect(),
                )
            })
            .collect()
    }
    fn sum(&self, key: &str, a: i64, b: i64, w: i64) -> f64 {
        if a >= b || b <= 0 {
            return 0.;
        }
        self.m.get(key).map_or(0., |m| {
            m.range((a.max(0) / w)..=((b - 1) / w))
                .map(|(_, v)| v)
                .sum()
        })
    }
}
fn check(held: bool) {
    let mut s = if held {
        0x232cd038aea239f
    } else {
        0x451ee2d04ccc8f
    };
    let mut ops = 0;
    let mut queries = 0;
    for (width, cap) in [(60, 1), (60, 2), (60, 90), (3600, 25), (86400, 32)] {
        let w = width * 1000;
        let mut model = Model::default();
        let mut store = SeedableCounterStore::new(at(0), Duration::from_secs(width as u64), cap);
        let mut current = 0;
        // Regress under previous floor, including before base, then return to
        // the previous high floor. Stale and future rejected writes in between
        // must not evict anything. A seed at t=0 is accepted when now=-1ms.
        let future = (cap as i64 + 4) * w;
        for i in 0..(if held { 5100 } else { 2300 }) {
            let val =
                [0.5, 1.25, 8., -0.5, 9007199254740992., 0., 0.01][(rng(&mut s) % 7) as usize];
            let r = rng(&mut s);
            let metric = (r % 9) as usize;
            let (seed, name, ts, now) = match i % 113 {
                0 => (false, 0, future, future),
                1 => (true, 1, 0, -1),
                2 => (true, 2, 0, future),
                3 => (true, 2, future + w + 1, future),
                4 => (false, 0, future, future),
                5 => (true, 2, w, w),
                6 => (true, 1, future, future),
                7 => (true, 1, future, future),
                _ => {
                    current = match r % 11 {
                        0 => (r % 170) as i64 * w - 2 * w,
                        1 => current - (r % 12) as i64 * w,
                        2 => current + (r % 50) as i64 * w,
                        3 => current + 1,
                        4 => current + w,
                        _ => current,
                    };
                    let jitter = match (r >> 10) % 9 {
                        0 => w + 1,
                        1 => w,
                        2 => -1,
                        3 => 1,
                        4 => -((cap as i64) * w),
                        5 => -((cap as i64 - 1) * w),
                        6 => -(((r >> 24) % 110) as i64) * w,
                        _ => 0,
                    };
                    (r & 16 != 0, metric, current + jitter, current)
                }
            };
            let key = NAMES[name];
            if seed {
                store.seed_counter(key, at(ts), val, at(now));
            } else {
                store.add(key, at(ts), val, at(now));
            }
            model.apply(seed, key, ts, now, val, w, cap as i64);
            assert_eq!(store.bits(), model.bits(), "state after op {i} cap {cap}");
            ops += 1;
            for (n, a, b) in [
                (key, ts.div_euclid(w) * w, (ts.div_euclid(w) + 1) * w),
                (NAMES[((r >> 12) % 9) as usize], -w, now + w),
                ("unknown", now, now + w),
                (NAMES[1], -w, w),
                (key, now, ts),
            ] {
                assert_eq!(
                    store.sum_counter(n, &(at(a)..at(b))).to_bits(),
                    model.sum(n, a, b, w).to_bits(),
                    "query op {i}"
                );
                queries += 1;
            }
        }
    }
    println!("{{\"ops\":{ops},\"state_checks\":{ops},\"range_queries\":{queries}}}");
}

fn stores() -> [SeedableCounterStore; 3] {
    std::array::from_fn(|i| {
        SeedableCounterStore::new(at(0), Duration::from_secs(WIDTHS[i] as u64), CAPS[i])
    })
}
fn bench(held: bool, case: &str) {
    let mut st = stores();
    let start = 32 * 86400 * 1000
        + if held {
            17 * 3600 * 1000 + 970
        } else {
            5 * 3600 * 1000 + 500
        };
    let mut s = if held {
        0x03187118198a1553
    } else {
        0x110378388224e607
    };
    // Populate all legal historical buckets for all three stores before timing.
    for r in 0..3 {
        let bucket = WIDTHS[r] * 1000;
        for offset in 0..CAPS[r] as i64 {
            for (i, name) in NAMES.iter().enumerate() {
                st[r].seed_counter(name, at(start - offset * bucket), (i + 1) as f64, at(start));
            }
        }
    }
    let writes = if held { 22_000 } else { 16_000 };
    // Compute the workload before timing; record index, values and virtual clocks.
    let mut trace = Vec::with_capacity(writes);
    let mut t = start;
    for i in 0..writes {
        let r = rng(&mut s);
        let mut now;
        let mut ts;
        let lane;
        let mut seed = false;
        match case {
            "burst_live" => {
                t += if held { 3 } else { 10 };
                now = t;
                ts = t - (r % 3700) as i64;
                lane = 3;
            }
            "sparse_live" => {
                t += if held { 67000 } else { 61000 };
                now = t;
                ts = now - (r % 3000) as i64;
                lane = 3;
            }
            "mixed_rollup" => {
                t += if held { 703 } else { 1510 };
                now = t;
                lane = if r % 5 < 2 {
                    ((r >> 11) % 3) as usize
                } else {
                    3
                };
                seed = lane < 3;
                ts = now
                    - if seed {
                        (r >> 17) as i64 % ((CAPS[lane] as i64 + 2) * WIDTHS[lane] * 1000)
                    } else {
                        (r % 2000) as i64
                    };
            }
            "jump_expiry" => {
                t += if i % (if held { 13 } else { 17 }) == 0 {
                    40 * 86400000
                } else {
                    1200
                };
                now = t;
                if r % 7 == 0 {
                    now -= 39 * 86400000
                }
                lane = 3;
                ts = now;
            }
            "seed_replay" => {
                t += if held { 2 } else { 13 };
                now = t;
                lane = ((r >> 11) % 3) as usize;
                seed = true;
                ts = now - (r % CAPS[lane] as u64) as i64 * WIDTHS[lane] * 1000;
            }
            "one_per_bucket" => {
                t += 60000;
                now = t;
                ts = t;
                lane = 0;
            }
            _ => panic!("unknown case"),
        }
        if i % 751 == 0 && case == "mixed_rollup" {
            ts = now + 3 * 86400000;
        }
        trace.push((
            NAMES[((r >> 6) % 9) as usize],
            lane,
            seed,
            at(ts),
            at(now),
            [0.25, 8., 0.01][((r >> 27) % 3) as usize],
        ));
    }
    let clock = Instant::now();
    for &(name, lane, seed, ts, now, x) in black_box(&trace) {
        if lane == 3 {
            for store in st.iter_mut() {
                store.add(name, ts, x, now);
            }
        } else if seed {
            st[lane].seed_counter(name, ts, x, now);
        } else {
            st[lane].add(name, ts, x, now);
        }
    }
    black_box(&st);
    let ns = clock.elapsed().as_nanos();
    let mut digest = 0;
    for store in st {
        for (n, bs) in store.bits() {
            for b in n.bytes() {
                digest = mix(digest, b as u64)
            }
            for (i, v) in bs {
                digest = mix(mix(digest, i), v);
            }
        }
    }
    println!("{{\"case\":\"{case}\",\"ops\":{writes},\"ns\":{ns},\"digest\":\"{digest:016x}\"}}");
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let held = args[2] == "holdout";
    if args[1] == "check" {
        check(held)
    } else {
        for c in [
            "burst_live",
            "sparse_live",
            "mixed_rollup",
            "jump_expiry",
            "seed_replay",
            "one_per_bucket",
        ] {
            bench(held, c)
        }
    }
}
