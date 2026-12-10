use crate::base::BaseStats;
use crate::character::Character;
use crate::damage::{Damage, DamageMode};
use crate::effect::{Effect, EffectScope, EffectTiming};
use crate::state::{PendingHit, RemainedEffects, State};
use crate::terrains::Terrain;
use crate::uid::{SkillUid, Uid};
use crate::utils::{Position, euclidean_distance, is_inside};
use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use std::hash::Hash;
use std::ops::{BitOr, BitOrAssign};

/// Classification attributes attached to a skill (not to individual [`Effect`]s).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillTag {
    Buff,
    Debuff,
    Cc,
    SpecialEffect,
    Heal,
    Cleanse,
    Move,
    Summon,
    ExIgnoreCover,
    ExArea,
    SpecialStudentBuff,
    KnockbackOrPull,
}

impl SkillTag {
    pub const fn bit(self) -> u16 {
        1u16 << (self as u8)
    }
}

/// Bitmask of [`SkillTag`] attributes carried on [`SkillHeader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SkillTags(u16);

impl SkillTags {
    pub const NONE: Self = Self(0);
    pub const BUFF: Self = Self(SkillTag::Buff.bit());
    pub const DEBUFF: Self = Self(SkillTag::Debuff.bit());
    pub const CC: Self = Self(SkillTag::Cc.bit());
    pub const SPECIAL_EFFECT: Self = Self(SkillTag::SpecialEffect.bit());
    pub const HEAL: Self = Self(SkillTag::Heal.bit());
    pub const CLEANSE: Self = Self(SkillTag::Cleanse.bit());
    pub const MOVE: Self = Self(SkillTag::Move.bit());
    pub const SUMMON: Self = Self(SkillTag::Summon.bit());
    pub const EX_IGNORE_COVER: Self = Self(SkillTag::ExIgnoreCover.bit());
    pub const EX_AREA: Self = Self(SkillTag::ExArea.bit());
    pub const SPECIAL_STUDENT_BUFF: Self = Self(SkillTag::SpecialStudentBuff.bit());
    pub const KNOCKBACK_OR_PULL: Self = Self(SkillTag::KnockbackOrPull.bit());

    pub const fn from_bits(bits: u16) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub fn from_tags(tags: &[SkillTag]) -> Self {
        let mut mask = 0u16;
        for &tag in tags {
            mask |= tag.bit();
        }
        Self(mask)
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for SkillTags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for SkillTags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl From<SkillTag> for SkillTags {
    fn from(tag: SkillTag) -> Self {
        Self(tag.bit())
    }
}

impl Serialize for SkillTags {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        const ALL: [SkillTag; 12] = [
            SkillTag::Buff,
            SkillTag::Debuff,
            SkillTag::Cc,
            SkillTag::SpecialEffect,
            SkillTag::Heal,
            SkillTag::Cleanse,
            SkillTag::Move,
            SkillTag::Summon,
            SkillTag::ExIgnoreCover,
            SkillTag::ExArea,
            SkillTag::SpecialStudentBuff,
            SkillTag::KnockbackOrPull,
        ];
        let list: Vec<SkillTag> = ALL
            .into_iter()
            .filter(|&tag| self.contains(tag.into()))
            .collect();
        list.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SkillTags {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let tags = Vec::<SkillTag>::deserialize(deserializer)?;
        Ok(Self::from_tags(&tags))
    }
}

/// How a skill is activated during battle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkillTrigger {
    /// Player-cast (EX) or manually invoked.
    #[default]
    Manual,
    /// Fires automatically at `initial_delay_frames` and then every `interval_frames` ticks.
    Periodic {
        initial_delay_frames: u16,
        interval_frames: u16,
    },
    /// Applied once at fight start and held for the duration of the fight.
    Passive,
    /// Activated by a battle event.
    Event(TriggerEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum TriggerEvent {
    /// Every `count` normal attacks by the skill's owner.
    EveryNormalAttacks { count: u8 },
    /// When the skill's owner reloads.
    OnReload,
    /// When the skill's owner casts their EX skill.
    OnOwnerExCast,
    /// When any student casts an EX skill.
    OnStudentExCast,
    /// When the owner's HP drops below `hp_percent` (0..=100), up to `max_uses` times.
    OnHpBelow { hp_percent: u8, max_uses: u8 },
    /// Triggered programmatically by another skill (e.g. Kei's BasicSkill on amplifier end).
    Custom,
}

/// Skill-level target selection rule used when generating legal actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TargetSpec {
    /// Targets are resolved automatically from the skill's effects (1 action branch).
    #[default]
    Auto,
    /// Targets the boss directly (1 action branch).
    Boss,
    /// Player chooses one student (1 action branch per eligible student).
    SelectStudent { include_self: bool },
}

/// Automatic student selection criterion for [`SkillEffectTarget::AutoStudent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudentCriterion {
    #[default]
    Nearest,
    HighestAtk,
    LowestHpRatio,
}

#[derive(Debug)]
pub struct SkillHeader {
    pub owner: Uid,
    pub owner_offset: usize,
    pub name: String,
    pub skill_offset: usize,
    pub skill_type: SkillType,
    pub trigger: SkillTrigger,
    pub target_spec: TargetSpec,
    pub tags: SkillTags,
    pub effects: Vec<SkillEffect>,
    pub cost: u8,
    pub duration: u16, // 효과 지속 시간. 재사용하면 갱신된다.
    pub frames: u16,   // 발동후 시전까지 시간
}

impl SkillHeader {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        owner: Uid,
        owner_offset: usize,
        name: &str,
        skill_offset: usize,
        skill_type: SkillType,
        effects: Vec<SkillEffect>,
        cost: u8,
        duration: u16,
        frames: u16,
    ) -> Self {
        let trigger = match skill_type {
            SkillType::Passive => SkillTrigger::Passive,
            _ => SkillTrigger::Manual,
        };

        Self {
            owner,
            owner_offset,
            name: name.to_string(),
            skill_offset,
            skill_type,
            trigger,
            target_spec: TargetSpec::Auto,
            tags: SkillTags::NONE,
            effects,
            cost,
            duration,
            frames,
        }
    }

