use std::{collections::VecDeque, sync::Arc};

use error::{Error, Rejection};

use core::{
    actions::ActionContext,
    boss::Boss,
    character::Character,
    constants::{BASE_MAX_COST, COST_UNIT, MAX_COST_UP, STUDENT_SKILL_COUNT},
    damage::DamageMode,
    effect::{BuffKind, Effect},
    skill::{
        ApplyContext, Region, Skill, SkillEffectTarget, SkillTrigger, SkillType, TargetSpec,
        stats_at,
    },
    state::{PendingCast, State, StateData},
    student::Student,
    uid::{SkillUid, Uid},
    utils::{Position, euclidean_distance, is_inside},
};

use crate::scenario::Scenario;

pub struct Simulator {
    pub students: Vec<Student>,
    pub boss: Boss,
    pub skills: Vec<Arc<dyn Skill>>,

    limit_ticks: u16,

    initial_skill_queue: VecDeque<SkillUid>,

    min_input_interval: u16,

    max_cost: i32,
}

impl Simulator {
    pub fn new(params: Scenario) -> Self {
        let raising = params
            .students
            .iter()
            .filter(|student| student.raises_max_cost)
            .count() as i32;

        Self {
            max_cost: BASE_MAX_COST + MAX_COST_UP * raising,
            students: params.students,
            boss: params.boss,
            skills: params.skills,
            limit_ticks: params.limit_ticks,
            initial_skill_queue: params.initial_skill_queue.into(),
            min_input_interval: params.min_input_interval,
        }
    }

    pub fn initial_state(&self, damage_mode: DamageMode) -> State {
        let students: Vec<StateData> = self
            .students
            .iter()
            .map(|student| {
                // 학생 스킬수는 항상 3
                StateData::new(
                    student.uid(),
                    student.stats().hp,
                    STUDENT_SKILL_COUNT,
                    student.extra.map(|init| init()),
                )
            })
            .collect();
        let boss = StateData::new(
            self.boss.uid(),
            self.boss.stats().hp,
            self.boss.skills.len(),
            self.boss.extra.map(|init| init()),
        );

        let mut state = State::new(
            &students,
            boss,
            0,
            0,
            self.initial_skill_queue.clone(),
            damage_mode,
        );

        // 전투 시작 시 패시브 스킬을 적용하고 주기 스킬의 첫 발동을 예약한다.
        for skill in &self.skills {
            match skill.trigger() {
                SkillTrigger::Passive => {
                    let action = ActionContext {
                        caster: skill.owner_uid(),
                        targets: resolve_targets(&state, skill.as_ref()),
                        skill: skill.uid(),
                    };
                    if let Ok(next) = self.finish_cast(state.clone(), &action) {
                        state = next;
                    }
                }
                SkillTrigger::Periodic {
                    initial_delay_frames,
                    ..
                } => {
                    let frame = initial_delay_frames.saturating_add(skill.frames());
                    if !self.is_time_over(frame) {
                        state.schedule_cast(PendingCast {
                            frame,
                            action: ActionContext {
                                caster: skill.owner_uid(),
                                targets: resolve_targets(&state, skill.as_ref()),
                                skill: skill.uid(),
                            },
                        });
                    }
                }
                SkillTrigger::Manual | SkillTrigger::Event(_) => {}
            }
        }

        state = state.settle_hits();
        state
    }

    pub fn legal_actions(&self, state: &State) -> Vec<ActionContext> {
        let mut actions = Vec::new();

        for skill in self
            .hand(state)
            .filter(|skill| self.ticks_until_ready(state, *skill) == Some(0))
        {
            match skill.target_spec() {
                TargetSpec::Auto => actions.push(ActionContext {
                    caster: skill.owner_uid(),
                    targets: resolve_targets(state, skill),
                    skill: skill.uid(),
                }),
                TargetSpec::Boss => actions.push(ActionContext {
                    caster: skill.owner_uid(),
                    targets: vec![state.boss().uid()],
                    skill: skill.uid(),
                }),
                TargetSpec::SelectStudent { include_self } => {
                    for student in state.students() {
                        if include_self || student.uid() != skill.owner_uid() {
                            actions.push(ActionContext {
                                caster: skill.owner_uid(),
                                targets: vec![student.uid()],
                                skill: skill.uid(),
                            });
                        }
                    }
                }
            }
        }

        actions
    }

