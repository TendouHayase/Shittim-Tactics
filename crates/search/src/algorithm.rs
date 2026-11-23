use error::Error;

use core::uid::SkillUid;

pub trait Algorithm<'a> {
    fn search(&self, threshold: f64) -> Result<Vec<(SkillUid, u16)>, Error>;
}
