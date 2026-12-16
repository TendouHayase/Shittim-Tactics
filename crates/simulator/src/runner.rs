//! Plays a [`Tactic`] through the simulator, one run per seed.
//!
//! Inputs follow the tactic strictly: the only waits are for a burst's triggers and for the
//! minimum input interval. Anything else the game refuses ends the run as [`Outcome::Broken`].

use core::{
    character::Character,
    skill::{SkillType, TargetSpec},
    state::State,
    uid::{SkillUid, Uid},
};

use error::{Error, Rejection};
use rand_xoshiro::{Xoshiro256PlusPlus, rand_core::SeedableRng};

use crate::{simulator::Simulator, tactic::Tactic};

/// How one run of a tactic ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The boss went down on the hit landing at `frame`.
    Cleared {
        frame: u16,
    },
    TimeOver,
    /// The game refused the `input`-th input of the `burst`-th burst.
    Broken {
        burst: usize,
        input: usize,
        reason: Rejection,
    },
}

/// A tactic that cannot run with this party, whatever the rolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TacticError {
    /// No student in the party with this uid has an Ex skill.
    UnknownStudent {
        burst: usize,
        input: usize,
        student: Uid,
    },
    /// The skill needs a target the player picks, and none is given.
    MissingTarget { burst: usize, input: usize },
    /// A target is given for a skill that picks its own.
    UnexpectedTarget { burst: usize, input: usize },
    /// The target is not a student the skill may pick.
    InvalidTarget {
        burst: usize,
        input: usize,
        target: Uid,
    },
    /// The hand order puts the skill out of the hand by this input.
    NotInHand { burst: usize, input: usize },
    /// The cost trigger is above the party's cost cap.
    UnreachableCost { burst: usize },
}

/// A tactic checked against the party, with every input resolved to its skill.
#[derive(Debug, Clone)]
pub struct Plan {
    bursts: Vec<PlannedBurst>,
}

#[derive(Debug, Clone)]
struct PlannedBurst {
    cost: Option<i32>,
    frame: Option<u16>,
    inputs: Vec<(SkillUid, Option<Uid>)>,
}

impl Simulator {
    /// Checks everything about `tactic` that does not depend on the rolls.
    ///
    /// The hand cycles in input order alone, so whether each skill is in the hand is decided here
    /// once instead of in every run.
    pub fn plan(&self, tactic: &Tactic, seed: u64) -> Result<Plan, TacticError> {
        let mut hand = self.initial_state(seed);
        let mut bursts = Vec::with_capacity(tactic.bursts.len());

        for (burst_index, burst) in tactic.bursts.iter().enumerate() {
            let cost = burst.cost_units();
            if cost.is_some_and(|units| units > self.max_cost()) {
                return Err(TacticError::UnreachableCost { burst: burst_index });
            }

            let mut inputs = Vec::with_capacity(burst.skills.len());
            for (input_index, input) in burst.skills.iter().enumerate() {
                let student = input.student();
                let skill = self
                    .skills
                    .iter()
                    .find(|skill| {
                        skill.owner_uid() == student && skill.skill_type() == SkillType::Ex
                    })
                    .ok_or(TacticError::UnknownStudent {
                        burst: burst_index,
                        input: input_index,
                        student,
                    })?;

                match (skill.target_spec(), input.target()) {
                    (TargetSpec::SelectStudent { include_self }, Some(target)) => {
                        let in_party = self.students.iter().any(|s| s.uid() == target);
                        if !in_party || (!include_self && target == student) {
                            return Err(TacticError::InvalidTarget {
                                burst: burst_index,
                                input: input_index,
                                target,
                            });
                        }
                    }
                    (TargetSpec::SelectStudent { .. }, None) => {
                        return Err(TacticError::MissingTarget {
                            burst: burst_index,
                            input: input_index,
                        });
                    }
                    (_, Some(_)) => {
                        return Err(TacticError::UnexpectedTarget {
                            burst: burst_index,
                            input: input_index,
                        });
                    }
                    (_, None) => {}
                }

                if !hand.cycle_skill(skill.uid()) {
                    return Err(TacticError::NotInHand {
                        burst: burst_index,
                        input: input_index,
                    });
                }

                inputs.push((skill.uid(), input.target()));
            }

            bursts.push(PlannedBurst {
                cost,
                frame: burst.frame,
                inputs,
            });
        }

        Ok(Plan { bursts })
    }

