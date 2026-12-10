//! A tactic is the plan a player writes down: bursts of Ex skill inputs, each fired once its
//! trigger holds. It is read from json, which the ui writes.

use core::{constants::COST_UNIT, uid::Uid};

use error::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tactic {
    pub bursts: Vec<Burst>,
}

impl Tactic {
    pub fn from_file(path: &str) -> Result<Self, Error> {
        parsing_json::read_json(path)
    }
}

/// Ex skill inputs played back to back once every given trigger holds.
///
/// Triggers are looked at only after the previous burst has been played. With neither given,
/// the burst follows the previous one at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Burst {
    /// In tenths of a cost, written in json as the cost itself (`4.5`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_tenths",
        deserialize_with = "deserialize_tenths"
    )]
    pub cost: Option<i16>,

    /// Elapsed frames since the battle started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u16>,

    pub skills: Vec<Input>,
}

impl Burst {
    /// The cost trigger in fixed-point units, comparable with [`State::cost`](core::state::State).
    pub fn cost_units(&self) -> Option<i32> {
        self.cost.map(|tenths| tenths as i32 * (COST_UNIT / 10))
    }
}

/// One Ex skill input, named by the student who owns it. Every student has a single Ex skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Input {
    Student(Uid),
    /// For skills whose target the player picks.
    Targeted {
        student: Uid,
        target: Uid,
    },
}

impl Input {
    pub fn student(self) -> Uid {
        match self {
            Input::Student(student) | Input::Targeted { student, .. } => student,
        }
    }

    pub fn target(self) -> Option<Uid> {
        match self {
            Input::Student(_) => None,
            Input::Targeted { target, .. } => Some(target),
        }
    }
}

/// Only the 0.1 step is checked here. The cost range depends on the party and the cost loans in
/// effect, so the simulator judges it.
fn deserialize_tenths<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<i16>, D::Error> {
    use serde::de::Error as _;

    let Some(cost) = Option::<f64>::deserialize(deserializer)? else {
        return Ok(None);
    };

    // json 숫자는 f64로 들어오므로 0.1의 배수인지는 오차를 두고 본다.
    let tenths = (cost * 10.0).round();
    if (cost * 10.0 - tenths).abs() > 1e-6 {
        return Err(D::Error::custom(format!(
            "cost {cost} is not a multiple of 0.1"
        )));
    }
    if !(i16::MIN as f64..=i16::MAX as f64).contains(&tenths) {
        return Err(D::Error::custom(format!("cost {cost} does not fit")));
    }

    Ok(Some(tenths as i16))
}

fn serialize_tenths<S: Serializer>(tenths: &Option<i16>, serializer: S) -> Result<S::Ok, S::Error> {
    match tenths {
        Some(tenths) => serializer.serialize_f64(*tenths as f64 / 10.0),
        None => serializer.serialize_none(),
    }
}
