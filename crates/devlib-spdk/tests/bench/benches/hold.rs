//! A submit's reset hold: one pair alone, and one pair per thread on 2, 4 and 8 threads at
//! once (each thread a pair, all of one controller).

use std::hint::black_box;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
#[allow(dead_code, reason = "the benchmark uses part of it")]
#[path = "../../../src/resets.rs"]
mod resets;

use resets::{PairWord, Resets};

/// One submit's share of the protocol: the stamp read under the pair's hold, the hold
/// dropped.
#[inline(always)]
fn submit(resets: &Resets, word: &PairWord) -> u64 {
    let (stamp, held) = resets.stamp(word).unwrap();
    drop(held);
    stamp
}

fn on_threads(threads: usize, iters: u64) -> Duration {
    let resets = Arc::new(Resets::default());
    let start = Arc::new(Barrier::new(threads));
    let workers: Vec<_> = (0..threads)
        .map(|_| {
            let (resets, start) = (Arc::clone(&resets), Arc::clone(&start));
            thread::spawn(move || {
                let word = resets.register();
                start.wait();
                let began = Instant::now();
                for _ in 0..iters {
                    black_box(submit(&resets, &word));
                }
                began.elapsed()
            })
        })
        .collect();
    let took: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    took.into_iter().max().unwrap()
}

fn hold(c: &mut Criterion) {
    let mut group = c.benchmark_group("submit_hold");
    let resets = Resets::default();
    let word = resets.register();
    group.bench_function("1 pair", |b| b.iter(|| black_box(submit(&resets, &word))));
    for threads in [2, 4, 8] {
        group.bench_function(format!("{threads} pairs on {threads} threads"), |b| {
            b.iter_custom(|iters| on_threads(threads, iters));
        });
    }
    group.finish();
}

criterion_group!(benches, hold);
criterion_main!(benches);
