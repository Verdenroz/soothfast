//! Wall-clock backend: adaptive iteration count, warmup, median+MAD summary,
//! and A/A self-calibration of the environment's noise floor.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use soothfast_registry::Bencher;

use crate::stats::{self, Summary};

/// Aim for ~2ms per sample so timer overhead vanishes into the workload.
const TARGET_SAMPLE_NS: u64 = 2_000_000;
const MAX_ITERS: u64 = 50_000_000;

/// Default sample count; odd so the median is a real observation.
pub const DEFAULT_SAMPLES: u32 = 31;

/// Default wall-time budget for one item's measurement, in seconds.
pub const DEFAULT_BUDGET_SECS: u64 = 30;

/// Samples this many times over the target, twice running, mean the pilot
/// was not representative.
const OVERRUN: u64 = 8;
const MAX_REDERIVES: u32 = 3;
const MIN_SAMPLES: u32 = 3;

static BUDGET_SECS: AtomicU64 = AtomicU64::new(DEFAULT_BUDGET_SECS);

/// Cap the wall time one item's measurement may take, in seconds (0 lifts it).
pub fn set_budget_secs(secs: u64) {
    BUDGET_SECS.store(secs, Ordering::Relaxed);
}

/// Wall-clock summary for one item, in ns per iteration.
#[derive(Debug, Clone, Copy)]
pub struct WallMeasurement {
    pub summary: Summary,
    /// Nearest-rank 99th percentile (≈ max below ~100 samples).
    pub p99_ns: f64,
    pub samples: u32,
    pub iters: u64,
    /// The iteration count the pilot chose, when later samples ran so far
    /// over the target that it was lowered.
    pub rederived_from: Option<u64>,
    /// The samples requested, when the budget ended the run early.
    pub requested: Option<u32>,
}

impl WallMeasurement {
    /// What was cut back, if anything. An item that needs this usually
    /// measures something other than its own code: a limiter, a cache or a
    /// pool that changes behaviour as it is used.
    pub fn cut_note(&self) -> Option<String> {
        let mut notes = Vec::new();
        if let Some(from) = self.rederived_from {
            notes.push(format!(
                "later calls ran far slower than the pilot, so iterations went from {from} to {}",
                self.iters
            ));
        }
        if let Some(requested) = self.requested {
            notes.push(format!(
                "the wall-time budget ended it after {} of {requested} samples",
                self.samples
            ));
        }
        (!notes.is_empty()).then(|| notes.join("; "))
    }
}

/// Measure one item: pilot run to pick `iters`, then `samples` timed loops.
/// A pilot is one call, so an item whose later calls are slower than it gets
/// `iters` re-derived when samples land far over the target, and the whole
/// measurement stops at the budget.
pub fn measure(runner: impl Fn(&mut Bencher), samples: u32) -> WallMeasurement {
    let start = Instant::now();
    let now = move || start.elapsed().as_nanos() as u64;
    measure_with(
        runner,
        samples,
        BUDGET_SECS.load(Ordering::Relaxed) * 1_000_000_000,
        &now,
    )
}

fn derive_iters(per_iter_ns: u64) -> u64 {
    // A pilot too fast to time at all needs the maximum iteration count.
    TARGET_SAMPLE_NS
        .checked_div(per_iter_ns)
        .map_or(1_000_000, |n| n.clamp(1, MAX_ITERS))
}

/// [`measure`] on a clock the caller reads in nanoseconds; `budget_ns` of 0
/// is no budget.
fn measure_with(
    runner: impl Fn(&mut Bencher),
    samples: u32,
    budget_ns: u64,
    now: &dyn Fn() -> u64,
) -> WallMeasurement {
    let start = now();
    let mut pilot_ns: u64 = 0;
    {
        let mut collector = |body: &mut dyn FnMut()| {
            body();
            let t = now();
            body();
            pilot_ns = now() - t;
        };
        runner(&mut Bencher::__new(1, &mut collector));
    }
    let mut iters = derive_iters(pilot_ns);
    let pilot_iters = iters;

    let min_samples = MIN_SAMPLES.min(samples);
    let mut per_iter_ns: Vec<f64> = Vec::with_capacity(samples as usize);
    let mut rederives = 0;
    let mut out_of_time = false;
    loop {
        per_iter_ns.clear();
        let mut lower_to = None;
        {
            let mut collector = |body: &mut dyn FnMut()| {
                let over = Cell::new(0);
                let timed = |body: &mut dyn FnMut()| {
                    let t = now();
                    body();
                    let ns = now() - t;
                    over.set(if ns > OVERRUN * TARGET_SAMPLE_NS {
                        over.get() + 1
                    } else {
                        0
                    });
                    ns
                };
                let overran = || over.get() >= 2 && iters > 1 && rederives < MAX_REDERIVES;
                for _ in 0..2 {
                    let ns = timed(body);
                    if overran() {
                        lower_to = Some(derive_iters(ns / iters));
                        return;
                    }
                }
                for _ in 0..samples {
                    let ns = timed(body);
                    per_iter_ns.push(ns as f64 / iters as f64);
                    if overran() {
                        lower_to = Some(derive_iters(ns / iters));
                        return;
                    }
                    let spent = now() - start;
                    if budget_ns > 0 && spent > budget_ns && per_iter_ns.len() as u32 >= min_samples
                    {
                        out_of_time = true;
                        return;
                    }
                }
            };
            runner(&mut Bencher::__new(iters, &mut collector));
        }
        match lower_to {
            Some(n) => {
                iters = n;
                rederives += 1;
            }
            None => break,
        }
    }

    let taken = per_iter_ns.len();
    let summary = stats::summarize(&mut per_iter_ns);
    // summarize() sorted in place; nearest-rank p99 on the sorted samples.
    let rank = ((per_iter_ns.len() as f64 * 0.99).ceil() as usize).clamp(1, per_iter_ns.len());
    WallMeasurement {
        summary,
        p99_ns: per_iter_ns[rank - 1],
        samples: taken as u32,
        iters,
        rederived_from: (iters != pilot_iters).then_some(pilot_iters),
        requested: out_of_time.then_some(samples),
    }
}