    pub fn with_trigger(mut self, trigger: SkillTrigger) -> Self {
        self.trigger = trigger;
        self
    }

    pub fn with_target_spec(mut self, target_spec: TargetSpec) -> Self {
        self.target_spec = target_spec;
        self
    }

    pub fn with_tags(mut self, tags: SkillTags) -> Self {
        self.tags = tags;
        self
    }
}

/// Read-only battle context passed into [`Skill::apply`], avoiding any dependency on `simulator`.
pub struct ApplyContext<'a> {
    pub caster: &'a dyn Character,
    pub targets: &'a [&'a dyn Character],
    pub boss: &'a dyn Character,
    pub students: &'a [&'a dyn Character],
    pub damage_mode: DamageMode,
    pub terrain: Terrain,
}

impl<'a> ApplyContext<'a> {
    pub fn character(&self, uid: Uid) -> Option<&'a dyn Character> {
        if uid == self.boss.uid() {
            return Some(self.boss);
        }
        self.students
            .iter()
            .copied()
            .find(|student| student.uid() == uid)
    }
}

pub trait Skill: SkillMeta + Debug + Send + Sync {
    fn apply(&self, state: State, ctx: &ApplyContext<'_>) -> State;
}

pub trait SkillMeta {
    fn header(&self) -> &SkillHeader;

