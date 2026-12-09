//! Depth-first branch and bound over event-time timelines.
//!
//! Explores the same transitions as [`best_first`](crate::best_first) but keeps only the current
//! path in memory, so it can stop at any time and still hand back the best timeline found.

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use core::{actions::ActionContext, state::State, uid::SkillUid};
use error::Error;
use simulator::{Simulator, Timeline};

use crate::{
    algorithm::Algorithm,
    objective::{Solution, is_goal},
    transition::wait,
};

/// Limits that let the search return before it has proven its incumbent optimal.
#[derive(Debug, Clone, Copy, Default)]
pub struct Budget {
    pub max_nodes: Option<u64>,
    pub max_time: Option<Duration>,
}

#[derive(Debug)]
pub struct Outcome {
    pub solution: Option<Solution>,
    /// `true` when every branch was explored or pruned, which makes `solution` optimal.
    pub complete: bool,
    pub expanded: u64,
}

pub struct Dfbb<'a> {
    sim: &'a Simulator,
    budget: Budget,
}

enum Child {
    Act(ActionContext),
    Wait,
}

struct Level {
    state: State,
    children: Vec<Child>,
    /// Whether entering this level pushed a skill use onto the timeline.
    recorded: bool,
}

impl<'a> Dfbb<'a> {
    pub fn new(sim: &'a Simulator, budget: Budget) -> Self {
        Dfbb { sim, budget }
    }

    pub fn solve(&self, threshold: f64) -> Result<Outcome, Error> {
        let started = Instant::now();
        let initial = self.sim.initial_state();

        if is_goal(self.sim, &initial, threshold) {
            return Ok(Outcome {
                solution: Some(Solution {
                    timeline: Vec::new(),
                    kill_frame: initial.frames(),
                }),
                complete: true,
                expanded: 0,
            });
        }

        let mut best: Option<Solution> = None;
        let mut visited: HashSet<State> = HashSet::new();
        let mut timeline: Timeline = Vec::new();
        let mut expanded = 0;

        visited.insert(initial.clone());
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

            if self.exhausted(expanded, started) {
                return Ok(Outcome {
                    solution: best,
                    complete: false,
                    expanded,
                });
            }
            expanded += 1;

            let (next, used) = match child {
                Child::Act(action) => match self.sim.apply(level.state.clone(), &action) {
                    Ok(state) => (state, Some(action.skill)),
                    Err(_) => continue,
                },
                Child::Wait => match wait(self.sim, &level.state, threshold)? {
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
            stack.push(Level {
                children: children(self.sim, &next),
                state: next,
                recorded: used.is_some(),
            });
        }

        Ok(Outcome {
            solution: best,
            complete: true,
            expanded,
        })
    }

    fn exhausted(&self, expanded: u64, started: Instant) -> bool {
        self.budget.max_nodes.is_some_and(|max| expanded >= max)
            || self
                .budget
                .max_time
                .is_some_and(|max| started.elapsed() >= max)
    }
}

/// Children in reverse order of trial, since they are taken with `pop`.
fn children(sim: &Simulator, state: &State) -> Vec<Child> {
    // 스킬 사용을 대기보다 먼저 시도해 첫 하강이 빨리 incumbent를 만들게 한다.
    let mut children = vec![Child::Wait];
    children.extend(sim.legal_actions(state).into_iter().rev().map(Child::Act));
    children
}

impl Algorithm for Dfbb<'_> {
    fn search(&self, threshold: f64) -> Result<Vec<(SkillUid, u16)>, Error> {
        self.solve(threshold)?
            .solution
            .map(|solution| solution.timeline)
            .ok_or(Error::SearchFail(
                "no timeline reaches the threshold within the time limit or budget",
            ))
    }
}
