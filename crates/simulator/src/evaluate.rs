//! Monte Carlo evaluation of a [`Plan`]: many seeded runs, summarized as a success probability
//! and a clear time distribution.

use std::collections::HashMap;

use error::{Error, Rejection};
use rayon::prelude::*;

use crate::{
    runner::{Outcome, Plan},
    simulator::Simulator,
};

/// How many runs to make and when to stop. Every value is the caller's choice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluateOptions {
    /// Run `i` rolls with seed `base_seed + i`. Evaluating two tactics from the same base seed
    /// pairs their runs on the same rolls, which makes their difference far less noisy.
    pub base_seed: u64,
    /// Runs between stopping checks. Runs within a batch go in parallel.
    pub batch_size: u32,
    pub max_runs: u32,
    /// Stop once the success probability interval reaches this half-width, e.g. `0.01`.
    pub target_half_width: f64,
    /// Normal quantile of the interval, e.g. `1.96` for 95%.
    pub z: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Precise,
    MaxRuns,
}

/// A Wilson score interval around `estimate`. It is not centered on `estimate`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub estimate: f64,
    pub low: f64,
    pub high: f64,
}

impl Interval {
    pub fn half_width(&self) -> f64 {
        (self.high - self.low) / 2.0
    }
}

/// Runs that broke on the same input for the same reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrokenTally {
    pub burst: usize,
    pub input: usize,
    pub reason: Rejection,
    pub runs: u32,
    /// The smallest seed among them, to replay one.
    pub seed: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub runs: u32,
    pub stopped: StopReason,
    pub success: Interval,
    /// Runs cleared on each frame, indexed by frame.
    pub clear_frames: Vec<u32>,
    pub time_over: u32,
    /// The smallest seed that ran out of time, to replay one.
    pub time_over_seed: Option<u64>,
    /// In tactic order.
    pub broken: Vec<BrokenTally>,
}

impl Report {
    pub fn cleared(&self) -> u32 {
        self.clear_frames.iter().sum()
    }

    /// The share of all runs cleared by `frame`, inclusive.
    pub fn cleared_by(&self, frame: u16) -> f64 {
        let by: u32 = self.clear_frames.iter().take(frame as usize + 1).sum();
        by as f64 / self.runs as f64
    }

    /// The clear frame below which a `q` share of the cleared runs fall. `None` if none cleared.
    pub fn clear_frame_quantile(&self, q: f64) -> Option<u16> {
        let cleared = self.cleared();
        if cleared == 0 {
            return None;
        }

        // 최근접 순위 방식: 누적 개수가 ceil(q × n)에 처음 닿는 프레임.
        let rank = ((q * cleared as f64).ceil() as u32).clamp(1, cleared);
        let mut seen = 0;
        self.clear_frames
            .iter()
            .position(|&count| {
                seen += count;
                seen >= rank
            })
            .map(|frame| frame as u16)
    }

    pub fn mean_clear_frame(&self) -> Option<f64> {
        let cleared = self.cleared();
        (cleared > 0).then(|| {
            let total: u64 = self
                .clear_frames
                .iter()
                .enumerate()
                .map(|(frame, &count)| frame as u64 * count as u64)
                .sum();
            total as f64 / cleared as f64
        })
    }
}

impl Simulator {
    /// Runs `plan` in parallel batches until the success probability is as precise as asked or
    /// `max_runs` is reached.
    pub fn evaluate(&self, plan: &Plan, options: EvaluateOptions) -> Result<Report, Error> {
        if options.batch_size == 0 || options.max_runs == 0 {
            return Err(Error::InvalidArgument(
                "batch_size and max_runs must be positive",
            ));
        }

        // 제한 프레임에 딱 맞춰 클리어될 수 있어 한 칸 더 둔다.
        let frames = self.limit_ticks() as usize + 1;
        let mut tally = Tally::new(frames);

        let stopped = loop {
            let start = tally.runs;
            let end = start
                .saturating_add(options.batch_size)
                .min(options.max_runs);

            let batch = (start..end)
                .into_par_iter()
                .try_fold(
                    || Tally::new(frames),
                    |mut tally, index| {
                        let seed = options.base_seed.wrapping_add(index as u64);
                        tally.record(self.run(plan, seed)?, seed);
                        Ok::<_, Error>(tally)
                    },
                )
                .try_reduce(|| Tally::new(frames), |a, b| Ok(a.merge(b)))?;
            tally = tally.merge(batch);

            if wilson(tally.cleared(), tally.runs, options.z).half_width()
                <= options.target_half_width
            {
                break StopReason::Precise;
            }
            if tally.runs >= options.max_runs {
                break StopReason::MaxRuns;
            }
        };

        Ok(tally.into_report(stopped, options.z))
    }
}