/// A/A noise calibration: measure an identical reference workload against
/// itself repeatedly; the worst relative disagreement between medians is the
/// environment's observed noise floor (percent). Gates wider than this floor
/// are meaningful; gates inside it are coin flips.
pub fn calibrate(samples: u32) -> f64 {
    fn reference(b: &mut Bencher) {
        b.iter(|| {
            // Seed through black_box or LLVM const-folds the whole chain.
            let mut x: u64 = std::hint::black_box(0x243F_6A88_85A3_08D3);
            for _ in 0..8192 {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
            }
            std::hint::black_box(x)
        });
    }

    let mut worst: f64 = 0.0;
    for _ in 0..3 {
        let a = measure(reference, samples).summary.median;
        let b = measure(reference, samples).summary.median;
        let noise_pct = (a - b).abs() / a.min(b) * 100.0;
        worst = worst.max(noise_pct);
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;
    const SEC: u64 = 1_000_000_000;

    /// An item whose n-th call (from 1) costs `cost(n)` ns on a clock only
    /// the calls advance, measured under `budget_ns`; also returns the
    /// elapsed fake time and the calls made.
    fn run(samples: u32, budget_ns: u64, cost: impl Fn(u64) -> u64) -> (WallMeasurement, u64, u64) {
        let clock = Cell::new(0u64);
        let calls = Cell::new(0u64);
        let item = |b: &mut Bencher| {
            b.iter(|| {
                calls.set(calls.get() + 1);
                clock.set(clock.get() + cost(calls.get()));
            })
        };
        let m = measure_with(item, samples, budget_ns, &|| clock.get());
        (m, clock.get(), calls.get())
    }

    #[test]
    fn a_steady_item_keeps_its_iterations_and_samples() {
        let (m, _, calls) = run(31, 30 * SEC, |_| 100_000);
        assert_eq!((m.iters, m.samples), (20, 31));
        assert_eq!((m.rederived_from, m.requested), (None, None));
        assert_eq!(m.cut_note(), None);
        assert_eq!(calls, 2 + (2 + 31) * 20);
    }

    #[test]
    fn samples_within_a_few_times_the_target_change_nothing() {
        let jitter = |n: u64| {
            if n.is_multiple_of(7) {
                600_000
            } else {
                100_000
            }
        };
        let (m, _, _) = run(31, 30 * SEC, jitter);
        assert_eq!((m.iters, m.samples), (20, 31));
        assert_eq!(m.cut_note(), None);
    }

    #[test]
    fn a_fast_pilot_and_slow_later_calls_finish_within_the_budget() {
        let later_slow = |n: u64| if n <= 2 { 40_000 } else { 200 * MS };
        let (m, elapsed, _) = run(31, 30 * SEC, later_slow);
        assert_eq!(m.rederived_from, Some(50));
        assert_eq!(m.iters, 1);
        assert_eq!(m.samples, 31);
        assert!(elapsed <= 30 * SEC, "{elapsed}");
        assert!(m.cut_note().is_some_and(|n| n.contains("from 50 to 1")));
    }

    #[test]
    fn the_budget_ends_a_run_of_slow_calls_early() {
        let (m, elapsed, _) = run(31, 10 * SEC, |_| SEC);
        assert!(m.samples >= MIN_SAMPLES && m.samples < 31, "{}", m.samples);
        assert_eq!(m.requested, Some(31));
        assert!(elapsed <= 12 * SEC, "{elapsed}");
        assert!(m.cut_note().is_some_and(|n| n.contains("of 31 samples")));
    }

    #[test]
    fn a_zero_budget_never_cuts() {
        let (m, _, _) = run(31, 0, |_| SEC);
        assert_eq!(m.samples, 31);
        assert_eq!(m.requested, None);
    }
}