    /// Plays `plan` once with every hit rolled from `seed`.
    pub fn run(&self, plan: &Plan, seed: u64) -> Result<Outcome, Error> {
        let mut state = self.initial_state(seed);

        if self.is_cleared(&state) {
            return Ok(Outcome::Cleared {
                frame: state.frames(),
            });
        }

        for (burst_index, burst) in plan.bursts.iter().enumerate() {
            if let Some(outcome) = self.wait_for_trigger(&mut state, burst)? {
                return Ok(outcome);
            }

            for (input_index, &(skill, target)) in burst.inputs.iter().enumerate() {
                let input_frame = state.next_input_frame;
                if let Some(outcome) = self.play_until(&mut state, input_frame)? {
                    return Ok(outcome);
                }

                let skill = self.lookup_skill(skill).ok_or(Error::NotFound)?;
                let action = self.action_for(&state, skill, target);
                state = match self.apply(state, &action) {
                    Ok(state) => state,
                    Err(Error::Rejected(reason)) => {
                        return Ok(Outcome::Broken {
                            burst: burst_index,
                            input: input_index,
                            reason,
                        });
                    }
                    Err(err) => return Err(err),
                };

                // 시전 시간이 0인 스킬은 입력 즉시 타격이 들어간다.
                if self.is_cleared(&state) {
                    return Ok(Outcome::Cleared {
                        frame: state.frames(),
                    });
                }
            }
        }

        let limit = self.limit_ticks();
        Ok(self
            .play_until(&mut state, limit)?
            .unwrap_or(Outcome::TimeOver))
    }

    /// Waits until the frame trigger and then the cost trigger hold, unless the run ends first.
    /// Cost only drops on input, so once both have held they hold together.
    fn wait_for_trigger(
        &self,
        state: &mut State,
        burst: &PlannedBurst,
    ) -> Result<Option<Outcome>, Error> {
        if let Some(frame) = burst.frame
            && let Some(outcome) = self.play_until(state, frame)?
        {
            return Ok(Some(outcome));
        }

        let Some(units) = burst.cost else {
            return Ok(None);
        };

        // 도중의 시전 완료가 회복률을 바꿀 수 있어 예약된 시각마다 다시 계산한다.
        while state.cost() < units {
            let now = state.frames();
            let reached = self
                .ticks_until_cost_reaches(state, units)
                .map(|ticks| now.saturating_add(ticks));
            let scheduled = state.next_scheduled_frame().filter(|&frame| frame > now);

            let Some(to) = reached.into_iter().chain(scheduled).min() else {
                // 더 일어날 일이 없으면 코스트도 닿지 않는다.
                return Ok(Some(Outcome::TimeOver));
            };

            if let Some(outcome) = self.play_until(state, to)? {
                return Ok(Some(outcome));
            }
        }

        Ok(None)
    }

    /// Advances to `frame` one scheduled frame at a time, to catch the hit the boss goes down on.
    /// Returns how the run ended if it ended on the way, and does nothing if `frame` has passed.
    fn play_until(&self, state: &mut State, frame: u16) -> Result<Option<Outcome>, Error> {
        while state.frames() < frame {
            let now = state.frames();
            let to = state
                .next_scheduled_frame()
                .filter(|&scheduled| now < scheduled && scheduled < frame)
                .unwrap_or(frame);

            // 이보다 앞선 예약이 없으므로 제한 시간 안에는 더 일어날 일이 없다.
            if self.is_time_over(to) {
                return Ok(Some(Outcome::TimeOver));
            }

            *state = self.advance(state, to - now)?;

            if self.is_cleared(state) {
                return Ok(Some(Outcome::Cleared {
                    frame: state.frames(),
                }));
            }
        }

        Ok(None)
    }

    fn is_cleared(&self, state: &State) -> bool {
        state.boss().damage_taken() >= self.boss.stats().hp
    }
}
