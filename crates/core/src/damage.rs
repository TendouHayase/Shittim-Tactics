use std::ops::{Div, Mul};

use stochastic::{dist::Uniform, pmf::Pmf};

use crate::{
    base::BaseStats,
    damage::utils::{
        apply_def, crit_damage_coefficient, crit_rate_fraction, stability_coefficient,
    },
    skill::SkillType,
    types::{AttackType, damage_scale, is_weak},
};

pub mod utils;

/// A damage distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Damage {
    pub normal: Uniform,
    pub crit: Uniform,
    pub crit_num: u32,
    pub crit_den: u32,
}

impl Default for Damage {
    fn default() -> Self {
        Self {
            normal: Uniform { min: 0, max: 0 },
            crit: Uniform { min: 0, max: 0 },
            crit_num: 0,
            crit_den: 1,
        }
    }
}

impl Damage {
    pub fn new(
        normal_max: u64,
        normal_min: u64,
        crit_max: u64,
        crit_min: u64,
        crit_num: u32,
        crit_den: u32,
    ) -> Self {
        Self {
            normal: Uniform {
                min: normal_min,
                max: normal_max,
            },
            crit: Uniform {
                min: crit_min,
                max: crit_max,
            },
            crit_num,
            crit_den,
        }
    }

    /// A hit that always deals exactly `value`.
    pub fn point(value: u64) -> Self {
        let roll = Uniform {
            min: value,
            max: value,
        };

        Self {
            normal: roll,
            crit: roll,
            crit_num: 0,
            crit_den: 1,
        }
    }

    pub fn expected_value(&self) -> u64 {
        if self.crit_den == 0 {
            return 0;
        }
        let crit_num = self.crit_num.min(self.crit_den) as u128;
        let crit_den = self.crit_den as u128;
        let normal_sum = self.normal.min as u128 + self.normal.max as u128;
        let crit_sum = self.crit.min as u128 + self.crit.max as u128;

        ((normal_sum * (crit_den - crit_num) + crit_sum * crit_num) / (2 * crit_den)) as u64
    }

    pub fn crit_rate(&self) -> f64 {
        self.crit_num as f64 / self.crit_den as f64
    }

    /// `src` and `tgt` are expected to already include their buffs and debuffs.
    pub fn attack_damage(
        src: &BaseStats,
        tgt: &BaseStats,
        scale_num: u64,
        scale_den: u64,
    ) -> Damage {
        let mut effectiveness_dmg_scale: u32 = 0;
        if is_weak(src.attack_type, tgt.armor_type) {
            match src.attack_type {
                AttackType::Explosive => effectiveness_dmg_scale = src.explosive_effectiveness,
                AttackType::Piercing => effectiveness_dmg_scale = src.piercing_effectiveness,
                AttackType::Mystic => effectiveness_dmg_scale = src.mystic_effectiveness,
                AttackType::Corrosive => effectiveness_dmg_scale = src.corrosive_effectiveness,
                AttackType::Sonic => effectiveness_dmg_scale = src.sonic_effectiveness,
                _ => (),
            }
        }

        effectiveness_dmg_scale += damage_scale(src.attack_type, tgt.armor_type);

        let mut max_dmg: u64 = src.atk.into();

        max_dmg *= effectiveness_dmg_scale as u64;

        max_dmg = apply_def(max_dmg, tgt.def, src.defense_piercing);

        // apply_def가 먼저 나눈 뒤 곱해 절사가 생기므로, 배율의 만분율 환산은 그 뒤에 한다.
        max_dmg /= 10000;

        max_dmg = max_dmg * src.dmg_dealt as u64 / 10000;
        // 10000이 중립값이라 그보다 낮으면 데미지가 늘어난다.
        max_dmg = max_dmg * 20000u64.saturating_sub(tgt.dmg_resist as u64) / 10000;

        max_dmg *= scale_num;
        max_dmg /= scale_den;

        let min_dmg: u64 =
            (max_dmg as f64 * stability_coefficient(src.stability, src.stability_rate)) as u64;

        let crit = crit_rate_fraction(src.crit, tgt.crit_res);
        let crit_mult = crit_damage_coefficient(src.crit_dmg, tgt.crit_dmg_res);

        Damage {
            normal: Uniform {
                min: min_dmg,
                max: max_dmg,
            },
            crit: Uniform {
                min: (min_dmg as f64 * crit_mult) as u64,
                max: (max_dmg as f64 * crit_mult) as u64,
            },
            crit_num: crit.0,
            crit_den: crit.1,
        }
    }

