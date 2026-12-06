pub fn apply_def(damage: u64, def: u32, def_piercing: u16) -> u64 {
    let eff_def = (def as u64).saturating_sub(def_piercing as u64);
    ((damage as u128 * 1666) / (eff_def + 1666) as u128) as u64
}

pub fn crit_rate(crit: u16, crit_res: i32) -> f64 {
    let delta = (crit as i32 - crit_res).max(0) as f64;
    delta / (delta + 666.666)
}

pub fn crit_rate_fraction(crit: u16, crit_res: i32) -> (u32, u32) {
    let delta = (crit as i32 - crit_res).max(0) as u32;
    (delta, delta + 666)
}

pub fn crit_damage_coefficient(crit_dmg: u32, crit_dmg_res: u32) -> f64 {
    crit_dmg.saturating_sub(crit_dmg_res).max(10000) as f64 / 10000.0
}

pub fn stability_coefficient(stability: u16, stability_rate: u16) -> f64 {
    // 안정 수치가 커도 최소 데미지가 최대 데미지를 넘으면 Uniform이 깨지므로 1로 제한.
    ((stability as f64 / (stability as f64 + 1000.0)) + (stability_rate as f64 / 10000.0)).min(1.0)
}

pub fn delta_cc_time(default_prob: f64, cc_power: u16, cc_res: u16) -> f64 {
    let effective = (cc_power as u32 + 100).saturating_sub(cc_res as u32);
    default_prob * effective as f64 / 100.0
}