    fn name(&self) -> &str {
        &self.header().name
    }
    fn uid(&self) -> SkillUid {
        SkillUid::new(self.owner_uid(), self.skill_offset())
    }
    fn owner_uid(&self) -> Uid {
        self.header().owner
    }
    fn cost(&self) -> u8 {
        self.header().cost
    }
    fn duration(&self) -> u16 {
        self.header().duration
    }
    fn frames(&self) -> u16 {
        self.header().frames
    }
    /// Ticks before the same skill can be used again: its cast time.
    ///
    /// `duration` plays no part here. It is how long the effect lasts, and using the skill again
    /// refreshes it.
    fn cooldown(&self) -> u16 {
        self.frames()
    }
    fn skill_offset(&self) -> usize {
        self.header().skill_offset
    }
    fn skill_type(&self) -> SkillType {
        self.header().skill_type
    }
    fn trigger(&self) -> SkillTrigger {
        self.header().trigger
    }
    fn target_spec(&self) -> TargetSpec {
        self.header().target_spec
    }
    fn tags(&self) -> SkillTags {
        self.header().tags
    }
    fn skill_effects(&self) -> &[SkillEffect] {
        &self.header().effects
    }
}

/// A data-driven skill whose runtime behavior is fully described by its [`SkillHeader`].
#[derive(Debug)]
pub struct StandardSkill {
    header: SkillHeader,
}

impl StandardSkill {
    pub fn new(header: SkillHeader) -> Self {
        Self { header }
    }
}

impl SkillMeta for StandardSkill {
    fn header(&self) -> &SkillHeader {
        &self.header
    }
}

impl Skill for StandardSkill {
    fn apply(&self, mut state: State, ctx: &ApplyContext<'_>) -> State {
        apply_effects(self, &mut state, ctx);
        state
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkillEffectTarget {
    Boss {
        kind: Effect,
    },
    /// Applies to the target(s) explicitly selected in `ActionContext::targets`.
    Selected {
        kind: Effect,
    },
    /// Applies to the `count` nearest students (excluding caster).
    Student {
        kind: Effect,
        count: u8,
    },
    /// Applies to `count` students chosen automatically by `criterion`.
    AutoStudent {
        kind: Effect,
        count: u8,
        criterion: StudentCriterion,
        include_self: bool,
    },
    /// Applies to all students in the party.
    AllStudents {
        kind: Effect,
        include_self: bool,
    },
    Land {
        kind: Effect,
        region: Region,
    },
    Oneself {
        kind: Effect,
    },
}

impl SkillEffectTarget {
    pub const fn effect(&self) -> Effect {
        match *self {
            SkillEffectTarget::Boss { kind }
            | SkillEffectTarget::Selected { kind }
            | SkillEffectTarget::Student { kind, .. }
            | SkillEffectTarget::AutoStudent { kind, .. }
            | SkillEffectTarget::AllStudents { kind, .. }
            | SkillEffectTarget::Land { kind, .. }
            | SkillEffectTarget::Oneself { kind } => kind,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SkillEffect {
    pub id: (Uid, usize),
    pub timing: EffectTiming,
    pub scope: EffectScope,
    pub targets: SkillEffectTarget,
}

impl SkillEffect {
    pub fn new(id: (Uid, usize), timing: EffectTiming, targets: SkillEffectTarget) -> Self {
        let scope = default_scope_for_target(&targets);
        Self {
            id,
            timing,
            scope,
            targets,
        }
    }

    pub fn with_scope(mut self, scope: EffectScope) -> Self {
        self.scope = scope;
        self
    }
}

const fn default_scope_for_target(target: &SkillEffectTarget) -> EffectScope {
    match target {
        SkillEffectTarget::Oneself { .. } => EffectScope::SelfOnly,
        SkillEffectTarget::Boss { .. }
        | SkillEffectTarget::Selected { .. }
        | SkillEffectTarget::Student { .. }
        | SkillEffectTarget::AutoStudent { .. }
        | SkillEffectTarget::Land { .. } => EffectScope::Targeted,
        SkillEffectTarget::AllStudents { .. } => EffectScope::All,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkillType {
    Ex,
    Basic,
    Enhanced,
    Sub,
    // 데미지는 공격 시간 직후 피탄될 때 들어가지만 피탄까지의 시간은 무시한다.
    // 공격 속도 변화는 다음 탄창부터 적용한다.
    NormalAttack,
    /// A boss passive, applied at the start of a fight and held for its duration.
    Passive,
}

/// Numeric parameters of a skill.
///
/// All three have defaults because `#[skill]` only sees the name of the params type, never its
/// fields, and so cannot tell whether a given value exists.
pub trait SkillParams {
    fn cost(&self) -> u8 {
        0
    }
    fn duration(&self) -> u16 {
        0
    }
    fn frames(&self) -> u16 {
        0
    }
}

/// For skills that carry no numbers.
impl SkillParams for () {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "lowercase")]
pub enum Region {
    Polygon {
        /// Always four entries; `count` says how many are real and the rest are ignored.
        vertex: [Position; 4],
        count: u8,
    },
    Arc {
        radius: u16,
        start_angle_degree: u16,
        end_angle_degree: u16,
    },
}

/// Computes `character`'s effective stats at `state.frames()` with all unexpired buffs/debuffs.
pub fn current_stats(state: &State, character: &dyn Character) -> BaseStats {
    stats_at(state, character, state.frames())
}

/// `character`'s stats at `frame` with the effects already applied that are still running then.
///
/// Looking ahead only drops effects that will have expired. Effects applied after `state` are
/// not known here.
pub fn stats_at(state: &State, character: &dyn Character, frame: u16) -> BaseStats {
    let effects = state
        .search_uid(character.uid())
        .map(|data| data.remained_effects())
        .unwrap_or_default();

    // 시전 완료는 tick_down 전에 처리되므로 이미 끝난 효과가 목록에 남아 있을 수 있다.
    character.stats().with_effects(
        effects
            .iter()
            .filter(|remained| remained.end_frame > frame)
            .map(|remained| remained.effect),
    )
}

/// Shared executor for declarative [`SkillEffect`] entries on a skill.
///
/// [`StandardSkill::apply`] delegates directly to this function; custom [`Skill`] implementations
/// may also call it and append their custom state transitions afterward.
pub fn apply_effects(skill: &dyn SkillMeta, state: &mut State, ctx: &ApplyContext<'_>) {
    let now = state.frames();
    let caster_uid = ctx.caster.uid();
    let caster_coord = state
        .search_uid(caster_uid)
        .map(|data| data.coordinate())
        .unwrap_or_default();
    let boss_uid = ctx.boss.uid();
    let boss_coord = state.boss().coordinate();
    let source = skill.skill_offset() as u8;

    for skill_effect in skill.skill_effects() {
        let effect = skill_effect.targets.effect();

        match effect {
            Effect::Damage { coef_num, coef_den } => {
                // 보스 분포만 추적한다. 학생 체력은 회복 상한과 사망 때문에 단순 합성곱이 아니다.
                if caster_uid == boss_uid || coef_den == 0 {
                    continue;
                }

                let hits_boss = match skill_effect.targets {
                    SkillEffectTarget::Boss { .. } => true,
                    SkillEffectTarget::Selected { .. } => {
                        ctx.targets.iter().any(|t| t.uid() == boss_uid)
                    }
                    SkillEffectTarget::Land { region, .. } => {
                        is_inside(boss_coord, region, caster_coord)
                    }
                    _ => false,
                };
                if !hits_boss {
                    continue;
                }

                // 틱뎀도 타격마다 다시 계산하지 않고 시전 완료 시점의 스탯으로 고정한다.
                let caster_stats = current_stats(state, ctx.caster);
                let boss_stats = current_stats(state, ctx.boss);
                let damage = Damage::skill_damage(
                    &caster_stats,
                    &boss_stats,
                    skill.skill_type(),
                    coef_num as u64,
                    coef_den as u64,
                );
                let damage = ctx.damage_mode.resolve(damage);

                for frame in skill_effect.timing.hit_frames(now) {
                    state.schedule_hit(PendingHit {
                        frame,
                        damage,
                        source: skill.uid(),
                    });
                }
            }

            Effect::Buff { .. } | Effect::Debuff { .. } | Effect::CC { .. } => {
                let duration = match skill_effect.timing.duration_frames() {
                    0 if skill.trigger() == SkillTrigger::Passive && skill.duration() == 0 => {
                        u16::MAX
                    }
                    0 => skill.duration(),
                    d => d,
                };
                let end_frame = if duration == u16::MAX {
                    u16::MAX
                } else {
                    now.saturating_add(duration)
                };

                let target_uids =
                    resolve_effect_targets(state, ctx, caster_coord, &skill_effect.targets);
                for uid in target_uids {
                    if let Some(target_state) = state.search_uid_mut(uid) {
                        target_state.apply_effect(RemainedEffects {
                            end_frame,
                            effect,
                            source,
                            skill_type: skill.skill_type(),
                            scope: skill_effect.scope,
                        });
                    }
                }
            }

            Effect::Heal { coef_num, coef_den } => {
                if coef_den == 0 {
                    continue;
                }
                let caster_stats = current_stats(state, ctx.caster);
                let target_uids =
                    resolve_effect_targets(state, ctx, caster_coord, &skill_effect.targets);

                for uid in target_uids {
                    let Some(target_char) = ctx.character(uid) else {
                        continue;
                    };
                    let max_hp = target_char.stats().hp;
                    let target_stats = current_stats(state, target_char);
                    let heal = (caster_stats.healing as u128
                        * caster_stats.healing_boost as u128
                        / 10_000
                        * target_stats.recovery_boost as u128
                        / 10_000
                        * coef_num as u128
                        / coef_den as u128) as u64;

                    if let Some(target_state) = state.search_uid_mut(uid) {
                        let hp = target_state.hp_mut();
                        *hp = hp.saturating_add(heal).min(max_hp);
                    }
                }
            }

            Effect::Move | Effect::Other(_) => {}
        }
    }
}

fn resolve_effect_targets(
    state: &State,
    ctx: &ApplyContext<'_>,
    caster_coord: Position,
    target: &SkillEffectTarget,
) -> Vec<Uid> {
    let caster_uid = ctx.caster.uid();
    match *target {
        SkillEffectTarget::Boss { .. } => vec![ctx.boss.uid()],
        SkillEffectTarget::Oneself { .. } => vec![caster_uid],
        SkillEffectTarget::Selected { .. } => {
            let mut unique = Vec::new();
            for t in ctx.targets {
                if !unique.contains(&t.uid()) {
                    unique.push(t.uid());
                }
            }
            unique
        }
        SkillEffectTarget::Student { count, .. } => {
            nearest_student_uids(state, caster_uid, caster_coord, count, false)
        }
        SkillEffectTarget::AutoStudent {
            count,
            criterion,
            include_self,
            ..
        } => match criterion {
            StudentCriterion::Nearest => {
                nearest_student_uids(state, caster_uid, caster_coord, count, include_self)
            }
            StudentCriterion::HighestAtk => {
                let mut candidates: Vec<(u32, Uid)> = ctx
                    .students
                    .iter()
                    .copied()
                    .filter(|s| include_self || s.uid() != caster_uid)
                    .map(|s| (current_stats(state, s).atk, s.uid()))
                    .collect();
                candidates.sort_by(|lhs, rhs| rhs.0.cmp(&lhs.0));
                candidates
                    .into_iter()
                    .take(count.into())
                    .map(|(_, uid)| uid)
                    .collect()
            }
            StudentCriterion::LowestHpRatio => {
                let mut candidates: Vec<(f64, Uid)> = ctx
                    .students
                    .iter()
                    .copied()
                    .filter(|s| include_self || s.uid() != caster_uid)
                    .filter_map(|s| {
                        let hp = state.search_uid(s.uid())?.hp();
                        let max_hp = s.stats().hp.max(1);
                        Some((hp as f64 / max_hp as f64, s.uid()))
                    })
                    .collect();
                candidates.sort_by(|lhs, rhs| lhs.0.total_cmp(&rhs.0));
                candidates
                    .into_iter()
                    .take(count.into())
                    .map(|(_, uid)| uid)
                    .collect()
            }
        },
        SkillEffectTarget::AllStudents { include_self, .. } => state
            .students()
            .iter()
            .map(|s| s.uid())
            .filter(|&uid| include_self || uid != caster_uid)
            .collect(),
        SkillEffectTarget::Land { kind, region } => {
            // Other와 Move는 의미를 일반화할 수 없어 상대 진영 대상으로 둔다.
            let to_allies = matches!(kind, Effect::Buff { .. } | Effect::Heal { .. });
            let on_boss_side = (caster_uid == ctx.boss.uid()) == to_allies;

            std::iter::once(state.boss())
                .filter(|_| on_boss_side)
                .chain(state.students().iter().filter(|_| !on_boss_side))
                .filter(|unit| is_inside(unit.coordinate(), region, caster_coord))
                .map(|unit| unit.uid())
                .collect()
        }
    }
}

fn nearest_student_uids(
    state: &State,
    caster_uid: Uid,
    caster_coord: Position,
    count: u8,
    include_self: bool,
) -> Vec<Uid> {
    let mut students: Vec<(Position, Uid)> = state
        .students()
        .iter()
        .map(|student| (student.coordinate(), student.uid()))
        .filter(|student| include_self || student.1 != caster_uid)
        .collect();

    students.sort_by(|lhs, rhs| {
        euclidean_distance(caster_coord, lhs.0).total_cmp(&euclidean_distance(caster_coord, rhs.0))
    });

    students
        .into_iter()
        .take(count.into())
        .map(|(_, uid)| uid)
        .collect()
}

/// Declares a custom skill struct implementing [`SkillMeta`] and [`Skill`].
///
/// Useful for skills with bespoke state transitions (amplifiers, HP-scaling multipliers, card
/// manipulation, boss gimmicks). Standard data-driven skills should use [`StandardSkill`] instead.
#[macro_export]
macro_rules! define_skill {
    (
        $vis:vis struct $name:ident $(params: $params:ty)? {
            $($apply:tt)*
        }
    ) => {
        #[derive(Debug)]
        $vis struct $name {
            header: $crate::skill::SkillHeader,
            $(params: $params,)?
        }

        impl $name {
            pub fn new(header: $crate::skill::SkillHeader $(, params: $params)?) -> Self {
                Self {
                    header,
                    $(params: { let _p: $params = params; _p },)?
                }
            }
        }

        impl $crate::skill::SkillMeta for $name {
            fn header(&self) -> &$crate::skill::SkillHeader {
                &self.header
            }
        }

        impl $crate::skill::Skill for $name {
            $($apply)*
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effect::BuffKind;
    use crate::state::StateData;

    #[test]
    fn skill_tags_bitmask_and_serde_roundtrip() {
        let tags = SkillTags::BUFF | SkillTags::EX_AREA | SkillTags::SPECIAL_STUDENT_BUFF;
        assert!(tags.contains(SkillTags::BUFF));
        assert!(tags.contains(SkillTags::EX_AREA));
        assert!(tags.contains(SkillTags::SPECIAL_STUDENT_BUFF));
        assert!(!tags.contains(SkillTags::HEAL));

        let json = serde_json::to_string(&tags).unwrap();
        let parsed: SkillTags = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, tags);
    }

    #[test]
    fn overwrite_matches_skill_slot_scope_and_effect() {
        let mut unit = StateData::new(Uid::new(1), 10_000, 3, None);

        // Standard targeted EX ATK buffs (e.g. Camp Hare / Kotama + Himari) -> overwrite.
        unit.apply_effect(RemainedEffects {
            end_frame: 300,
            effect: Effect::Buff {
                ty: BuffKind::Atk,
                scale: 5_000,
                amount: 0,
            },
            source: 0,
            skill_type: SkillType::Ex,
            scope: EffectScope::Targeted,
        });
        unit.apply_effect(RemainedEffects {
            end_frame: 400,
            effect: Effect::Buff {
                ty: BuffKind::Atk,
                scale: 10_500,
                amount: 0,
            },
            source: 1,
            skill_type: SkillType::Ex,
            scope: EffectScope::Targeted,
        });
        assert_eq!(unit.remained_effects().len(), 1);
        assert_eq!(unit.remained_effects()[0].end_frame, 400);

        // Aura (e.g. S.Hoshino/Kei EX) and different skill slot (Sub) stack with (Ex, Targeted).
        unit.apply_effect(RemainedEffects {
            end_frame: 750,
            effect: Effect::Buff {
                ty: BuffKind::Atk,
                scale: 3_850,
                amount: 0,
            },
            source: 2,
            skill_type: SkillType::Ex,
            scope: EffectScope::Aura,
        });
        unit.apply_effect(RemainedEffects {
            end_frame: u16::MAX,
            effect: Effect::Buff {
                ty: BuffKind::Atk,
                scale: 1_730,
                amount: 0,
            },
            source: 3,
            skill_type: SkillType::Sub,
            scope: EffectScope::All,
        });
        assert_eq!(unit.remained_effects().len(), 3);

        // Two party-wide Sub CostRecovery buffs (e.g. Himari + Kisaki Sub) -> overwrite.
        unit.apply_effect(RemainedEffects {
            end_frame: u16::MAX,
            effect: Effect::Buff {
                ty: BuffKind::CostRecovery,
                scale: 2_020,
                amount: 0,
            },
            source: 4,
            skill_type: SkillType::Sub,
            scope: EffectScope::All,
        });
        unit.apply_effect(RemainedEffects {
            end_frame: u16::MAX,
            effect: Effect::Buff {
                ty: BuffKind::CostRecovery,
                scale: 2_020,
                amount: 0,
            },
            source: 5,
            skill_type: SkillType::Sub,
            scope: EffectScope::All,
        });
        assert_eq!(unit.remained_effects().len(), 4);
    }

    #[test]
    fn effect_timing_computes_delayed_and_multi_hit_frames() {
        assert_eq!(EffectTiming::Instant.hit_frames(100), vec![100]);
        assert_eq!(
            EffectTiming::Delayed { offset_frames: 45 }.hit_frames(100),
            vec![145]
        );
        assert_eq!(
            EffectTiming::MultiHit {
                offsets: vec![10, 25, 40],
            }
            .hit_frames(100),
            vec![110, 125, 140]
        );
        assert_eq!(
            EffectTiming::Persistent {
                interval_frames: 30,
                duration_frames: 90,
            }
            .hit_frames(100),
            vec![100, 130, 160]
        );
    }
}