    /// Like [`attack_damage`](Self::attack_damage), plus skill-type modifiers
    /// (`ex_skill_dmg_dealt` / `ex_skill_dmg_resist` when `skill_type == SkillType::Ex`).
    pub fn skill_damage(
        src: &BaseStats,
        tgt: &BaseStats,
        skill_type: SkillType,
        scale_num: u64,
        scale_den: u64,
    ) -> Damage {
        let mut dmg = Self::attack_damage(src, tgt, scale_num, scale_den);
        if skill_type == SkillType::Ex {
            let dealt = src.ex_skill_dmg_dealt as u128;
            let res = 20_000u128.saturating_sub(tgt.ex_skill_dmg_resist as u128);
            let scale = |v: u64| ((v as u128 * dealt / 10_000) * res / 10_000) as u64;
            dmg.normal.min = scale(dmg.normal.min);
            dmg.normal.max = scale(dmg.normal.max);
            dmg.crit.min = scale(dmg.crit.min);
            dmg.crit.max = scale(dmg.crit.max);
        }
        dmg
    }
}

impl Mul<u64> for Damage {
    type Output = Damage;
    fn mul(self, rhs: u64) -> Self::Output {
        Damage {
            normal: Uniform {
                min: self.normal.min * rhs,
                max: self.normal.max * rhs,
            },
            crit: Uniform {
                min: self.crit.min * rhs,
                max: self.crit.max * rhs,
            },
            crit_num: self.crit_num,
            crit_den: self.crit_den,
        }
    }
}

impl Div<u64> for Damage {
    type Output = Damage;
    fn div(self, rhs: u64) -> Self::Output {
        Damage {
            normal: Uniform {
                min: self.normal.min / rhs,
                max: self.normal.max / rhs,
            },
            crit: Uniform {
                min: self.crit.min / rhs,
                max: self.crit.max / rhs,
            },
            crit_num: self.crit_num,
            crit_den: self.crit_den,
        }
    }
}

/// How a hit's rolls are turned into what accumulates on its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DamageMode {
    /// Collapse every hit to its expected value.
    #[default]
    Deterministic,
    /// Keep the full range and crit split of every hit.
    Distribution,
}

impl DamageMode {
    pub fn resolve(self, damage: Damage) -> Damage {
        match self {
            DamageMode::Distribution => damage,
            DamageMode::Deterministic => Damage::point(damage.expected_value()),
        }
    }
}

/// Common interface for accumulating hits and querying damage bounds / tail probabilities.
///
/// Future distribution backends (e.g. a conditioned grid) implement this trait and plug into
/// [`DamageDist`] without affecting callers outside `core::damage`.
pub trait DamageModel {
    fn push(&mut self, dmg: Damage);

    /// Exact integer lower bound, never approximated by any backend. A\*'s
    /// admissibility rests on `min` and `max` staying hard.
    fn min(&self) -> u64;

    /// Exact integer upper bound.
    fn max(&self) -> u64;

    /// P(S >= t)
    fn tail(&self, t: u64) -> f64;

    /// P(S < t)
    fn cdf(&self, t: u64) -> f64;

    /// P(a <= S <= b)
    fn range(&self, a: u64, b: u64) -> f64;
}

/// Deterministic damage accumulator that sums each hit's expected value with zero heap allocation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ExpectedDamage {
    total: u64,
}

impl ExpectedDamage {
    pub const fn new(total: u64) -> Self {
        Self { total }
    }

    pub const fn total(&self) -> u64 {
        self.total
    }
}

impl DamageModel for ExpectedDamage {
    fn push(&mut self, dmg: Damage) {
        self.total = self.total.saturating_add(dmg.expected_value());
    }

    fn min(&self) -> u64 {
        self.total
    }

    fn max(&self) -> u64 {
        self.total
    }

    fn tail(&self, t: u64) -> f64 {
        if self.total >= t { 1.0 } else { 0.0 }
    }

    fn cdf(&self, t: u64) -> f64 {
        if self.total < t { 1.0 } else { 0.0 }
    }

