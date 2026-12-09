//! # core
//!
//! Domain types and rules shared by the rest of the workspace: stats, gear tables, skills,
//! effects, battle state, and damage models.

pub mod actions;
pub mod base;
pub mod boss;
pub mod character;
pub mod constants;
pub mod damage;
pub mod difficulty;
pub mod effect;
pub mod extra;
pub mod locale;
pub mod skill;
pub mod stat;
pub mod state;
pub mod student;
pub mod table;
pub mod terrains;
pub mod types;
pub mod uid;
pub mod utils;

pub use std::default;
pub use std::marker;
