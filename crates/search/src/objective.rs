use core::{character::Character, state::State};
use simulator::{Simulator, Timeline};

/// A timeline of skills and the frames they were used on, and the frame it kills the boss.
#[derive(Debug)]
pub struct Solution {
    pub timeline: Timeline,
    pub kill_frame: u16,
}

/// Whether the boss is down with probability at least `threshold`.
pub(crate) fn is_goal(sim: &Simulator, state: &State, threshold: f64) -> bool {
    state.boss().damage_taken().tail(sim.boss.stats().hp) >= threshold
}
