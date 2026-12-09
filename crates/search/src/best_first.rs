use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashSet},
    sync::Arc,
};

use core::{actions::ActionContext, state::State};
use error::Error;
use simulator::Simulator;

use crate::{
    astar::node::Node,
    objective::{Solution, is_goal},
    transition::wait,
};

/// Expands in order of `g + value`, where `g` is the frame of the state.
///
/// `actions` lists the skill uses to branch on. Waiting for the next event is always tried as
/// well, so it stays a choice regardless of the policy.
pub(crate) fn best_first(
    sim: &Simulator,
    threshold: f64,
    value: impl Fn(&State) -> u64,
    actions: impl Fn(&State) -> Vec<ActionContext>,
) -> Result<Solution, Error> {
    let mut open: BinaryHeap<Reverse<Arc<Node>>> = BinaryHeap::new();
    // g가 항상 상태 안의 frames와 같으므로 같은 상태를 다시 펼칠 이유가 없다.
    let mut closed: HashSet<State> = HashSet::new();

    let initial = sim.initial_state();
    let h = value(&initial);
    open.push(Reverse(Arc::new(Node::new(initial, 0, h))));

    while let Some(Reverse(node)) = open.pop() {
        if is_goal(sim, &node.state, threshold) {
            return solution(&node);
        }

        if !closed.insert(node.state.clone()) {
            continue;
        }

        let mut push = |state: State, action: Option<ActionContext>| {
            let g = state.frames().into();
            let h = value(&state);
            open.push(Reverse(Arc::new(Node::from_parent_node(
                state,
                g,
                h,
                node.clone(),
                action,
            ))));
        };

        for action in actions(&node.state) {
            if let Ok(state) = sim.apply(node.state.clone(), &action) {
                push(state, Some(action));
            }
        }

        if let Some(state) = wait(sim, &node.state, threshold)? {
            push(state, None);
        }
    }

    Err(Error::SearchFail(
        "no timeline reaches the threshold within the time limit",
    ))
}

fn solution(goal: &Arc<Node>) -> Result<Solution, Error> {
    let mut timeline = Vec::new();
    let mut node = goal.clone();

    loop {
        if let Some(action) = node.get_action() {
            let skill = action.skill;
            timeline.push((skill, node.state.frames()));
        }

        let Some(parent) = node.get_parent() else {
            break;
        };
        node = parent;
    }

    timeline.reverse();

    Ok(Solution {
        timeline,
        kill_frame: goal.state.frames(),
    })
}