    fn range(&self, a: u64, b: u64) -> f64 {
        if a <= b && a <= self.total && self.total <= b {
            1.0
        } else {
            0.0
        }
    }
}

impl DamageModel for Pmf {
    fn push(&mut self, dmg: Damage) {
        Pmf::push(self, dmg.normal, dmg.crit, dmg.crit_rate());
    }

    fn min(&self) -> u64 {
        Pmf::min(self)
    }

    fn max(&self) -> u64 {
        Pmf::max(self)
    }

    fn tail(&self, t: u64) -> f64 {
        Pmf::tail(self, t)
    }

    fn cdf(&self, t: u64) -> f64 {
        Pmf::cdf(self, t)
    }

    fn range(&self, a: u64, b: u64) -> f64 {
        Pmf::range(self, a, b)
    }
}

/// Distribution (or deterministic expected total) of a sum of hits.
///
/// **This is the frozen boundary between the search and the probability code.**
/// Defaults to [`DamageDist::Expected`] so expected-value builds avoid heap allocations;
/// distribution-based runs select [`DamageDist::Pmf`] (and later a conditioned grid) via
/// [`DamageDist::for_mode`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DamageDist {
    Expected(ExpectedDamage),
    Pmf(Pmf),
}

impl Default for DamageDist {
    fn default() -> Self {
        Self::expected()
    }
}

impl DamageDist {
    pub const fn expected() -> Self {
        Self::Expected(ExpectedDamage::new(0))
    }

    pub fn pmf() -> Self {
        Self::Pmf(Pmf::default())
    }

    pub fn for_mode(mode: DamageMode) -> Self {
        match mode {
            DamageMode::Deterministic => Self::expected(),
            DamageMode::Distribution => Self::pmf(),
        }
    }

    pub fn push(&mut self, dmg: Damage) {
        <Self as DamageModel>::push(self, dmg);
    }

    /// Exact integer bound, never approximated by any backend. A\*'s
    /// admissibility rests on these two staying hard, so a backend swap may
    /// not turn them into estimates.
    pub fn min(&self) -> u64 {
        <Self as DamageModel>::min(self)
    }

    pub fn max(&self) -> u64 {
        <Self as DamageModel>::max(self)
    }

    /// P(S >= t)
    pub fn tail(&self, t: u64) -> f64 {
        <Self as DamageModel>::tail(self, t)
    }

    /// P(S < t)
    pub fn cdf(&self, t: u64) -> f64 {
        <Self as DamageModel>::cdf(self, t)
    }

    /// P(a <= S <= b)
    pub fn range(&self, a: u64, b: u64) -> f64 {
        <Self as DamageModel>::range(self, a, b)
    }
}

impl DamageModel for DamageDist {
    fn push(&mut self, dmg: Damage) {
        match self {
            DamageDist::Expected(acc) => acc.push(dmg),
            DamageDist::Pmf(pmf) => DamageModel::push(pmf, dmg),
        }
    }

    fn min(&self) -> u64 {
        match self {
            DamageDist::Expected(acc) => acc.min(),
            DamageDist::Pmf(pmf) => pmf.min(),
        }
    }

    fn max(&self) -> u64 {
        match self {
            DamageDist::Expected(acc) => acc.max(),
            DamageDist::Pmf(pmf) => pmf.max(),
        }
    }

    fn tail(&self, t: u64) -> f64 {
        match self {
            DamageDist::Expected(acc) => acc.tail(t),
            DamageDist::Pmf(pmf) => pmf.tail(t),
        }
    }

    fn cdf(&self, t: u64) -> f64 {
        match self {
            DamageDist::Expected(acc) => acc.cdf(t),
            DamageDist::Pmf(pmf) => pmf.cdf(t),
        }
    }