    pub fn apply(&self, mut state: State, action: &ActionContext) -> Result<State, Error> {
        let skill = self.lookup_skill(action.skill).ok_or(Error::NotFound)?;
        let caster = self
            .character_by_uid(action.caster)
            .ok_or(Error::NotFound)?;

        if self.is_player_input(skill) {
            play_from_hand(&mut state, skill, caster, self.min_input_interval)?;
        }

        // 효과와 데미지는 시전 시간이 지나야 들어간다.
        state.schedule_cast(PendingCast {
            frame: state.frames().saturating_add(skill.frames()),
            action: action.clone(),
        });

        // 시전 시간이 0이면 다음 advance를 기다리지 않는다.
        let now = state.frames();
        state = self.finish_due_casts(state, now)?;
        state = state.settle_hits();

        Ok(state)
    }

    fn finish_due_casts(&self, mut state: State, until: u16) -> Result<State, Error> {
        let now = state.frames();

        // 시전 완료가 새 시전을 예약할 수 있어 하나씩 꺼낸다.
        while let Some(cast) = state.pop_cast_due(until) {
            // 효과의 시각이 시전 완료 기준으로 잡히고, 그 전 타격을 볼 수 있도록 시각을 맞춘다.
            state.frames = cast.frame;
            state = state.settle_hits();
            state = self.finish_cast(state, &cast.action)?;
        }

        state.frames = now;
        Ok(state)
    }

    fn finish_cast(&self, mut state: State, action: &ActionContext) -> Result<State, Error> {
        let skill = self.lookup_skill(action.skill).ok_or(Error::NotFound)?;
        let caster = self
            .character_by_uid(action.caster)
            .ok_or(Error::NotFound)?;

        // 타깃은 거리 순서를 보존하도록 action.targets 순서로 담음.
        let targets: Vec<&dyn Character> = action
            .targets
            .iter()
            .map(|&tgt| self.character_by_uid(tgt).ok_or(Error::NotFound))
            .collect::<Result<Vec<&dyn Character>, Error>>()?;

        let students: Vec<&dyn Character> = self
            .students
            .iter()
            .map(|student| student as &dyn Character)
            .collect();

        let ctx = ApplyContext {
            caster,
            targets: &targets,
            boss: &self.boss,
            students: &students,
            terrain: self.boss.stats.terrain,
        };

        state.begin_cast(action.skill);
        let mut state = skill.apply(state, &ctx);

        // 주기 스킬이면 다음 발동 시각을 예약한다.
        if let SkillTrigger::Periodic {
            interval_frames, ..
        } = skill.trigger()
            && interval_frames > 0
        {
            let next_frame = state.frames().saturating_add(interval_frames);
            if !self.is_time_over(next_frame) {
                state.schedule_cast(PendingCast {
                    frame: next_frame,
                    action: ActionContext {
                        caster: skill.owner_uid(),
                        targets: resolve_targets(&state, skill),
                        skill: skill.uid(),
                    },
                });
            }
        }

        Ok(state)
    }

    pub fn advance(&self, state: &State, delta_ticks: u16) -> Result<State, Error> {
        // next_event_frames가 u16::MAX를 돌려줄 수 있어 그냥 더하면 넘침.
        let end_tick = state.frames.saturating_add(delta_ticks);
        let mut next = self.finish_due_casts(state.clone(), state.frames)?;

        // 회복률은 시전 완료로 효과가 걸리거나 효과가 만료될 때만 바뀌므로, 그 경계마다 끊어
        // 구간별 회복률로 적분한다.
        while next.frames < end_tick {
            let now = next.frames;
            let cast = next.pending_casts.first().map(|cast| cast.frame);
            let segment_end = cost_boundaries(&next)
                .chain(cast)
                .filter(|&frame| frame > now)
                .fold(end_tick, u16::min);
            let elapsed = segment_end - now;

            let cost_per_second = self.current_cost_per_second(&next);
            next.cost = regenerated_cost(next.cost, elapsed, cost_per_second, self.max_cost);

            let (boss, students) = next.split_mut();
            for data in std::iter::once(boss).chain(students.iter_mut()) {
                tick_down(data, elapsed, segment_end);
            }

            next.frames = segment_end;
            next = self.finish_due_casts(next, segment_end)?;
        }

        next = next.settle_hits();
        Ok(next)
    }

