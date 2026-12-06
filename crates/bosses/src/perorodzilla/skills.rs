//! Pattern numbers are collected in [`params`]. Once `data/bosses/perorodzilla.json` is parsed,
//! only [`params::Params::of`] and the frame constants need replacing.

use crate::create_boss_skill;
use crate::perorodzilla::state::PerorodzillaState;
use core::{
    character::Character,
    constants::MAX_STUDENT_COUNT,
    effect::{BuffKind, DebuffKind, Effect, EffectTiming},
    skill::{Skill, SkillEffect, SkillEffectTarget, SkillType},
    state::{State, StateData},
};

use error::Error::{self};
use params::Params;

/// Pattern numbers not yet in json. Anything still unmeasured is `None` or `0`, and the effects
/// that use it drop out silently.
pub mod params {
    use core::constants::MAX_STUDENT_COUNT;
    use core::difficulty::Difficulty;
    use core::skill::Region;
    use core::utils::time_to_ticks;

    /// Coefficients are all percentages, so the denominator is fixed.
    pub const PERCENT_DEN: u16 = 100;

    /// Converts a percentage to the per ten thousand scale of a buff or debuff.
    pub const PERCENT_TO_SCALE: u16 = 100;

    /// 3.666 seconds. Written as a reduced fraction because `time_to_ticks(3666, 1000)`
    /// overflows a u16 at `3666 * 30`.
    pub const WHITE_HOT_HEAT_VISION_FRAMES: u16 = time_to_ticks(1833, 500);
    pub const AQUA_BALL_FRAMES: u16 = 0;
    pub const SUMMON_MINION_FRAMES: u16 = 0;
    pub const ABSORB_MINION_FRAMES: u16 = 0;
    pub const HYPER_SPIRAL_GLARE_BEAM_FRAMES: u16 = 0;

    /// A constant because macro arguments cannot see `self`.
    pub const DOT_DURATION: u16 = time_to_ticks(10, 1);

    #[derive(Debug, Clone, Copy)]
    pub struct Params {
        pub def_down_amount: u32,
        pub def_down_duration: u16,

        pub dot_interval: u16,
        pub dot_duration: u16,

        pub heat_vision_percent: u16,
        pub chain_count: u8,
        /// The last value repeats when there are more targets.
        pub chain_percents: [u16; 2],

        pub blast_percent: u16,
        pub blast_region: Option<Region>,
        pub blast_atk_down_scale: u16,
        pub blast_atk_down_duration: u16,

        pub aqua_ball_percent: u16,
        pub aqua_ball_region: Option<Region>,
        pub aqua_ball_def_down: bool,

        pub hyper_spiral_percent: u16,

        pub big_minion_count: u8,
        pub shiny_minion_count: u8,
        pub shiny_blast_damage: u64,
        pub shiny_blast_region: Option<Region>,

        pub groggy_denominator: u8,
        pub small_minion_count: u8,
        pub knockback_on_groggy: bool,
        pub atg_gain_percent: u16,

        pub mystic_up_percent: u16,
    }

    impl Params {
        pub fn of(difficulty: Difficulty) -> Self {
            let mut params = Self {
                def_down_amount: 9_999,
                def_down_duration: time_to_ticks(60, 1),

                dot_interval: time_to_ticks(1, 1),
                dot_duration: DOT_DURATION,

                heat_vision_percent: 90,
                chain_count: 0,
                chain_percents: [0, 0],

                blast_percent: 0,
                blast_region: None,
                blast_atk_down_scale: 0,
                blast_atk_down_duration: 0,

                aqua_ball_percent: 400,
                aqua_ball_region: None,
                aqua_ball_def_down: false,

                hyper_spiral_percent: 300,

                // 마리 수 데이터가 없어 그로기 분모와 같다고 보고 임시로 둔다.
                big_minion_count: 7,
                shiny_minion_count: 0,
                shiny_blast_damage: 200_000,
                shiny_blast_region: None,

                groggy_denominator: 7,
                small_minion_count: 5,
                knockback_on_groggy: false,
                atg_gain_percent: 50,

                mystic_up_percent: 0,
            };

            if matches!(
                difficulty,
                Difficulty::Insane | Difficulty::Torment | Difficulty::Lunatic
            ) {
                params.blast_percent = 250;
                params.shiny_minion_count = 1;
                params.groggy_denominator = 10;
            }

            match difficulty {
                Difficulty::Torment => {
                    params.heat_vision_percent = 100;
                    params.chain_count = 2;
                    params.chain_percents = [20, 10];
                    params.blast_atk_down_scale = 50;
                    params.blast_atk_down_duration = time_to_ticks(40, 1);
                    params.groggy_denominator = 12;
                    params.mystic_up_percent = 50;
                }
                Difficulty::Lunatic => {
                    params.heat_vision_percent = 100;
                    params.chain_count = (MAX_STUDENT_COUNT - 1) as u8;
                    params.chain_percents = [40, 40];
                    params.blast_atk_down_scale = 50;
                    params.blast_atk_down_duration = time_to_ticks(40, 1);
                    params.aqua_ball_def_down = true;
                    params.groggy_denominator = 12;
                    params.knockback_on_groggy = true;
                    params.mystic_up_percent = 200;
                }
                _ => {}
            }

            params
        }
    }
}

