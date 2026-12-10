use std::ops::{Div, Mul};

use crate::{
    base::BaseStats,
    damage::utils::{
        apply_def, crit_damage_coefficient, crit_rate_fraction, stability_coefficient,
    },
    skill::SkillType,
    types::{AttackType, damage_scale, is_weak},
};

pub mod utils;

/// How [`State::settle_hits`](crate::state::State::settle_hits) turns a hit into the damage the
/// boss takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DamageMode {
    /// Every hit deals its expected value.
    #[default]
    Expected,
    /// Every hit rolls its crit and range from `seed` and the hit's
    /// [`HitKey`](crate::state::HitKey), so a hit rolls the same in every run sharing the seed,
    /// whatever the rest of the tactic does.
    Sampled { seed: u64 },
}

/// An inclusive damage range, rolled uniformly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Uniform {
    pub min: u64,
    pub max: u64,
}

/// The damage of one hit: a uniform roll over the normal or the crit range.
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

    /// One roll of this hit, from two uniformly random words: `crit_draw` decides the crit and
    /// `range_draw` picks the value in the chosen range.
    pub fn sample(&self, crit_draw: u64, range_draw: u64) -> u64 {
        if self.crit_den == 0 {
            return 0;
        }

        // 곱셈-시프트로 [0, n) 정수를 뽑는다. 나눗셈이 없고 편향은 n / 2^64 이하다.
        let below = |draw: u64, n: u128| (draw as u128 * n) >> 64;

        let crit_num = self.crit_num.min(self.crit_den) as u128;
        let roll = if below(crit_draw, self.crit_den as u128) < crit_num {
            self.crit
        } else {
            self.normal
        };

        roll.min + below(range_draw, (roll.max - roll.min) as u128 + 1) as u64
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

        // 방어 적용 전 곱해진 만분율 배율을 여기서 환산해 중간 정밀도를 보존한다.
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
}