    /// Ticks until the next decision point, or `u16::MAX` if there is none: a skill in the hand
    /// becomes usable, or a student's Ex skill finishes casting.
    ///
    /// A finished cast counts because its effects can make a skill usable on that very frame,
    /// as a cost overload does, which the readiness of the current state cannot foresee.
    pub fn next_event_frames(&self, state: &State) -> u16 {
        let now = state.frames();

        let ready = self
            .hand(state)
            .filter_map(|skill| self.ticks_until_ready(state, skill))
            // 이미 사용 가능한 스킬까지 세면 대기 행동의 시간이 흐르지 않는다.
            .filter(|&ticks| ticks > 0);

        // 주기 스킬과 보스 패턴까지 세면 결정 시점이 그 주기마다 생기므로 학생 EX만 센다.
        let finished = state
            .pending_casts
            .iter()
            .filter(|cast| cast.frame > now)
            .filter(|cast| {
                self.lookup_skill(cast.action.skill)
                    .is_some_and(|skill| self.is_player_input(skill))
            })
            .map(|cast| cast.frame - now);

        ready.chain(finished).min().unwrap_or(u16::MAX)
    }

    /// The cost cap of this party, in fixed-point units.
    pub fn max_cost(&self) -> i32 {
        self.max_cost
    }

    pub fn is_time_over(&self, ticks: u16) -> bool {
        self.limit_ticks <= ticks
    }

    /// Current party cost recovery rate per second (10,000 = 1.0 cost/s), including active buffs.
    pub fn current_cost_per_second(&self, state: &State) -> u32 {
        self.cost_per_second_at(state, state.frames())
    }

    /// The party's recovery rate at `frame`, from the effects already applied that still run then.
    fn cost_per_second_at(&self, state: &State, frame: u16) -> u32 {
        self.students
            .iter()
            .map(|student| stats_at(state, student, frame).cost_recovery as u32)
            .sum()
    }

    /// Whether casting `skill` is a player input: a student's Ex skill, played from the hand.
    fn is_player_input(&self, skill: &dyn Skill) -> bool {
        skill.skill_type() == SkillType::Ex && skill.owner_uid() != self.boss.uid()
    }

    fn hand<'a>(&'a self, state: &'a State) -> impl Iterator<Item = &'a dyn Skill> + 'a {
        state.hand().filter_map(|uid| self.lookup_skill(uid))
    }

    /// `None` means the skill never becomes usable because the cost it lacks does not regenerate.
    fn ticks_until_ready(&self, state: &State, skill: &dyn Skill) -> Option<u16> {
        let owner = self.character_by_uid(skill.owner_uid())?;
        let data = state.search_uid(skill.owner_uid())?;
        let cooldown = *data.cooldowns().get(cooldown_slot(owner, skill)?)?;
        let input_wait = state.next_input_frame.saturating_sub(state.frames());
        let affordable = self.ticks_until_affordable(state, skill)?;

        Some(cooldown.max(input_wait).max(affordable))
    }

    /// Ticks until the cost allows `skill`, following the recovery rate and the caster's floor
    /// through the expiries already known.
    ///
    /// Effects applied later cannot be foreseen. A student's Ex finishing its cast is a decision point, so
    /// the wait stops there and asks again.
    fn ticks_until_affordable(&self, state: &State, skill: &dyn Skill) -> Option<u16> {
        let now = state.frames();
        let need = cost_units(skill.cost());

        let mut boundaries: Vec<u16> = cost_boundaries(state).collect();
        boundaries.sort_unstable();
        boundaries.dedup();

        let mut cost = state.cost();
        let mut from = now;

        for to in boundaries.into_iter().map(Some).chain([None]) {
            let rate = self.cost_per_second_at(state, from);
            let floor = cost_floor(state, skill.owner_uid(), from);
            let deficit = need.saturating_add(floor).saturating_sub(cost);

            if deficit <= 0 {
                return Some(from - now);
            }

            let reach = (rate > 0).then(|| (deficit as u32).div_ceil(rate));
            let ticks = |reach: u32| (u32::from(from - now) + reach).min(u16::MAX.into()) as u16;

            match (to, reach) {
                // 경계 프레임에는 이미 만료된 하한이 적용되므로 그 전에 닿아야 이 구간의 하한을 쓴다.
                (Some(to), Some(reach)) if u32::from(from) + reach < u32::from(to) => {
                    return Some(ticks(reach));
                }
                (Some(to), _) => {
                    cost = regenerated_cost(cost, to - from, rate, self.max_cost);
                    from = to;
                }
                (None, reach) => return reach.map(ticks),
            }
        }

        None
    }

    pub fn lookup_skill(&self, uid: SkillUid) -> Option<&dyn Skill> {
        self.skills.get(uid.skill_index()).map(|skill| &**skill)
    }

    fn character_by_uid(&self, uid: Uid) -> Option<&dyn Character> {
        if uid == self.boss.uid() {
            Some(&self.boss)
        } else {
            for student in &self.students {
                if uid == student.uid() {
                    return Some(student);
                }
            }
            None
        }
    }
}