fn damage_effect(percent: u16) -> Effect {
    Effect::Damage {
        coef_num: percent,
        coef_den: params::PERCENT_DEN,
    }
}

fn summon_minion_wave(boss: &mut StateData, params: Params) -> Result<(), Error> {
    let wave_start = boss.damage_taken().max();
    let extra = boss.extra_mut();
    let pero = extra
        .ok_or(Error::Empty)?
        .downcast_as_mut::<PerorodzillaState>()?;

    pero.damage_record_start = wave_start;
    pero.big_minions = params.big_minion_count;
    pero.shiny_minions = params.shiny_minion_count;
    pero.knocked_down = 0;
    pero.minion_damage = 0;

    Ok(())
}

/// All damage a minion takes passes to the boss, so growth in the boss damage log is read as
/// the minions' share. An approximation: it assumes most damage during a wave goes through the
/// minions, which are targeted first.
fn damage_since_wave_start(boss: &StateData) -> Result<u64, Error> {
    let pero = boss
        .extra()
        .ok_or(Error::Empty)?
        .downcast_as::<PerorodzillaState>()?;

    Ok(boss
        .damage_taken()
        .max()
        .saturating_sub(pero.damage_record_start))
}

/// Minions are targeted one at a time, so the wave's total damage divided by 50% of one
/// minion's hp is taken as the number knocked down. Undecidable when `big_minion_hp` is 0.
fn knockdown_count(boss: &StateData) -> u8 {
    let pero = boss.extra_as::<PerorodzillaState>();
    let threshold = pero.big_minion_hp / 2;

    if threshold == 0 {
        return 0;
    }

    ((pero.minion_damage / threshold) as u8).min(pero.big_minions)
}

/// The big minions' share of a shiny minion blast, which feeds the knockdown count.
///
/// Big minions have no individual coordinates, so every one still standing counts as in range.
fn shiny_blast_minion_share(boss: &StateData, params: Params) -> u64 {
    let pero = boss.extra_as::<PerorodzillaState>();
    let standing = pero.big_minions.saturating_sub(pero.knocked_down) as u64;

    params.shiny_blast_damage * params.shiny_minion_count as u64 * standing
}

