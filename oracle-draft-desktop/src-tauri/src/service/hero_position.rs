use crate::service::player::OneHeroInPool;
use std::collections::HashMap;

/// Each older week retains this fraction of the preceding week's influence.
/// With a long history, the newest week contributes about 85% of the result.
const WEEKLY_DECAY: f64 = 0.15;
const POSITION_COUNT: usize = 5;
const POSITION_FIT_FLOOR: f64 = 0.01;
pub(crate) const UNKNOWN_POSITION_PROFILE: [f64; POSITION_COUNT] = [0.2; POSITION_COUNT];
pub(crate) const UNKNOWN_LOG_POSITION_FITS: [f64; POSITION_COUNT] = [0.0; POSITION_COUNT];

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineupPositionAssignment {
    /// Assigned hero ID for each Dota role (`[pos1, pos2, pos3, pos4, pos5]`).
    pub positions: [Option<i32>; POSITION_COUNT],
    /// Best geometric-mean relative position fit score for this lineup.
    pub score: f64,
}

pub(crate) fn position_probabilities_from_weeks(
    position_in_weeks: &[[i32; 6]],
) -> Option<[f64; POSITION_COUNT]> {
    if position_in_weeks.is_empty() {
        return None;
    }

    let mut weighted_probabilities = [0.0; POSITION_COUNT];
    let mut weight_sum = 0.0;

    for (week_index, counts) in position_in_weeks.iter().enumerate() {
        if counts.iter().any(|count| *count < 0) {
            return None;
        }

        let classified_matches: i64 = counts[1..].iter().map(|count| i64::from(*count)).sum();
        if classified_matches == 0 {
            continue;
        }
        if i64::from(counts[0]) < classified_matches {
            return None;
        }

        let week_weight = WEEKLY_DECAY.powi(week_index as i32);
        let classified_matches = classified_matches as f64;

        for position_index in 0..POSITION_COUNT {
            let week_probability = counts[position_index + 1] as f64 / classified_matches;
            weighted_probabilities[position_index] += week_probability * week_weight;
        }
        weight_sum += week_weight;
    }

    if !weight_sum.is_finite() || weight_sum <= 0.0 {
        return None;
    }

    for probability in &mut weighted_probabilities {
        *probability /= weight_sum;
    }

    Some(weighted_probabilities)
}

/// Estimates a player's `[pos1..=pos5]` tendency from their hero pool, giving
/// recently played heroes higher influence relative to their latest match.
pub(crate) fn infer_player_position_probabilities(
    hero_pool: &[OneHeroInPool],
    hero_positions: &HashMap<i32, [f64; POSITION_COUNT]>,
) -> Option<[f64; POSITION_COUNT]> {
    const PLAYER_RECENCY_HALF_LIFE_DAYS: f64 = 180.0;
    const PLAYER_RECENCY_FLOOR: f64 = 0.15;
    const SECONDS_PER_DAY: f64 = 86_400.0;

    let latest_played = hero_pool
        .iter()
        .filter(|hero| hero.games > 0 && hero.last_played > 0)
        .map(|hero| hero.last_played)
        .max();

    let mut weighted_probabilities = [0.0; POSITION_COUNT];
    let mut weight_sum = 0.0;

    for hero in hero_pool {
        if hero.games <= 0 {
            continue;
        }
        let Some(profile) = hero_positions.get(&hero.hero_id) else {
            continue;
        };

        let recency_weight = match latest_played {
            Some(latest) if hero.last_played > 0 => {
                let days_old = (latest - hero.last_played).max(0) as f64 / SECONDS_PER_DAY;
                0.5_f64
                    .powf(days_old / PLAYER_RECENCY_HALF_LIFE_DAYS)
                    .max(PLAYER_RECENCY_FLOOR)
            }
            Some(_) => PLAYER_RECENCY_FLOOR,
            None => 1.0,
        };
        let weight = f64::from(hero.games) * recency_weight;
        for (slot, &probability) in weighted_probabilities.iter_mut().zip(profile.iter()) {
            *slot += weight * probability;
        }
        weight_sum += weight;
    }

    if !weight_sum.is_finite() || weight_sum <= 0.0 {
        return None;
    }

    for probability in &mut weighted_probabilities {
        *probability /= weight_sum;
    }

    Some(weighted_probabilities)
}

