pub mod agent;
pub mod scenario;
pub mod simulator;

use core::uid::SkillUid;

pub use agent::Agent;
pub use simulator::Simulator;

pub type Timeline = Vec<(SkillUid, u16)>;
