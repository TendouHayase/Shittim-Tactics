pub mod scenario;
pub mod simulator;

use core::uid::SkillUid;

pub use simulator::Simulator;

pub type Timeline = Vec<(SkillUid, u16)>;