const fn cost_units(cost: u8) -> i32 {
    cost as i32 * COST_UNIT
}

/// The lowest cost an Ex skill of `student` may leave behind at `frame`, in fixed point.
///
/// Every rule that lets the cost go below zero is resolved here, so the use check, the wait
/// until a skill is ready, and search bounds all agree. Overloads from different skills can
/// coexist under the overwrite rule, so the deepest one counts.
pub fn cost_floor(state: &State, student: Uid, frame: u16) -> i32 {
    let overload = state
        .search_uid(student)
        .into_iter()
        .flat_map(|data| data.remained_effects())
        .filter(|remained| remained.end_frame > frame)
        .filter_map(|remained| match remained.effect {
            Effect::Buff {
                ty: BuffKind::CostOverload,
                amount,
                ..
            } => Some(amount),
            _ => None,
        })
        .max()
        .unwrap_or(0);

    i32::try_from(overload)
        .unwrap_or(i32::MAX)
        .saturating_mul(COST_UNIT)
        .saturating_neg()
}

/// Frames after now at which an applied effect that changes the recovery rate or a cost floor
/// expires, unsorted.
fn cost_boundaries(state: &State) -> impl Iterator<Item = u16> + '_ {
    let now = state.frames();

    state
        .students()
        .iter()
        .flat_map(|data| data.remained_effects())
        .filter(|remained| {
            matches!(
                remained.effect,
                Effect::Buff {
                    ty: BuffKind::CostRecovery | BuffKind::CostOverload,
                    ..
                }
            )
        })
        .map(|remained| remained.end_frame)
        .filter(move |&frame| frame > now)
}

fn cooldown_slot(owner: &dyn Character, skill: &dyn Skill) -> Option<usize> {
    owner
        .skills()
        .iter()
        .position(|owned| owned.uid() == skill.uid())
}

fn play_from_hand(
    state: &mut State,
    skill: &dyn Skill,
    caster: &dyn Character,
    min_input_interval: u16,
) -> Result<(), Error> {
    if state.frames() < state.next_input_frame {
        return Err(Error::Rejected(Rejection::TooSoon));
    }
    state.next_input_frame = state.frames().saturating_add(min_input_interval);

    let slot = cooldown_slot(caster, skill).ok_or(Error::NotFound)?;
    let data = state.search_uid_mut(caster.uid()).ok_or(Error::NotFound)?;
    let cooldown = data.cooldowns_mut().get_mut(slot).ok_or(Error::NotFound)?;

    if *cooldown != 0 {
        return Err(Error::Rejected(Rejection::OnCooldown));
    }
    *cooldown = skill.cooldown();

    let remaining = state.cost - cost_units(skill.cost());
    if remaining < cost_floor(state, caster.uid(), state.frames()) {
        return Err(Error::Rejected(Rejection::NotEnoughCost));
    }
    state.cost = remaining;

    if state.cycle_skill(skill.uid()) {
        Ok(())
    } else {
        Err(Error::Rejected(Rejection::NotInHand))
    }
}

