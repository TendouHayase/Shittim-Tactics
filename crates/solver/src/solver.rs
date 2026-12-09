use core::uid::SkillUid;

use error::Error;
use search::algorithm::Algorithm;

/// Runs a search and hands back the skill order it found.
///
/// The algorithm is boxed (`Box<dyn Algorithm + 'a>`) so which one to run can be decided at
/// runtime while allowing implementations to borrow a `Simulator` for `'a`.
pub struct Solver<'a> {
    algorithm: Box<dyn Algorithm + 'a>,
}

impl<'a> Solver<'a> {
    pub fn new(algorithm: Box<dyn Algorithm + 'a>) -> Self {
        Solver { algorithm }
    }

    pub fn solve(&self, threshold: f64) -> Result<Vec<(SkillUid, u16)>, Error> {
        self.algorithm.search(threshold)
    }
}
