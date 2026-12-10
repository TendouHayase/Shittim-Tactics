use core::{character::Character, state::State};
use simulator::{Simulator, Timeline};

/// A timeline of skills and the frames they were used on, and the frame it kills the boss.
#[derive(Debug)]
pub struct Solution {
    pub timeline: Timeline,
    pub kill_frame: u16,
}

pub(crate) fn is_goal(sim: &Simulator, state: &State) -> bool {
    state.boss().damage_taken() >= sim.boss.stats().hp
}
