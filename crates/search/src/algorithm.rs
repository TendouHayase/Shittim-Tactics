use error::Error;

use core::uid::SkillUid;

pub trait Algorithm {
    fn search(&self) -> Result<Vec<(SkillUid, u16)>, Error>;
}