type BrokenKey = (usize, usize, Rejection);

/// Counts from a set of runs. Seeds kept are the smallest, so the report does not depend on how
/// the runs were split across threads.
struct Tally {
    runs: u32,
    clear_frames: Vec<u32>,
    time_over: u32,
    time_over_seed: Option<u64>,
    /// Runs and smallest seed per key.
    broken: HashMap<BrokenKey, (u32, u64)>,
}

impl Tally {
    fn new(frames: usize) -> Self {
        Tally {
            runs: 0,
            clear_frames: vec![0; frames],
            time_over: 0,
            time_over_seed: None,
            broken: HashMap::new(),
        }
    }

    fn cleared(&self) -> u32 {
        self.clear_frames.iter().sum()
    }

    fn record(&mut self, outcome: Outcome, seed: u64) {
        self.runs += 1;

        match outcome {
            Outcome::Cleared { frame } => self.clear_frames[frame as usize] += 1,
            Outcome::TimeOver => {
                self.time_over += 1;
                self.time_over_seed = min_seed(self.time_over_seed, Some(seed));
            }
            Outcome::Broken {
                burst,
                input,
                reason,
            } => self.add_broken((burst, input, reason), 1, seed),
        }
    }

    fn add_broken(&mut self, key: BrokenKey, runs: u32, seed: u64) {
        let entry = self.broken.entry(key).or_insert((0, seed));
        entry.0 += runs;
        entry.1 = entry.1.min(seed);
    }

    fn merge(mut self, other: Tally) -> Tally {
        self.runs += other.runs;
        for (mine, theirs) in self.clear_frames.iter_mut().zip(other.clear_frames) {
            *mine += theirs;
        }
        self.time_over += other.time_over;
        self.time_over_seed = min_seed(self.time_over_seed, other.time_over_seed);
        for (key, (runs, seed)) in other.broken {
            self.add_broken(key, runs, seed);
        }
        self
    }

    fn into_report(self, stopped: StopReason, z: f64) -> Report {
        let success = wilson(self.cleared(), self.runs, z);
        let mut broken: Vec<BrokenTally> = self
            .broken
            .into_iter()
            .map(|((burst, input, reason), (runs, seed))| BrokenTally {
                burst,
                input,
                reason,
                runs,
                seed,
            })
            .collect();
        // 같은 입력에서 사유가 여럿이면 많은 쪽을 먼저. 시드로 마저 갈라 순서를 고정한다.
        broken.sort_by_key(|b| (b.burst, b.input, std::cmp::Reverse(b.runs), b.seed));

        Report {
            runs: self.runs,
            stopped,
            success,
            clear_frames: self.clear_frames,
            time_over: self.time_over,
            time_over_seed: self.time_over_seed,
            broken,
        }
    }
}

fn min_seed(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// The Wilson score interval for `successes` out of `runs`. Unlike the normal approximation, it
/// stays inside [0, 1] and is not degenerate when every run succeeds or fails.
fn wilson(successes: u32, runs: u32, z: f64) -> Interval {
    let n = runs as f64;
    let p = successes as f64 / n;
    let z2 = z * z;

    let denom = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denom;
    let half = z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / denom;

    Interval {
        estimate: p,
        low: (center - half).max(0.0),
        high: (center + half).min(1.0),
    }
}
