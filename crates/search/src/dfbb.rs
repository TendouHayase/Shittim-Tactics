//! Depth-first branch and bound over event-time timelines.
//!
//! Explores the same transitions as [`best_first`](crate::best_first) but keeps only the current
//! path in memory, so it can stop at any time and still hand back the best timeline found.

use std::{collections::HashSet, ops::ControlFlow};

use core::{actions::Action, state::State, uid::SkillUid};
use error::Error;
use simulator::{Simulator, Timeline};

use crate::{
    algorithm::Algorithm,
    objective::{Solution, is_goal},
    transition::wait,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct Counts {
    /// Transitions tried, including those that failed, reached the goal, or were pruned.
    pub generated: u64,
    /// States whose children were listed, which is what the effective branching factor is
    /// measured against.
    pub expanded: u64,
}

/// What the search has done so far, handed to the observer before every transition.
#[derive(Debug)]
pub struct Progress<'s> {
    pub counts: Counts,
    pub incumbent: Option<&'s Solution>,
}

/// Returning `Break` stops the search, which then reports what it has found as incomplete.
pub type Observer<'o> = &'o mut dyn FnMut(&Progress<'_>) -> ControlFlow<()>;

#[derive(Debug)]
pub struct Outcome {
    pub solution: Option<Solution>,
    /// `true` when every branch was explored or pruned, which makes `solution` optimal.
    pub complete: bool,
    pub counts: Counts,
}

pub struct Dfbb<'a> {
    sim: &'a Simulator,
}

struct Level {
    state: State,
    children: Vec<Action>,
    /// Whether entering this level pushed a skill use onto the timeline.
    recorded: bool,
}

impl<'a> Dfbb<'a> {
    pub fn new(sim: &'a Simulator) -> Self {
        Dfbb { sim }
    }

    pub fn solve(&self, threshold: f64, observer: Observer<'_>) -> Result<Outcome, Error> {
        let initial = self.sim.initial_state();

        if is_goal(self.sim, &initial, threshold) {
            return Ok(Outcome {
                solution: Some(Solution {
                    timeline: Vec::new(),
                    kill_frame: initial.frames(),
                }),
                complete: true,
                counts: Counts::default(),
            });
        }

        let mut best: Option<Solution> = None;
        let mut visited: HashSet<State> = HashSet::new();
        let mut timeline: Timeline = Vec::new();
        let mut counts = Counts::default();

        visited.insert(initial.clone());
        counts.expanded += 1;
        let mut stack = vec![Level {
            children: children(self.sim, &initial),
            state: initial,
            recorded: false,
        }];

        while let Some(level) = stack.last_mut() {
            let Some(child) = level.children.pop() else {
                if stack.pop().is_some_and(|level| level.recorded) {
                    timeline.pop();
                }
                continue;
            };

            let progress = Progress {
                counts,
                incumbent: best.as_ref(),
            };
            if observer(&progress).is_break() {
                return Ok(Outcome {
                    solution: best,
                    complete: false,
                    counts,
                });
            }
            counts.generated += 1;

            let (next, used) = match child {
                Action::Act(action) => match self.sim.apply(level.state.clone(), &action) {
                    Ok(state) => (state, Some(action.skill)),
                    Err(_) => continue,
                },
                Action::Wait => match wait(self.sim, &level.state, threshold)? {
                    Some(state) => (state, None),
                    None => continue,
                },
            };

            if is_goal(self.sim, &next, threshold) {
                if best
                    .as_ref()
                    .is_none_or(|best| next.frames() < best.kill_frame)
                {
                    let mut found = timeline.clone();
                    found.extend(used.map(|skill| (skill, next.frames())));
                    best = Some(Solution {
                        timeline: found,
                        kill_frame: next.frames(),
                    });
                }
                continue;
            }

            // 목표가 아닌 상태의 처치 시각은 현재 프레임 이후이므로 incumbent를 앞설 수 없다.
            // 이미 펼친 상태는 그때의 incumbent가 지금보다 늦었으므로 다시 펼쳐도 얻을 것이 없다.
            if best
                .as_ref()
                .is_some_and(|best| next.frames() >= best.kill_frame)
                || !visited.insert(next.clone())
            {
                continue;
            }

            timeline.extend(used.map(|skill| (skill, next.frames())));
            counts.expanded += 1;
            stack.push(Level {
                children: children(self.sim, &next),
                state: next,
                recorded: used.is_some(),
            });
        }

        Ok(Outcome {
            solution: best,
            complete: true,
            counts,
        })
    }
}

/// Children in reverse order of trial, since they are taken with `pop`.
fn children(sim: &Simulator, state: &State) -> Vec<Action> {
    // 스킬 사용을 대기보다 먼저 시도해 첫 하강이 빨리 incumbent를 만들게 한다.
    let mut children = vec![Action::Wait];
    children.extend(sim.legal_actions(state).into_iter().rev().map(Action::Act));
    children
}

impl Algorithm for Dfbb<'_> {
    fn search(&self, threshold: f64) -> Result<Vec<(SkillUid, u16)>, Error> {
        self.solve(threshold, &mut |_| ControlFlow::Continue(()))?
            .solution
            .map(|solution| solution.timeline)
            .ok_or(Error::SearchFail(
                "no timeline reaches the threshold within the time limit",
            ))
    }
}