fn regenerated_cost(cost: i32, delta_ticks: u16, cost_per_second: u32, max_cost: i32) -> i32 {
    // COST_UNIT을 틱당 회복량의 분모에 맞췄으므로 틱당 cost_per_second 단위가 정확히 쌓인다.
    let gained = delta_ticks as i64 * cost_per_second as i64;
    (cost as i64 + gained).min(max_cost as i64) as i32
}

fn tick_down(data: &mut StateData, delta_ticks: u16, end_tick: u16) {
    for cooldown in data.cooldowns_mut() {
        *cooldown = cooldown.saturating_sub(delta_ticks);
    }

    // 효과 구간이 [적용, 적용 + 지속)이라 남은 틱이 delta와 같으면 이번에 끝난다.
    data.remained_effects_mut()
        .retain(|effect| effect.end_frame > end_tick);
}

fn coordinate_of(state: &State, uid: Uid) -> Position {
    state
        .search_uid(uid)
        .map(|data| data.coordinate())
        .unwrap_or_default()
}

fn resolve_targets(state: &State, skill: &dyn Skill) -> Vec<Uid> {
    let caster_id = skill.owner_uid();
    let caster_coord = coordinate_of(state, caster_id);

    let mut targets = Vec::new();

    for skill_effect in skill.skill_effects() {
        match skill_effect.targets {
            // 캐스터 자신이나 apply_effects 내부에서 해결되는 대상은 여기서 중복 추가하지 않는다.
            SkillEffectTarget::Oneself { .. }
            | SkillEffectTarget::Selected { .. }
            | SkillEffectTarget::AutoStudent { .. }
            | SkillEffectTarget::AllStudents { .. } => {}

            SkillEffectTarget::Student { count, .. } => {
                targets.extend(nearest_students(state, caster_id, caster_coord, count));
            }

            SkillEffectTarget::Boss { .. } => targets.push(state.boss().uid()),

            SkillEffectTarget::Land { kind, region } => {
                targets.extend(units_inside(state, caster_id, kind, region, caster_coord));
            }
        }
    }

    targets
}

fn nearest_students(state: &State, caster_id: Uid, caster_coord: Position, count: u8) -> Vec<Uid> {
    let mut students: Vec<(Position, Uid)> = state
        .students()
        .iter()
        .map(|student| (student.coordinate(), student.uid()))
        .filter(|student| student.1 != caster_id)
        .collect();

    // 유클리드 거리로 정렬
    students.sort_by(|lhs, rhs| {
        euclidean_distance(caster_coord, lhs.0).total_cmp(&euclidean_distance(caster_coord, rhs.0))
    });

    // 캐스터를 뺀 인원이 count보다 적을 수 있으므로 인덱싱 대신 take.
    students
        .iter()
        .take(count.into())
        .map(|student| student.1)
        .collect()
}