    fn range(&self, a: u64, b: u64) -> f64 {
        match self {
            DamageDist::Expected(acc) => acc.range(a, b),
            DamageDist::Pmf(pmf) => pmf.range(a, b),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::damage::utils::{crit_rate, delta_cc_time};
    use crate::types::ArmorType;

    fn sample_stats(attack_type: AttackType, armor_type: ArmorType) -> BaseStats {
        BaseStats::builder()
            .hp(100_000)
            .atk(10_000)
            .def(100)
            .healing(1_000)
            .accuracy(1_000)
            .evasion(100)
            .crit(500)
            .crit_res(100)
            .crit_dmg(20_000)
            .crit_dmg_res(5_000)
            .stability(1_000)
            .stability_rate(2_000)
            .normal_attack_range(650)
            .mag_count(5)
            .attack_type(attack_type)
            .armor_type(armor_type)
            .explosive_effectiveness(10_000)
            .piercing_effectiveness(10_000)
            .corrosive_effectiveness(10_000)
            .mystic_effectiveness(10_000)
            .sonic_effectiveness(10_000)
            .build()
    }

    #[test]
    fn apply_def_clamps_piercing_and_preserves_small_values() {
        assert_eq!(apply_def(1_000, 0, 0), 1_000);
        assert_eq!(apply_def(1_000, 50, 200), 1_000);
        assert_eq!(apply_def(2_000, 1_666, 0), 1_000);
    }

    #[test]
    fn crit_helpers_clamp_below_resistance() {
        assert_eq!(crit_rate_fraction(100, 200), (0, 666));
        assert_eq!(crit_rate(100, 200), 0.0);
        assert_eq!(crit_damage_coefficient(20_000, 5_000), 1.5);
        assert_eq!(crit_damage_coefficient(20_000, 8_000), 1.2);
        assert_eq!(crit_damage_coefficient(15_000, 8_000), 1.0);
        assert_eq!(crit_damage_coefficient(5_000, 8_000), 1.0);
        assert_eq!(delta_cc_time(1.0, 50, 200), 0.0);
    }

    #[test]
    fn attack_damage_applies_crit_dmg_res() {
        let src = sample_stats(AttackType::Normal, ArmorType::Normal);
        let mut tgt = sample_stats(AttackType::Normal, ArmorType::Normal);
        tgt.def = 0;
        tgt.crit_dmg_res = 8_000;

        let dmg = Damage::attack_damage(&src, &tgt, 100, 100);
        assert_eq!(dmg.normal.max, 10_000);
        // crit_dmg (20000) - crit_dmg_res (8000) = 12000 => 1.2x
        assert_eq!(dmg.crit.max, 12_000);
    }

    #[test]
    fn expected_value_avoids_early_halving_truncation() {
        let dmg = Damage::new(2, 1, 4, 3, 1, 4);
        // 0.75 * 1.5 + 0.25 * 3.5 = 2.0
        assert_eq!(dmg.expected_value(), 2);
        assert_eq!(Damage::point(42).expected_value(), 42);
    }

    fn check_point_queries<D: DamageModel>(model: &mut D, value: u64) {
        model.push(Damage::point(value));

        assert_eq!(model.min(), value);
        assert_eq!(model.max(), value);
        assert_eq!(model.tail(value), 1.0);
        assert_eq!(model.tail(value + 1), 0.0);
        assert_eq!(model.cdf(value), 0.0);
        assert_eq!(model.cdf(value + 1), 1.0);
        assert_eq!(model.range(value, value), 1.0);
        assert_eq!(model.range(0, value - 1), 0.0);
        assert_eq!(model.range(value + 1, value), 0.0);
    }

    #[test]
    fn expected_and_pmf_agree_on_point_hits() {
        check_point_queries(&mut ExpectedDamage::default(), 500);
        check_point_queries(&mut DamageDist::for_mode(DamageMode::Deterministic), 500);
        check_point_queries(&mut DamageDist::for_mode(DamageMode::Distribution), 500);
    }

    #[test]
    fn damage_dist_switches_behavior_by_mode() {
        let hit = Damage::new(10, 0, 20, 10, 1, 2);

        let mut expected = DamageDist::for_mode(DamageMode::Deterministic);
        expected.push(hit);
        assert_eq!(expected.min(), hit.expected_value());
        assert_eq!(expected.max(), hit.expected_value());
        assert_eq!(expected.tail(hit.expected_value()), 1.0);

        let mut dist = DamageDist::for_mode(DamageMode::Distribution);
        dist.push(hit);
        assert_eq!(dist.min(), 0);
        assert_eq!(dist.max(), 20);
        assert!(dist.tail(15) > 0.0 && dist.tail(15) < 1.0);
    }
}
