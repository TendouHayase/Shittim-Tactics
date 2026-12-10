pub const TPS: u16 = 30;
/// Fixed-point units in one cost.
///
/// Each student's cost recovery stat is per second in ten-thousandths of a cost, and the party
/// recovers their sum, which changes as buffs come and go. Scaling by `TPS` as well makes one tick
/// worth exactly that sum in units, whatever it is, so regeneration never rounds. Signed because a
/// cost loan lets the cost go below zero.
pub const COST_UNIT: i32 = 10_000 * TPS as i32;
/// The cost cap before unique weapon options raise it.
pub const BASE_MAX_COST: i32 = 10 * COST_UNIT;
/// How much each student with the [`MaxCostUp`](crate::student::stats::UniqueWeapon4StarOption)
/// option raises the cost cap.
pub const MAX_COST_UP: i32 = COST_UNIT / 2;
pub const TOTAL_ASSAULT_HAND_SIZE: usize = 3;
pub const FINAL_RESTRICTION_RELEASE_HAND_SIZE: usize = 5;
pub const MAX_STUDENT_COUNT: usize = 10;
pub const MAX_SKILL_LEVEL: usize = 10;
pub const MAX_EX_SKILL_LEVEL: usize = 5;
pub const STUDENT_SKILL_COUNT: usize = 3;