/// Converts raw position probabilities into log relative fits for assignment search.
pub(crate) fn log_relative_fits(
    profile: &[f64; POSITION_COUNT],
) -> Result<[f64; POSITION_COUNT], String> {
    if profile
        .iter()
        .any(|probability| !probability.is_finite() || *probability < 0.0)
    {
        return Err("Hero position probabilities must be finite and non-negative.".to_string());
    }

    let total: f64 = profile.iter().sum();
    if total <= 0.0 {
        return Ok([0.0; POSITION_COUNT]);
    }

    let maximum = profile.iter().copied().fold(0.0, f64::max);
    Ok(profile.map(|probability| (probability / maximum).clamp(POSITION_FIT_FLOOR, 1.0).ln()))
}

/// Returns the best soft assignment of heroes to distinct positions.
///
/// Each hero's probabilities are normalized by its most common position so
/// genuine flex picks retain several high-quality assignments. The geometric
/// mean strongly penalizes a lineup that forces even one hero into an uncommon
/// role, while a small floor keeps this a soft evaluation rather than a ban.
#[cfg(test)]
pub(crate) fn best_lineup_position_score(
    profiles: &[[f64; POSITION_COUNT]],
) -> Result<f64, String> {
    if profiles.len() > POSITION_COUNT {
        return Err("A lineup cannot contain more than five heroes.".to_string());
    }
    if profiles.is_empty() {
        return Ok(1.0);
    }

    let mut log_fits = [[0.0; POSITION_COUNT]; POSITION_COUNT];
    for (index, profile) in profiles.iter().enumerate() {
        log_fits[index] = log_relative_fits(profile)?;
    }

    Ok(best_lineup_position_score_from_log_fits(
        &log_fits[..profiles.len()],
    ))
}

/// Evaluates the maximum log relative-fit sum directly from precomputed log fits.
pub(crate) fn best_lineup_position_log_sum_from_log_fits(
    log_fits: &[[f64; POSITION_COUNT]],
) -> f64 {
    debug_assert!(log_fits.len() <= POSITION_COUNT);
    if log_fits.is_empty() {
        return 0.0;
    }

    let mut best_log_sum = f64::NEG_INFINITY;
    maximize_assignment_log_score(log_fits, 0, 0, 0.0, &mut best_log_sum);
    best_log_sum
}