fn units_inside(
    state: &State,
    caster_id: Uid,
    kind: Effect,
    region: Region,
    caster_coord: Position,
) -> Vec<Uid> {
    // core의 apply_effects Land 분기와 같은 진영 판정이다.
    let to_allies = matches!(kind, Effect::Buff { .. } | Effect::Heal { .. });
    let on_boss_side = (caster_id == state.boss().uid()) == to_allies;

    std::iter::once(state.boss())
        .filter(|_| on_boss_side)
        .chain(state.students().iter().filter(|_| !on_boss_side))
        .filter(|unit| is_inside(unit.coordinate(), region, caster_coord))
        .map(|unit| unit.uid())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::{
        base::BaseStats,
        boss::{Boss, stats::BossStats},
        difficulty::Difficulty,
        effect::{BuffKind, Effect, EffectTiming},
        skill::{SkillEffect, SkillHeader, SkillTags, StandardSkill},
        student::{Student, spec::StudentSpec, stats::StudentStats},
        table::gear::GearKind,
        terrains::Terrain,
        types::{ArmorType, AttackType},
    };

    fn test_stats(atk: u32, cost_recovery: u16) -> BaseStats {
        BaseStats::builder()
            .hp(100_000)
            .atk(atk)
            .def(0)
            .healing(1_000)
            .accuracy(1_000)
            .evasion(100)
            .crit(0)
            .crit_res(0)
            .crit_dmg(20_000)
            .crit_dmg_res(5_000)
            .stability(1_000)
            .stability_rate(10_000)
            .normal_attack_range(650)
            .mag_count(5)
            .cost_recovery(cost_recovery)
            .attack_type(AttackType::Normal)
            .armor_type(ArmorType::Normal)
            .explosive_effectiveness(10_000)
            .piercing_effectiveness(10_000)
            .corrosive_effectiveness(10_000)
            .mystic_effectiveness(10_000)
            .sonic_effectiveness(10_000)
            .build()
    }

    fn dummy_student(id: u64, atk: u32, skills: Vec<Arc<dyn Skill>>) -> Student {
        let spec = StudentSpec::builder()
            .uid(Uid::new(id))
            .name(format!("Student{id}"))
            .level(90)
            .star(5)
            .skill_levels([5, 10, 10, 10])
            .weapon_level(0)
            .weapon_star(0)
            .bond_level(1)
            .alter_bond_levels(Vec::new())
            .gear_kinds([GearKind::Hat, GearKind::Hairpin, GearKind::Wristwatch])
            .gear_tiers([0, 0, 0])
            .gear_levels([0, 0, 0])
            .talent_levels([0, 0, 0])
            .unique_item_level(None)
            .build();

        Student {
            stats: StudentStats {
                student_stats: spec,
                base_stats: test_stats(atk, 700),
            },
            skills,
            extra: None,
            raises_max_cost: false,
        }
    }

    fn dummy_boss(hp: u64) -> Boss {
        let mut base = test_stats(1_000, 700);
        base.hp = hp;
        Boss {
            stats: BossStats::builder()
                .name("DummyBoss".to_string())
                .id(u32::MAX)
                .base_stats(base)
                .terrain(Terrain::Outdoor)
                .groggy_gauge(1_000_000)
                .groggy_duration(10)
                .difficulty(Difficulty::Normal)
                .phase_switching_hp([0, 0, 0])
                .build(),
            skills: Vec::new(),
            extra: None,
        }
    }

    #[test]
    fn standard_skill_select_student_passive_periodic_and_multihit_work_together() {
        let dealer_uid = Uid::new(1);
        let buffer_uid = Uid::new(2);

        // Skill 0: Buffer EX (SelectStudent, +50% EX skill dmg dealt for 300 ticks, cost 2)
        let buffer_ex: Arc<dyn Skill> = Arc::new(StandardSkill::new(
            SkillHeader::new(
                buffer_uid,
                0,
                "ExDmgBuff",
                0,
                SkillType::Ex,
                vec![SkillEffect::new(
                    (buffer_uid, 0),
                    EffectTiming::Persistent {
                        interval_frames: 0,
                        duration_frames: 300,
                    },
                    SkillEffectTarget::Selected {
                        kind: Effect::Buff {
                            ty: BuffKind::ExSkillDmgDealt,
                            scale: 5_000,
                            amount: 0,
                        },
                    },
                )],
                2,
                300,
                0,
            )
            .with_target_spec(TargetSpec::SelectStudent {
                include_self: false,
            })
            .with_tags(SkillTags::BUFF | SkillTags::SPECIAL_STUDENT_BUFF),
        ));

        // Skill 1: Buffer Passive Sub (+20% cost recovery for all students)
        let buffer_sub: Arc<dyn Skill> = Arc::new(StandardSkill::new(
            SkillHeader::new(
                buffer_uid,
                2,
                "CostRecoverySub",
                1,
                SkillType::Sub,
                vec![SkillEffect::new(
                    (buffer_uid, 2),
                    EffectTiming::Persistent {
                        interval_frames: 0,
                        duration_frames: u16::MAX,
                    },
                    SkillEffectTarget::AllStudents {
                        kind: Effect::Buff {
                            ty: BuffKind::CostRecovery,
                            scale: 2_000,
                            amount: 0,
                        },
                        include_self: true,
                    },
                )],
                0,
                u16::MAX,
                0,
            )
            .with_trigger(SkillTrigger::Passive)
            .with_tags(SkillTags::BUFF | SkillTags::SPECIAL_STUDENT_BUFF),
        ));

        // Skill 2: Dealer EX (Boss, 2-hit MultiHit at +10 and +20 frames, 100% each, cost 3)
        let dealer_ex: Arc<dyn Skill> = Arc::new(StandardSkill::new(
            SkillHeader::new(
                dealer_uid,
                0,
                "TwoHitEx",
                2,
                SkillType::Ex,
                vec![SkillEffect::new(
                    (dealer_uid, 0),
                    EffectTiming::MultiHit {
                        offsets: vec![10, 20],
                    },
                    SkillEffectTarget::Boss {
                        kind: Effect::Damage {
                            coef_num: 100,
                            coef_den: 100,
                        },
                    },
                )],
                3,
                0,
                0,
            )
            .with_target_spec(TargetSpec::Boss),
        ));

        // Skill 3: Dealer Periodic Basic (100% ATK at frame 50 and every 50 frames)
        let dealer_basic: Arc<dyn Skill> = Arc::new(StandardSkill::new(
            SkillHeader::new(
                dealer_uid,
                1,
                "PeriodicBasic",
                3,
                SkillType::Basic,
                vec![SkillEffect::new(
                    (dealer_uid, 1),
                    EffectTiming::Instant,
                    SkillEffectTarget::Boss {
                        kind: Effect::Damage {
                            coef_num: 100,
                            coef_den: 100,
                        },
                    },
                )],
                0,
                0,
                0,
            )
            .with_trigger(SkillTrigger::Periodic {
                initial_delay_frames: 50,
                interval_frames: 50,
            }),
        ));

        let mut students = vec![
            dummy_student(1, 10_000, vec![dealer_ex.clone(), dealer_basic.clone()]),
            dummy_student(2, 1_000, vec![buffer_ex.clone(), buffer_sub.clone()]),
        ];
        for id in 3..=6 {
            students.push(dummy_student(id, 1_000, Vec::new()));
        }

        let skills = vec![
            buffer_ex.clone(),
            buffer_sub.clone(),
            dealer_ex.clone(),
            dealer_basic.clone(),
        ];

        let sim = Simulator::new(Scenario {
            students,
            boss: dummy_boss(1_000_000),
            skills,
            limit_ticks: 600,
            initial_skill_queue: vec![buffer_ex.uid(), dealer_ex.uid()],
            min_input_interval: 0,
        });

        let mut state = sim.initial_state(DamageMode::Expected);

        // Passive Sub boosts 6 * 700 = 4200 cost_recovery by +20% -> 6 * 840 = 5040.
        assert_eq!(sim.current_cost_per_second(&state), 5_040);

        // Advance 300 ticks (10s):
        // - Cost gained = 300 * 5040 = 1_512_000 (5.04 cost, enough for cost 2 + cost 3).
        // - PeriodicBasic fires at frames 50, 100, 150, 200, 250, 300 => 6 * 10_000 = 60_000.
        state = sim.advance(&state, 300).unwrap();
        assert_eq!(state.boss().damage_taken(), 60_000);

        // SelectStudent { include_self: false } produces 5 branches for buffer_ex (all except self)
        // plus 1 branch for dealer_ex (TargetSpec::Boss) = 6 actions total.
        let legal = sim.legal_actions(&state);
        let buffer_actions: Vec<&ActionContext> = legal
            .iter()
            .filter(|a| a.skill == buffer_ex.uid())
            .collect();
        assert_eq!(buffer_actions.len(), 5);

        // Buff the dealer, then cast dealer's 2-hit EX.
        let buff_dealer = buffer_actions
            .into_iter()
            .find(|a| a.targets == vec![dealer_uid])
            .unwrap()
            .clone();
        state = sim.apply(state, &buff_dealer).unwrap();

        let cast_dealer_ex = sim
            .legal_actions(&state)
            .into_iter()
            .find(|a| a.skill == dealer_ex.uid())
            .unwrap();
        state = sim.apply(state, &cast_dealer_ex).unwrap();

        // Hits land at +10 (frame 310) and +20 (frame 320). Each hit = 10_000 * 1.5 (EX buff) = 15_000.
        state = sim.advance(&state, 10).unwrap();
        assert_eq!(state.boss().damage_taken(), 75_000);

        state = sim.advance(&state, 10).unwrap();
        assert_eq!(state.boss().damage_taken(), 90_000);
    }
}