/// `true` once the groggy gauge is full.
fn absorb_minion_wave(boss: &mut StateData, params: Params) -> Result<bool, Error> {
    let dealt = damage_since_wave_start(boss)?;
    boss.extra_as_mut::<PerorodzillaState>().minion_damage = dealt;

    let mut knocked = knockdown_count(boss);

    // 폭발이 다른 미니온을 더 넘어뜨린다. 개별 좌표가 없어 연쇄는 한 번만 계산한다.
    if knocked > 0 && params.shiny_minion_count > 0 && params.shiny_blast_region.is_some() {
        boss.extra_as_mut::<PerorodzillaState>().knocked_down = knocked;

        let minion_share = shiny_blast_minion_share(boss, params);
        boss.extra_as_mut::<PerorodzillaState>().minion_damage += minion_share;

        knocked = knockdown_count(boss);
    }

    let pero = boss.extra_as_mut::<PerorodzillaState>();
    pero.knocked_down = knocked;
    pero.groggy_numerator += knocked;
    pero.big_minions = 0;
    pero.shiny_minions = 0;
    pero.atg_percent = (pero.atg_percent + params.atg_gain_percent).min(100);

    if pero.groggy_numerator >= params.groggy_denominator {
        pero.groggy_numerator = 0;
        pero.small_minions = params.small_minion_count;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Must be called once at the start of a fight by whoever reads the json. Left unset, knockdown
/// detection stays disabled.
pub fn init_big_minion_hp(boss: &mut StateData, hp: u64) {
    boss.extra_as_mut::<PerorodzillaState>().big_minion_hp = hp;
}

create_boss_skill!(
    PerorodzillaWhiteHotHeatVision,
    params: params::Params,
    SkillType::Ex,
    0,
    effects(id, params) {
        let dot_timing = EffectTiming::Persistent {
            interval_frames: params.dot_interval,
            duration_frames: params.dot_duration,
        };

        let mut effects = vec![
            SkillEffect {
                id,
                timing: EffectTiming::Persistent {
                    interval_frames: 0,
                    duration_frames: params.def_down_duration,
                },
                targets: SkillEffectTarget::Student {
                    kind: Effect::Debuff {
                        ty: DebuffKind::Def,
                        scale: 0,
                        amount: params.def_down_amount,
                    },
                    count: 1,
                },
            },
            SkillEffect {
                id,
                timing: dot_timing,
                targets: SkillEffectTarget::Student {
                    kind: damage_effect(params.heat_vision_percent),
                    count: 1,
                },
            },
        ];

        // 첫 연쇄 대상만 [0]을 쓰고 나머지는 [1]을 반복.
        if params.chain_count > 0 {
            let [first, rest] = params.chain_percents;

            effects.push(SkillEffect {
                id,
                timing: dot_timing,
                targets: SkillEffectTarget::Student {
                    kind: damage_effect(first),
                    count: 1,
                },
            });

            if params.chain_count > 1 {
                effects.push(SkillEffect {
                    id,
                    timing: dot_timing,
                    targets: SkillEffectTarget::Student {
                        kind: damage_effect(rest),
                        count: params.chain_count - 1,
                    },
                });
            }
        }

        // 방어력 감소를 해제하지 못했을 때의 부채꼴 폭발.
        if params.blast_percent > 0
            && let Some(region) = params.blast_region
        {
            effects.push(SkillEffect {
                id,
                timing: EffectTiming::Instant,
                targets: SkillEffectTarget::Land {
                    kind: damage_effect(params.blast_percent),
                    region,
                },
            });

            if params.blast_atk_down_scale > 0 {
                effects.push(SkillEffect {
                    id,
                    timing: EffectTiming::Persistent {
                        interval_frames: 0,
                        duration_frames: params.blast_atk_down_duration,
                    },
                    targets: SkillEffectTarget::Land {
                        kind: Effect::Debuff {
                            ty: DebuffKind::Atk,
                            scale: params.blast_atk_down_scale * params::PERCENT_TO_SCALE,
                            amount: 0,
                        },
                        region,
                    },
                });
            }
        }

        effects
    },
    {
        fn apply(
            &self,
            state: State,
            _caster: &dyn Character,
            _targets: &[&dyn Character],
        ) -> State {
            state
        }
    }
);

create_boss_skill!(
    PerorodzillaAquaBall,
    params: params::Params,
    SkillType::Ex,
    1,
    effects(id, params) {
        let mut effects = Vec::new();

        if let Some(region) = params.aqua_ball_region {
            effects.push(SkillEffect {
                id,
                timing: EffectTiming::Instant,
                targets: SkillEffectTarget::Land {
                    kind: damage_effect(params.aqua_ball_percent),
                    region,
                },
            });

            if params.aqua_ball_def_down {
                effects.push(SkillEffect {
                    id,
                    timing: EffectTiming::Persistent {
                        interval_frames: 0,
                        duration_frames: params.def_down_duration,
                    },
                    targets: SkillEffectTarget::Land {
                        kind: Effect::Debuff {
                            ty: DebuffKind::Def,
                            scale: 0,
                            amount: params.def_down_amount,
                        },
                        region,
                    },
                });
            }
        }

        effects
    },
    {
        fn apply(
            &self,
            state: State,
            _caster: &dyn Character,
            _targets: &[&dyn Character],
        ) -> State {
            state
        }
    }
);

create_boss_skill!(
    PerorodzillaSummonMinion,
    params: params::Params,
    SkillType::Ex,
    2,
    effects(id, _params) {
        vec![SkillEffect {
            id,
            timing: EffectTiming::Instant,
            targets: SkillEffectTarget::Oneself {
                kind: Effect::new_other(Self::other_apply),
            },
        }]
    },
    {
        fn apply(
            &self,
            mut state: State,
            _caster: &dyn Character,
            _targets: &[&dyn Character],
        ) -> State {
            summon_minion_wave(state.boss_mut(), self.params)
                .expect("perorodzilla boss must carry its state");
            state
        }
    }
);

impl PerorodzillaSummonMinion {
    pub fn other_apply(
        _skill: &dyn Skill,
        _caster: &mut StateData,
        _targets: &mut [&mut StateData],
    ) {
        todo!()
    }
}

create_boss_skill!(
    PerorodzillaAbsorbMinion,
    params: params::Params,
    SkillType::Ex,
    3,
    effects(id, params) {
        let mut effects = vec![SkillEffect {
            id,
            timing: EffectTiming::Instant,
            targets: SkillEffectTarget::Oneself {
                kind: Effect::new_other(Self::other_apply),
            },
        }];

        if params.knockback_on_groggy {
            effects.push(SkillEffect {
                id,
                timing: EffectTiming::Instant,
                targets: SkillEffectTarget::Student {
                    kind: Effect::Move,
                    count: MAX_STUDENT_COUNT as u8,
                },
            });
        }

        effects
    },
    {
        fn apply(
            &self,
            mut state: State,
            _caster: &dyn Character,
            _targets: &[&dyn Character],
        ) -> State {
            let params = self.params;
            let is_groggy = absorb_minion_wave(state.boss_mut(), params)
                .expect("perorodzilla boss must carry its state");

            // 넉백 거리 데이터가 없어 좌표 변경은 보류한다.
            let _ = is_groggy && params.knockback_on_groggy;

            state
        }
    }
);

impl PerorodzillaAbsorbMinion {
    pub fn other_apply(
        _skill: &dyn Skill,
        _caster: &mut StateData,
        _targets: &mut [&mut StateData],
    ) {
        todo!()
    }
}

create_boss_skill!(
    PerorodzillaHyperSpiralGlareBeam,
    params: params::Params,
    SkillType::Ex,
    4,
    effects(id, params) {
        vec![SkillEffect {
            id,
            timing: EffectTiming::Instant,
            targets: SkillEffectTarget::Student {
                kind: damage_effect(params.hyper_spiral_percent),
                count: MAX_STUDENT_COUNT as u8,
            },
        }]
    },
    {
        fn apply(
            &self,
            mut state: State,
            _caster: &dyn Character,
            _targets: &[&dyn Character],
        ) -> State {
            let boss = state.boss_mut();

            // 게이지를 소모하는 쪽이 여기이므로 시전 조건을 직접 확인한다.
            if boss.extra_as::<PerorodzillaState>().atg_percent >= 100 {
                boss.extra_as_mut::<PerorodzillaState>().atg_percent = 0;
            }

            state
        }
    }
);

create_boss_skill!(
    PerorodzillaBurningPerorodzilla,
    params: params::Params,
    SkillType::Passive,
    5,
    effects(id, params) {
        let scale = params.mystic_up_percent * params::PERCENT_TO_SCALE;

        // Torment 미만에는 이 패시브가 배정되지 않는다.
        if scale == 0 {
            Vec::new()
        } else {
            vec![SkillEffect {
                id,
                timing: EffectTiming::Persistent {
                    interval_frames: 0,
                    duration_frames: u16::MAX,
                },
                targets: SkillEffectTarget::Oneself {
                    kind: Effect::Buff {
                        ty: BuffKind::MysticEffectiveness,
                        scale,
                        amount: 0,
                    },
                },
            }]
        }
    },
    {
        fn apply(
            &self,
            state: State,
            _caster: &dyn Character,
            _targets: &[&dyn Character],
        ) -> State {
            state
        }
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use core::{damage::Damage, difficulty::Difficulty, uid::Uid};

    #[test]
    fn absorb_tracks_damage_per_wave_and_returns_groggy_flag() {
        let params = Params::of(Difficulty::Normal); // big_minions = 7, groggy_denominator = 7
        let mut boss = StateData::new(
            Uid::new(1),
            10_000_000,
            6,
            Some(core::extra::init::<PerorodzillaState>()),
        );
        init_big_minion_hp(&mut boss, 100_000); // knockdown threshold = 50_000

        // Wave 1: 4 knockdowns (200_000 damage) -> not groggy yet.
        summon_minion_wave(&mut boss, params).unwrap();
        boss.damage_taken_mut().push(Damage::point(200_000));
        let groggy_1 = absorb_minion_wave(&mut boss, params).unwrap();
        assert!(!groggy_1);
        assert_eq!(boss.extra_as::<PerorodzillaState>().groggy_numerator, 4);

        // Wave 2: 0 damage -> must NOT recount Wave 1's 200_000 damage.
        summon_minion_wave(&mut boss, params).unwrap();
        let groggy_2 = absorb_minion_wave(&mut boss, params).unwrap();
        assert!(!groggy_2);
        assert_eq!(boss.extra_as::<PerorodzillaState>().groggy_numerator, 4);

        // Wave 3: 3 knockdowns (150_000 damage) -> 4 + 3 = 7 => groggy!
        summon_minion_wave(&mut boss, params).unwrap();
        boss.damage_taken_mut().push(Damage::point(150_000));
        let groggy_3 = absorb_minion_wave(&mut boss, params).unwrap();
        assert!(groggy_3);
        assert_eq!(boss.extra_as::<PerorodzillaState>().groggy_numerator, 0);
        assert_eq!(
            boss.extra_as::<PerorodzillaState>().small_minions,
            params.small_minion_count
        );
    }
}
