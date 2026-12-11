pub mod evaluate;
pub mod runner;
pub mod scenario;
pub mod simulator;
pub mod tactic;

use core::uid::SkillUid;

pub use simulator::Simulator;

pub type Timeline = Vec<(SkillUid, u16)>;
