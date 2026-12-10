use std::hash::{Hash, Hasher};

use error::Error;

use crate::{
    actions::ActionContext,
    damage::Damage,
    effect::{Effect, EffectScope},
    extra::ExtraStateData,
    skill::SkillType,
    uid::{SkillUid, Uid},
    utils::Position,
};

/// A hit on the boss that has been cast but has not landed yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PendingHit {
    pub frame: u16,
    pub damage: Damage,
    pub key: HitKey,
}

/// Names a hit the same way in every run: the `hit`-th hit of the `cast`-th cast of `source`.
///
/// Counting casts per skill rather than in time order keeps the name stable when a tactic moves
/// or adds other skills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HitKey {
    pub source: SkillUid,
    pub cast: u16,
    pub hit: u16,
}

impl HitKey {
    /// Two independent uniformly random words for this hit under `seed`.
    pub fn draws(self, seed: u64) -> (u64, u64) {
        let mut h = splitmix64(seed);
        h = splitmix64(h ^ self.source.owner().value());
        h = splitmix64(h ^ self.source.skill_index() as u64);
        h = splitmix64(h ^ ((self.cast as u64) << 16 | self.hit as u64));

        // 한 단어를 쪼개 쓰면 비트 상관이 생길 수 있어 스트림 번호를 섞어 따로 뽑는다.
        (splitmix64(h ^ 1), splitmix64(h ^ 2))
    }
}

/// The SplitMix64 finalizer: a bijective mix whose output passes as uniform for any input.
const fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// How many times `source` has finished casting, and how many hits its latest cast scheduled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CastTally {
    pub source: SkillUid,
    pub casts: u16,
    pub hits: u16,
}

/// A skill that has been used but whose cast time has not passed yet.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PendingCast {
    pub frame: u16,
    pub action: ActionContext,
}
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CommonStateData {
    pub uid: Uid,

    pub cooldowns: Vec<u16>,
    pub remained_effects: Vec<RemainedEffects>,
    pub hp: u64,
    pub shield: u64,
    pub damage_taken: u64,
    pub damage_dealt: u64,

    pub coordinate: Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RemainedEffects {
    pub end_frame: u16,
    pub effect: Effect,
    pub source: u8,
    pub skill_type: SkillType,
    pub scope: EffectScope,
}

#[derive(Debug, Clone)]
pub struct StateData {
    pub(super) common: CommonStateData,
    extra: Option<Box<dyn ExtraStateData>>,
}

impl StateData {
    pub fn new(
        uid: Uid,
        hp: u64,
        skill_count: usize,
        extra: Option<Box<dyn ExtraStateData>>,
    ) -> Self {
        StateData {
            common: CommonStateData {
                uid,
                hp,
                shield: 0,
                damage_taken: 0,
                damage_dealt: 0,
                coordinate: Default::default(),
                cooldowns: vec![0; skill_count],
                remained_effects: Vec::new(),
            },
            extra,
        }
    }

    pub fn from_parts(
        uid: Uid,
        hp: u64,
        shield: u64,
        coordinate: Position,
        cooldowns: &[u16],
        remained_effects: Vec<RemainedEffects>,
        extra: Option<Box<dyn ExtraStateData>>,
    ) -> Self {
        StateData {
            common: CommonStateData {
                uid,
                coordinate,
                hp,
                shield,
                damage_taken: 0,
                damage_dealt: 0,
                cooldowns: cooldowns.to_vec(),
                remained_effects: remained_effects.clone(),
            },
            extra,
        }
    }

    pub const fn uid(&self) -> Uid {
        self.common.uid
    }

    pub const fn uid_mut(&mut self) -> &mut Uid {
        &mut self.common.uid
    }

    pub const fn coordinate(&self) -> Position {
        self.common.coordinate
    }

    pub const fn coordinate_mut(&mut self) -> &mut Position {
        &mut self.common.coordinate
    }

    pub fn cooldowns(&self) -> &[u16] {
        &self.common.cooldowns
    }

    pub fn cooldowns_mut(&mut self) -> &mut [u16] {
        &mut self.common.cooldowns
    }

    pub fn remained_effects(&self) -> &[RemainedEffects] {
        &self.common.remained_effects
    }

    pub fn remained_effects_mut(&mut self) -> &mut Vec<RemainedEffects> {
        &mut self.common.remained_effects
    }

    /// Applies a timed status effect following the overwrite rule:
    /// two effects overwrite when they have the same skill slot (`skill_type`), application scope
    /// (`scope`), and stat/CC effect kind — or when re-applied from the same `source` skill on
    /// the same effect kind.
    pub fn apply_effect(&mut self, incoming: RemainedEffects) {
        self.common.remained_effects.retain(|existing| {
            if !existing.effect.same_stack_slot(&incoming.effect) {
                return true;
            }

            if existing.source == incoming.source {
                return false;
            }

            if incoming.scope == EffectScope::Unique || existing.scope == EffectScope::Unique {
                return true;
            }

            !(existing.skill_type == incoming.skill_type && existing.scope == incoming.scope)
        });

        self.common.remained_effects.push(incoming);
    }

    pub const fn hp(&self) -> u64 {
        self.common.hp
    }

    pub const fn hp_mut(&mut self) -> &mut u64 {
        &mut self.common.hp
    }

    pub const fn damage_taken(&self) -> u64 {
        self.common.damage_taken
    }

    pub const fn damage_taken_mut(&mut self) -> &mut u64 {
        &mut self.common.damage_taken
    }

    pub const fn damage_dealt(&self) -> u64 {
        self.common.damage_dealt
    }

    pub const fn damage_dealt_mut(&mut self) -> &mut u64 {
        &mut self.common.damage_dealt
    }

    pub fn extra(&self) -> Option<&dyn ExtraStateData> {
        self.extra.as_deref()
    }

    pub fn extra_mut(&mut self) -> Option<&mut dyn ExtraStateData> {
        self.extra.as_deref_mut()
    }

    pub fn try_extra_as<T: ExtraStateData>(&self) -> Result<&T, Error> {
        self.extra().ok_or(Error::Empty)?.downcast_as::<T>()
    }

    pub fn try_extra_as_mut<T: ExtraStateData>(&mut self) -> Result<&mut T, Error> {
        self.extra_mut().ok_or(Error::Empty)?.downcast_as_mut::<T>()
    }

    pub fn extra_as<T: ExtraStateData>(&self) -> &T {
        self.try_extra_as().unwrap_or_else(|err| {
            panic!(
                "{:?} has no {} in extra: {err:?}",
                self.uid(),
                std::any::type_name::<T>()
            )
        })
    }

    pub fn extra_as_mut<T: ExtraStateData>(&mut self) -> &mut T {
        let uid = self.uid();
        self.try_extra_as_mut().unwrap_or_else(|err| {
            panic!(
                "{:?} has no {} in extra: {err:?}",
                uid,
                std::any::type_name::<T>()
            )
        })
    }
}

impl PartialEq for StateData {
    fn eq(&self, other: &Self) -> bool {
        self.common == other.common && self.extra == other.extra
    }
}

impl Eq for StateData {}

impl Hash for StateData {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.common.hash(state);
        self.extra.hash(state);
    }
}