/// Evaluates `best_lineup_position_score` directly from precomputed log relative fits.
#[cfg(test)]
pub(crate) fn best_lineup_position_score_from_log_fits(log_fits: &[[f64; POSITION_COUNT]]) -> f64 {
    if log_fits.is_empty() {
        return 1.0;
    }

    (best_lineup_position_log_sum_from_log_fits(log_fits) / log_fits.len() as f64).exp()
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlayerRoleSlotInput {
    pub(crate) manual_role: Option<usize>,
    pub(crate) inferred_probabilities: [f64; POSITION_COUNT],
}

#[inline]
fn is_better_assignment(log_sum: f64, raw_sum: f64, best_log_sum: f64, best_raw_sum: f64) -> bool {
    const TIE_EPSILON: f64 = 1e-12;
    log_sum > best_log_sum + TIE_EPSILON
        || ((log_sum - best_log_sum).abs() <= TIE_EPSILON && raw_sum > best_raw_sum)
}

/// Resolves bound player slots (`0..5`) to distinct Dota role indices (`0..5`,
/// representing Pos 1..Pos 5). Manual roles lock first, then remaining bound
/// players maximize total inferred role probability globally without collisions.
pub(crate) fn resolve_team_player_roles(
    slots: &[Option<PlayerRoleSlotInput>; POSITION_COUNT],
) -> Result<[Option<usize>; POSITION_COUNT], String> {
    let mut role_to_slot = [None; POSITION_COUNT];
    let mut used_roles = 0_u8;
    let mut auto_slots = [(0_usize, [0.0; POSITION_COUNT]); POSITION_COUNT];
    let mut auto_len = 0_usize;

    for (slot_idx, slot) in slots.iter().enumerate() {
        let Some(input) = slot else {
            continue;
        };
        if let Some(manual_role) = input.manual_role {
            if !(1..=POSITION_COUNT).contains(&manual_role) {
                return Err(format!("Manual role must be between 1 and {POSITION_COUNT}."));
            }
            let role_idx = manual_role - 1;
            let mask = 1_u8 << role_idx;
            if used_roles & mask != 0 {
                return Err(format!("Duplicate manual role Pos {manual_role}."));
            }
            used_roles |= mask;
            role_to_slot[role_idx] = Some(slot_idx);
        } else {
            let sum: f64 = input.inferred_probabilities.iter().sum();
            let normalized = if sum.is_finite() && sum > 0.0 {
                input.inferred_probabilities.map(|p| p / sum)
            } else {
                UNKNOWN_POSITION_PROFILE
            };
            auto_slots[auto_len] = (slot_idx, normalized);
            auto_len += 1;
        }
    }

    if auto_len > 0 {
        let mut best_score = f64::NEG_INFINITY;
        let mut current = role_to_slot;
        let mut best = role_to_slot;
        maximize_player_role_assignment(
            &auto_slots[..auto_len],
            0,
            used_roles,
            0.0,
            &mut current,
            &mut best_score,
            &mut best,
        );
        role_to_slot = best;
    }

    Ok(role_to_slot)
}

fn maximize_player_role_assignment(
    auto_slots: &[(usize, [f64; POSITION_COUNT])],
    auto_index: usize,
    used_roles: u8,
    score: f64,
    current: &mut [Option<usize>; POSITION_COUNT],
    best_score: &mut f64,
    best: &mut [Option<usize>; POSITION_COUNT],
) {
    const ROLE_TIE_EPSILON: f64 = 1e-12;

    if auto_index == auto_slots.len() {
        if score > *best_score + ROLE_TIE_EPSILON {
            *best_score = score;
            *best = *current;
        }
        return;
    }

    let (slot_idx, probabilities) = auto_slots[auto_index];
    for role_idx in 0..POSITION_COUNT {
        let mask = 1_u8 << role_idx;
        if used_roles & mask != 0 {
            continue;
        }
        current[role_idx] = Some(slot_idx);
        maximize_player_role_assignment(
            auto_slots,
            auto_index + 1,
            used_roles | mask,
            score + probabilities[role_idx],
            current,
            best_score,
            best,
        );
        current[role_idx] = None;
    }
}

/// Assigns up to five lineup heroes (by slice index) to distinct Dota roles
/// (`0..5` -> `pos1..=pos5`), returning `(best_log_sum, role_to_hero_index)`.
pub(crate) fn assign_lineup_role_indices(
    profiles: &[[f64; POSITION_COUNT]],
) -> Result<(f64, [Option<usize>; POSITION_COUNT]), String> {
    if profiles.len() > POSITION_COUNT {
        return Err("A lineup cannot contain more than five heroes.".to_string());
    }
    if profiles.is_empty() {
        return Ok((0.0, [None; POSITION_COUNT]));
    }

    let mut log_fits = [[0.0; POSITION_COUNT]; POSITION_COUNT];
    for (index, profile) in profiles.iter().enumerate() {
        log_fits[index] = log_relative_fits(profile)?;
    }

    let mut current_positions = [None; POSITION_COUNT];
    let mut best = BestIndexAssignment {
        log_sum: f64::NEG_INFINITY,
        raw_sum: f64::NEG_INFINITY,
        positions: [None; POSITION_COUNT],
    };
    maximize_assignment_indices_with_roles(
        profiles,
        &log_fits[..profiles.len()],
        0,
        0,
        0.0,
        0.0,
        &mut current_positions,
        &mut best,
    );

    Ok((best.log_sum, best.positions))
}

/// Assigns up to five heroes to distinct Dota positions (`pos1..=pos5`),
/// maximizing geometric-mean relative fit and breaking ties by raw probability sum.
pub fn assign_lineup_positions(
    heroes: &[(i32, [f64; POSITION_COUNT])],
) -> Result<LineupPositionAssignment, String> {
    if heroes.len() > POSITION_COUNT {
        return Err("A lineup cannot contain more than five heroes.".to_string());
    }
    for (index, (hero_id, _)) in heroes.iter().enumerate() {
        if heroes[index + 1..]
            .iter()
            .any(|(other_id, _)| other_id == hero_id)
        {
            return Err("A lineup cannot contain duplicate heroes.".to_string());
        }
    }
    if heroes.is_empty() {
        return Ok(LineupPositionAssignment {
            positions: [None; POSITION_COUNT],
            score: 1.0,
        });
    }

    let mut profiles = [[0.0; POSITION_COUNT]; POSITION_COUNT];
    for (index, (_, profile)) in heroes.iter().enumerate() {
        profiles[index] = *profile;
    }

    let (best_log_sum, role_to_index) = assign_lineup_role_indices(&profiles[..heroes.len()])?;
    let positions = role_to_index.map(|maybe_idx| maybe_idx.map(|idx| heroes[idx].0));

    Ok(LineupPositionAssignment {
        positions,
        score: (best_log_sum / heroes.len() as f64).exp(),
    })
}

/// Precomputed position + role-bound player context for adding one candidate hero.
pub(crate) struct ExistingRolePositionContext {
    pub(crate) current_role_score: f64,
    pub(crate) best_without_log: [f64; POSITION_COUNT],
    pub(crate) best_without_raw: [f64; POSITION_COUNT],
    pub(crate) best_without_role_score: [f64; POSITION_COUNT],
}

/// Precomputes the current lineup's role-bound player sum plus the optimal
/// assignment leaving each candidate position `0..5` available.
pub(crate) fn existing_role_position_context(
    existing_log_fits: &[[f64; POSITION_COUNT]],
    existing_profiles: &[[f64; POSITION_COUNT]],
    existing_role_scores: &[[f64; POSITION_COUNT]],
) -> ExistingRolePositionContext {
    debug_assert_eq!(existing_log_fits.len(), existing_profiles.len());
    debug_assert_eq!(existing_log_fits.len(), existing_role_scores.len());
    debug_assert!(existing_log_fits.len() < POSITION_COUNT);

    if existing_log_fits.is_empty() {
        return ExistingRolePositionContext {
            current_role_score: 0.0,
            best_without_log: [0.0; POSITION_COUNT],
            best_without_raw: [0.0; POSITION_COUNT],
            best_without_role_score: [0.0; POSITION_COUNT],
        };
    }

    let mut current_best_log = f64::NEG_INFINITY;
    let mut current_best_raw = f64::NEG_INFINITY;
    let mut current_role_score = 0.0;
    let mut best_without_log = [f64::NEG_INFINITY; POSITION_COUNT];
    let mut best_without_raw = [f64::NEG_INFINITY; POSITION_COUNT];
    let mut best_without_role_score = [0.0; POSITION_COUNT];

    accumulate_existing_role_context(
        existing_log_fits,
        existing_profiles,
        existing_role_scores,
        0,
        0,
        0.0,
        0.0,
        0.0,
        &mut current_best_log,
        &mut current_best_raw,
        &mut current_role_score,
        &mut best_without_log,
        &mut best_without_raw,
        &mut best_without_role_score,
    );

    ExistingRolePositionContext {
        current_role_score,
        best_without_log,
        best_without_raw,
        best_without_role_score,
    }
}

/// Computes the exact marginal role-bound player score delta when adding one candidate.
#[inline]
pub(crate) fn candidate_marginal_role_score(
    ctx: &ExistingRolePositionContext,
    cand_log_fits: &[f64; POSITION_COUNT],
    cand_profile: &[f64; POSITION_COUNT],
    cand_role_scores: &[f64; POSITION_COUNT],
) -> f64 {
    let mut best_log = f64::NEG_INFINITY;
    let mut best_raw = f64::NEG_INFINITY;
    let mut best_after_role_score = 0.0;

    for position in 0..POSITION_COUNT {
        let log_sum = ctx.best_without_log[position] + cand_log_fits[position];
        let raw_sum = ctx.best_without_raw[position] + cand_profile[position];
        if is_better_assignment(log_sum, raw_sum, best_log, best_raw) {
            best_log = log_sum;
            best_raw = raw_sum;
            best_after_role_score =
                ctx.best_without_role_score[position] + cand_role_scores[position];
        }
    }

    best_after_role_score - ctx.current_role_score
}

/// Precomputes the best log sum of `existing_log_fits` while leaving each candidate
/// position `0..5` unused, so scoring many candidates takes O(5) additions each.
pub(crate) fn best_existing_log_sums_excluding_position(
    existing_log_fits: &[[f64; POSITION_COUNT]],
) -> [f64; POSITION_COUNT] {
    debug_assert!(existing_log_fits.len() < POSITION_COUNT);
    let mut best_without = [f64::NEG_INFINITY; POSITION_COUNT];
    accumulate_best_existing_log_sums(existing_log_fits, 0, 0, 0.0, &mut best_without);
    best_without
}

/// Evaluates the maximum log relative-fit sum after adding one candidate hero.
pub(crate) fn best_lineup_position_log_sum_with_candidate(
    best_existing_without: &[f64; POSITION_COUNT],
    candidate_log_fits: &[f64; POSITION_COUNT],
) -> f64 {
    let mut best_log_sum = f64::NEG_INFINITY;
    for position in 0..POSITION_COUNT {
        best_log_sum =
            best_log_sum.max(best_existing_without[position] + candidate_log_fits[position]);
    }
    best_log_sum
}

/// Evaluates adding one candidate hero using precomputed `best_existing_without`.
#[cfg(test)]
pub(crate) fn best_lineup_position_score_with_candidate(
    best_existing_without: &[f64; POSITION_COUNT],
    candidate_log_fits: &[f64; POSITION_COUNT],
    after_pick_count: usize,
) -> f64 {
    (best_lineup_position_log_sum_with_candidate(best_existing_without, candidate_log_fits)
        / after_pick_count as f64)
        .exp()
}

fn maximize_assignment_log_score(
    log_fits: &[[f64; POSITION_COUNT]],
    hero_index: usize,
    used_positions: u8,
    log_sum: f64,
    best_log_sum: &mut f64,
) {
    if hero_index == log_fits.len() {
        *best_log_sum = best_log_sum.max(log_sum);
        return;
    }

    for position in 0..POSITION_COUNT {
        let mask = 1_u8 << position;
        if used_positions & mask != 0 {
            continue;
        }

        maximize_assignment_log_score(
            log_fits,
            hero_index + 1,
            used_positions | mask,
            log_sum + log_fits[hero_index][position],
            best_log_sum,
        );
    }
}

fn accumulate_best_existing_log_sums(
    existing_log_fits: &[[f64; POSITION_COUNT]],
    hero_index: usize,
    used_positions: u8,
    log_sum: f64,
    best_without: &mut [f64; POSITION_COUNT],
) {
    if hero_index == existing_log_fits.len() {
        for position in 0..POSITION_COUNT {
            if used_positions & (1_u8 << position) == 0 {
                best_without[position] = best_without[position].max(log_sum);
            }
        }
        return;
    }

    for position in 0..POSITION_COUNT {
        let mask = 1_u8 << position;
        if used_positions & mask != 0 {
            continue;
        }

        accumulate_best_existing_log_sums(
            existing_log_fits,
            hero_index + 1,
            used_positions | mask,
            log_sum + existing_log_fits[hero_index][position],
            best_without,
        );
    }
}

struct BestIndexAssignment {
    log_sum: f64,
    raw_sum: f64,
    positions: [Option<usize>; POSITION_COUNT],
}

fn maximize_assignment_indices_with_roles(
    profiles: &[[f64; POSITION_COUNT]],
    log_fits: &[[f64; POSITION_COUNT]],
    hero_index: usize,
    used_positions: u8,
    log_sum: f64,
    raw_sum: f64,
    current_positions: &mut [Option<usize>; POSITION_COUNT],
    best: &mut BestIndexAssignment,
) {
    if hero_index == profiles.len() {
        if is_better_assignment(log_sum, raw_sum, best.log_sum, best.raw_sum) {
            best.log_sum = log_sum;
            best.raw_sum = raw_sum;
            best.positions = *current_positions;
        }
        return;
    }

    let profile = profiles[hero_index];
    for position in 0..POSITION_COUNT {
        let mask = 1_u8 << position;
        if used_positions & mask != 0 {
            continue;
        }

        current_positions[position] = Some(hero_index);
        maximize_assignment_indices_with_roles(
            profiles,
            log_fits,
            hero_index + 1,
            used_positions | mask,
            log_sum + log_fits[hero_index][position],
            raw_sum + profile[position],
            current_positions,
            best,
        );
        current_positions[position] = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn accumulate_existing_role_context(
    existing_log_fits: &[[f64; POSITION_COUNT]],
    existing_profiles: &[[f64; POSITION_COUNT]],
    existing_role_scores: &[[f64; POSITION_COUNT]],
    hero_index: usize,
    used_positions: u8,
    log_sum: f64,
    raw_sum: f64,
    role_score: f64,
    current_best_log: &mut f64,
    current_best_raw: &mut f64,
    current_role_score: &mut f64,
    best_without_log: &mut [f64; POSITION_COUNT],
    best_without_raw: &mut [f64; POSITION_COUNT],
    best_without_role_score: &mut [f64; POSITION_COUNT],
) {
    if hero_index == existing_log_fits.len() {
        if is_better_assignment(log_sum, raw_sum, *current_best_log, *current_best_raw) {
            *current_best_log = log_sum;
            *current_best_raw = raw_sum;
            *current_role_score = role_score;
        }
        for empty_position in 0..POSITION_COUNT {
            if used_positions & (1_u8 << empty_position) == 0
                && is_better_assignment(
                    log_sum,
                    raw_sum,
                    best_without_log[empty_position],
                    best_without_raw[empty_position],
                )
            {
                best_without_log[empty_position] = log_sum;
                best_without_raw[empty_position] = raw_sum;
                best_without_role_score[empty_position] = role_score;
            }
        }
        return;
    }

    for position in 0..POSITION_COUNT {
        let mask = 1_u8 << position;
        if used_positions & mask != 0 {
            continue;
        }

        accumulate_existing_role_context(
            existing_log_fits,
            existing_profiles,
            existing_role_scores,
            hero_index + 1,
            used_positions | mask,
            log_sum + existing_log_fits[hero_index][position],
            raw_sum + existing_profiles[hero_index][position],
            role_score + existing_role_scores[hero_index][position],
            current_best_log,
            current_best_raw,
            current_role_score,
            best_without_log,
            best_without_raw,
            best_without_role_score,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assign_lineup_positions_handles_flex_partial_and_ties() {
        // Flex hero A (pos1 & pos2) should shift to pos2 when B only plays pos1.
        let flex_a = (10, [0.50, 0.50, 0.0, 0.0, 0.0]);
        let carry_b = (20, [0.95, 0.02, 0.02, 0.01, 0.0]);
        let offlane_c = (30, [0.02, 0.05, 0.90, 0.03, 0.0]);
        let pos4_d = (40, [0.0, 0.02, 0.03, 0.85, 0.10]);
        let pos5_e = (50, [0.0, 0.0, 0.0, 0.10, 0.90]);

        let full = assign_lineup_positions(&[flex_a, carry_b, offlane_c, pos4_d, pos5_e]).unwrap();
        assert_eq!(
            full.positions,
            [Some(20), Some(10), Some(30), Some(40), Some(50)]
        );
        let expected_score =
            best_lineup_position_score(&[flex_a.1, carry_b.1, offlane_c.1, pos4_d.1, pos5_e.1])
                .unwrap();
        assert!((full.score - expected_score).abs() < 1e-15);

        let partial = assign_lineup_positions(&[carry_b, pos5_e]).unwrap();
        assert_eq!(partial.positions, [Some(20), None, None, None, Some(50)]);

        let empty = assign_lineup_positions(&[]).unwrap();
        assert_eq!(empty.positions, [None; POSITION_COUNT]);
        assert_eq!(empty.score, 1.0);

        // When relative fits tie (both pos4 and pos5 are 1.0 for hero X), raw
        // probability breaks the tie toward the higher raw probability layout.
        let hero_x = (1, [0.0, 0.0, 0.0, 0.45, 0.45]);
        let hero_y = (2, [0.0, 0.0, 0.0, 0.50, 0.40]);
        let tied = assign_lineup_positions(&[hero_x, hero_y]).unwrap();
        assert_eq!(tied.positions, [None, None, None, Some(2), Some(1)]);

        assert!(assign_lineup_positions(&[flex_a, flex_a]).is_err());
        assert!(
            assign_lineup_positions(&[flex_a, carry_b, offlane_c, pos4_d, pos5_e, (60, [0.2; 5])])
                .is_err()
        );
    }

    #[test]
    fn candidate_position_fast_path_matches_full_assignment() {
        let profiles = [
            [0.80, 0.15, 0.05, 0.0, 0.0],
            [0.05, 0.85, 0.10, 0.0, 0.0],
            [0.05, 0.10, 0.70, 0.15, 0.0],
            [0.0, 0.0, 0.20, 0.55, 0.25],
        ];
        let candidate = [0.05, 0.05, 0.15, 0.35, 0.40];
        let log_fits: Vec<_> = profiles
            .iter()
            .map(|profile| log_relative_fits(profile).unwrap())
            .collect();
        let candidate_log_fits = log_relative_fits(&candidate).unwrap();

        for count in 0..=profiles.len() {
            let mut full_profiles = profiles[..count].to_vec();
            full_profiles.push(candidate);
            let expected = best_lineup_position_score(&full_profiles).unwrap();

            let best_without = best_existing_log_sums_excluding_position(&log_fits[..count]);
            let actual = best_lineup_position_score_with_candidate(
                &best_without,
                &candidate_log_fits,
                count + 1,
            );

            assert!((actual - expected).abs() < 1e-15);
        }
    }

    #[test]
    fn infer_player_positions_weights_games_and_recency_cleanly() {
        let mut hero_positions = HashMap::new();
        hero_positions.insert(1, [0.90, 0.10, 0.0, 0.0, 0.0]);
        hero_positions.insert(2, [0.0, 0.0, 0.0, 0.85, 0.15]);

        assert!(infer_player_position_probabilities(&[], &hero_positions).is_none());

        let pool = vec![
            OneHeroInPool {
                hero_id: 1,
                last_played: 1_000_000,
                games: 200,
                win: 110,
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            },
            OneHeroInPool {
                hero_id: 2,
                last_played: 1_000_000 + 730 * 86_400,
                games: 100,
                win: 55,
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            },
            OneHeroInPool {
                hero_id: 999,
                last_played: 1_000_000 + 730 * 86_400,
                games: 500,
                win: 300,
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            },
        ];

        // Hero 1 has 200 old games (2 years before latest -> 0.15 weight = 30.0 effective);
        // Hero 2 has 100 current games (1.0 weight = 100.0 effective).
        let probs = infer_player_position_probabilities(&pool, &hero_positions).unwrap();
        assert!((probs.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        assert!(probs[3] > probs[0], "expected pos4 > pos1, got {probs:?}");
    }

    #[test]
    fn resolve_team_player_roles_handles_sparse_manual_and_collisions() {
        // Only slot 1 (row 2) bound to Pos 4 manually: no other roles should be invented.
        let mut sparse = [None; POSITION_COUNT];
        sparse[1] = Some(PlayerRoleSlotInput {
            manual_role: Some(4),
            inferred_probabilities: [0.80, 0.20, 0.0, 0.0, 0.0],
        });
        assert_eq!(
            resolve_team_player_roles(&sparse).unwrap(),
            [None, None, None, Some(1), None]
        );

        // Auto players globally resolve collisions: slot 0 strongly wants Pos 1 (0.90),
        // while slot 2 slightly prefers Pos 1 (0.55 vs 0.45), so global best assigns Pos 1->slot0, Pos 2->slot2.
        let two_auto = [
            Some(PlayerRoleSlotInput {
                manual_role: None,
                inferred_probabilities: [0.90, 0.10, 0.0, 0.0, 0.0],
            }),
            None,
            Some(PlayerRoleSlotInput {
                manual_role: None,
                inferred_probabilities: [0.55, 0.45, 0.0, 0.0, 0.0],
            }),
            None,
            None,
        ];
        assert_eq!(
            resolve_team_player_roles(&two_auto).unwrap(),
            [Some(0), Some(2), None, None, None]
        );

        // Locking slot 3 manually to Pos 1 forces slot 2 onto Pos 2 (0.45) and slot 0 onto Pos 3 (0.0).
        let with_manual_override = [
            two_auto[0],
            None,
            two_auto[2],
            Some(PlayerRoleSlotInput {
                manual_role: Some(1),
                inferred_probabilities: [0.0, 0.0, 0.0, 0.0, 1.0],
            }),
            None,
        ];
        assert_eq!(
            resolve_team_player_roles(&with_manual_override).unwrap(),
            [Some(3), Some(2), Some(0), None, None]
        );

        let duplicate_manual = [
            Some(PlayerRoleSlotInput {
                manual_role: Some(3),
                inferred_probabilities: [0.2; 5],
            }),
            Some(PlayerRoleSlotInput {
                manual_role: Some(3),
                inferred_probabilities: [0.2; 5],
            }),
            None,
            None,
            None,
        ];
        assert!(resolve_team_player_roles(&duplicate_manual).is_err());
    }

    #[test]
    fn candidate_marginal_role_score_matches_full_assignment_including_flex_shift() {
        let profiles = [
            [0.05, 0.05, 0.45, 0.45, 0.0], // Flex 3/4 -> temporarily lands Pos 3 when alone
            [0.90, 0.05, 0.05, 0.0, 0.0],  // Pure Pos 1
            [0.05, 0.85, 0.10, 0.0, 0.0],  // Pure Pos 2
        ];
        let cand_profile = [0.0, 0.0, 0.05, 0.90, 0.05]; // Pure Pos 4
        let role_scores = [
            [0.0, 0.0, 0.02, 0.05, 0.0],
            [0.04, 0.0, 0.0, 0.0, 0.0],
            [0.0, -0.03, 0.0, 0.0, 0.0],
        ];
        let cand_role_scores = [0.0, 0.0, -0.02, 0.11, 0.0];

        let log_fits: Vec<_> = profiles
            .iter()
            .map(|p| log_relative_fits(p).unwrap())
            .collect();
        let cand_log = log_relative_fits(&cand_profile).unwrap();

        for count in 0..=profiles.len() {
            let ctx = existing_role_position_context(
                &log_fits[..count],
                &profiles[..count],
                &role_scores[..count],
            );
            let marginal =
                candidate_marginal_role_score(&ctx, &cand_log, &cand_profile, &cand_role_scores);

            let mut full_profiles = profiles[..count].to_vec();
            full_profiles.push(cand_profile);
            let (_, before_roles) = assign_lineup_role_indices(&profiles[..count]).unwrap();
            let (_, after_roles) = assign_lineup_role_indices(&full_profiles).unwrap();

            let before_sum: f64 = before_roles
                .iter()
                .enumerate()
                .filter_map(|(role_idx, maybe_hero)| {
                    maybe_hero.map(|hero_idx| role_scores[hero_idx][role_idx])
                })
                .sum();
            let after_sum: f64 = after_roles
                .iter()
                .enumerate()
                .filter_map(|(role_idx, maybe_hero)| {
                    maybe_hero.map(|hero_idx| {
                        if hero_idx == count {
                            cand_role_scores[role_idx]
                        } else {
                            role_scores[hero_idx][role_idx]
                        }
                    })
                })
                .sum();

            assert!(((after_sum - before_sum) - marginal).abs() < 1e-12);
        }
    }
}
