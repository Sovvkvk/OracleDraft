//! Draft recommendation state and scoring logic.
//!
//! The base score combines a candidate hero's global strength with the threat
//! reduction it provides against the currently selected enemy lineup. Player
//! hero-pool data can then adjust that score from three perspectives: the
//! picking player's own performance, teammates' performance with the hero,
//! and opponents' performance against the hero.

use crate::service::database::{load_database_into_memory, InMemoryDatabase};
use crate::service::draft_sequence::{DraftSequence, Operation, DRAFT_LENGTH};
use crate::service::hero_position::{
    assign_lineup_role_indices, best_existing_log_sums_excluding_position,
    best_lineup_position_log_sum_from_log_fits, best_lineup_position_log_sum_with_candidate,
    candidate_marginal_role_score, existing_role_position_context,
    infer_player_position_probabilities, resolve_team_player_roles, LineupPositionAssignment,
    PlayerRoleSlotInput, UNKNOWN_POSITION_PROFILE,
};
use crate::service::player::OneHeroInPool;
#[cfg(test)]
use crate::service::winrate::matchup_winrate_from_precomputed;
use crate::service::winrate::{
    confidence_adjusted_winrate, counter_delta_from_precomputed, logit,
    rank_pick_count_from_memory, raw_winrate_from_memory, smoothed_winrate_from_memory,
    synergy_delta_from_precomputed,
};
use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TeamEvaluation {
    /// Total weighted team score (`utility + position_score`).
    pub(crate) total_score: f64,
    /// Per-hero average lineup utility (`hero_strength + synergy + counter + player`).
    pub(crate) utility: f64,
    /// Mean `smoothed_winrate - 0.5` across picked heroes on this team.
    pub(crate) hero_strength_utility: f64,
    /// Average teammate excess synergy contribution across unordered ally pairs.
    pub(crate) synergy_utility: f64,
    /// Average enemy threat reduction from pure matchup counters (`vs`).
    pub(crate) counter_utility: f64,
    /// Mean player self, teammate, and opponent adjustment across picked heroes.
    pub(crate) player_utility: f64,
    /// Undiluted best role-assignment log relative-fit sum (`<= 0.0`).
    pub(crate) position_log_sum: f64,
    /// Weighted position penalty added to `total_score` (`position_weight * position_log_sum`).
    pub(crate) position_score: f64,
    /// Best geometric-mean role fit in `(0.0, 1.0]` for readable display.
    pub(crate) position_fit_score: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DraftEvaluation {
    pub(crate) radiant: TeamEvaluation,
    pub(crate) dire: TeamEvaluation,
    /// `radiant.total_score - dire.total_score` (matches `radiant_advantage`).
    pub(crate) advantage: f64,
    /// Scaled `(advantage / value_scale).tanh()` score in `(-1, 1)`.
    pub(crate) radiant_value: f64,
    /// Implied Radiant win probability `0.5 * (1.0 + radiant_value)` in `(0, 1)`.
    pub(crate) radiant_win_probability: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlayerPositionInference {
    pub(crate) probabilities: [f64; 5],
    pub(crate) preferred_position: Option<usize>,
}

#[derive(Default)]
/// Owns the application's single live BP draft.
pub(crate) struct BpPoolState {
    draft: Mutex<Option<LiveDraft>>,
}

impl BpPoolState {
    pub(crate) fn create(&self, rank_bucket: [bool; 8]) -> Result<(), String> {
        self.create_with_sequence(rank_bucket, DraftSequence::standard_cm())
    }

    pub(crate) fn create_with_sequence(
        &self,
        rank_bucket: [bool; 8],
        sequence: DraftSequence,
    ) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        *draft = Some(LiveDraft {
            pool: BpPool::new(rank_bucket)?,
            banned: Vec::new(),
            sequence,
        });
        Ok(())
    }

    pub(crate) fn reset(&self, rank_bucket: [bool; 8]) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_mut()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;
        draft.banned.clear();
        draft.pool.reset(rank_bucket)
    }

    pub(crate) fn reload_database(&self) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;

        if let Some(draft) = draft.as_mut() {
            draft.pool.reload_database()?;
        }

        Ok(())
    }

    pub(crate) fn set_sequence(&self, sequence: DraftSequence) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_mut()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        if !draft.pool.picked()?.is_empty() || !draft.banned.is_empty() {
            return Err(
                "Draft sequence can only be changed before the first operation.".to_string(),
            );
        }

        draft.sequence = sequence;
        Ok(())
    }

    pub(crate) fn select_hero(
        &self,
        hero_id: i32,
        team: &str,
        position: usize,
    ) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_mut()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;
        if draft.banned.contains(&hero_id) {
            return Err("A banned hero cannot be picked.".to_string());
        }

        draft.pool.select_hero(hero_id, team, position)
    }

    pub(crate) fn set_player(
        &self,
        slot_index: Option<usize>,
        account_id: i32,
        hero_pool: &[OneHeroInPool],
        team: &str,
        manual_role: Option<usize>,
    ) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_mut()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        draft
            .pool
            .set_player(slot_index, account_id, hero_pool, team, manual_role)
    }

    pub(crate) fn remove_player_slot(
        &self,
        slot_index: Option<usize>,
        account_id: i32,
        team: &str,
    ) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_mut()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        draft
            .pool
            .remove_player_slot(slot_index, account_id, team)
    }

    pub(crate) fn set_player_roles(
        &self,
        team: &str,
        roles: [Option<usize>; 5],
    ) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_mut()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        draft.pool.set_player_roles(team, roles)
    }

    pub(crate) fn infer_player_position(
        &self,
        hero_pool: &[OneHeroInPool],
    ) -> Result<PlayerPositionInference, String> {
        let database = {
            let draft = self.draft.lock().map_err(|error| error.to_string())?;
            draft
                .as_ref()
                .map(|live| Arc::clone(&live.pool.database))
        };
        let database = match database {
            Some(database) => database,
            None => Arc::new(load_database_into_memory().map_err(|error| error.to_string())?),
        };

        let inferred =
            infer_player_position_probabilities(hero_pool, database.hero_position_map());
        let preferred_position = inferred.and_then(|probs| {
            probs
                .iter()
                .enumerate()
                .max_by(|(_, left), (_, right)| left.total_cmp(right))
                .map(|(index, _)| index + 1)
        });

        Ok(PlayerPositionInference {
            probabilities: inferred.unwrap_or(UNKNOWN_POSITION_PROFILE),
            preferred_position,
        })
    }

    #[cfg(test)]
    pub(crate) fn sorted_choices(
        &self,
        team: &str,
        position: usize,
        player_id: i32,
        mode: [bool; 3],
    ) -> Result<Vec<(HeroScore, f64)>, String> {
        let draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_ref()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        let mut choices = draft.pool.sorted_choices(team, position, player_id, mode)?;
        choices.retain(|(hero, _)| !draft.banned.contains(&hero.hero_id));
        Ok(choices)
    }

    pub(crate) fn snapshot(&self) -> Result<BpPoolSnapshot, String> {
        let draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_ref()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        Ok(BpPoolSnapshot::from_live_draft(draft))
    }

    pub(crate) fn ban_hero(&self, hero_id: i32) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_mut()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;
        if draft.pool.picked()?.contains(&hero_id) {
            return Err("A picked hero cannot be banned.".to_string());
        }
        if !draft.banned.contains(&hero_id) {
            draft.banned.push(hero_id);
        }
        Ok(())
    }

    pub(crate) fn undo_last_operation(&self) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        let draft = draft
            .as_mut()
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        let radiant_count = draft.pool.radiant.len();
        let dire_count = draft.pool.dire.len();
        let banned_count = draft.banned.len();
        let step = radiant_count + dire_count + banned_count;

        if step == 0 {
            return Err("There are no draft choices to undo.".to_string());
        }
        if step > draft.sequence.len() {
            return Err(format!(
                "Draft step must not exceed {}.",
                draft.sequence.len()
            ));
        }

        let (expected_radiant, expected_dire, expected_bans) =
            draft.sequence.expected_counts_before(step);
        if radiant_count != expected_radiant
            || dire_count != expected_dire
            || banned_count != expected_bans
        {
            return Err(format!(
                "Draft state does not match step {step}: expected {expected_radiant} Radiant picks, \
                 {expected_dire} Dire picks, and {expected_bans} bans; found {radiant_count}, \
                 {dire_count}, and {banned_count}."
            ));
        }

        let operation = draft
            .sequence
            .get(step - 1)
            .ok_or_else(|| format!("Draft sequence does not contain step {step}."))?;
        match operation {
            Operation::Pick(team) => {
                draft.pool.pop_last_hero(team.as_str())?;
            }
            Operation::Ban(_) => {
                draft
                    .banned
                    .pop()
                    .ok_or_else(|| "No banned hero is available to undo.".to_string())?;
            }
        }

        Ok(())
    }

    pub(crate) fn remove(&self) -> Result<(), String> {
        let mut draft = self.draft.lock().map_err(|error| error.to_string())?;
        *draft = None;
        Ok(())
    }
}

#[derive(Clone)]
struct LiveDraft {
    pool: BpPool,
    banned: Vec<i32>,
    sequence: DraftSequence,
}

struct PrecomputedPoolTables {
    hero_count: usize,
    smoothed_winrates: Vec<f64>,
    effective_winrates: Vec<f64>,
    hero_positions: Vec<[f64; 5]>,
    hero_log_fits: Vec<[f64; 5]>,
    counter_deltas: Vec<f64>,
    synergy_deltas: Vec<f64>,
    #[cfg(test)]
    matchup_winrates: Vec<f64>,
}

const PICK_CONFIDENCE_SCALE: f64 = 0.75;
const PLAYER_RECENCY_HALF_LIFE_DAYS: f64 = 180.0;
const PLAYER_RECENCY_FLOOR: f64 = 0.15;
const SECONDS_PER_DAY: f64 = 86_400.0;
const PLAYER_PREFERENCE_PRIOR_STRENGTH: f64 = 50.0;
const PLAYER_SELF_WEIGHT: f64 = 0.35;
const PLAYER_ALLY_WEIGHT: f64 = 0.08;
const PLAYER_ENEMY_WEIGHT: f64 = 0.08;

impl PrecomputedPoolTables {
    fn build(rank_bucket: &[bool; 8], database: &InMemoryDatabase) -> Result<Self, String> {
        const TABLE_BASELINE_PRIOR_STRENGTH: f64 = 100.0;

        let hero_ids = database.hero_ids();
        let hero_count = hero_ids.len();

        let mut pick_counts = Vec::with_capacity(hero_count);
        let mut total_picks = 0_i64;
        for &hero_id in hero_ids {
            let picks = rank_pick_count_from_memory(hero_id, rank_bucket, database)?;
            total_picks += picks;
            pick_counts.push(picks);
        }
        let confidence_prior_picks = if hero_count == 0 {
            0.0
        } else {
            PICK_CONFIDENCE_SCALE * (total_picks as f64 / hero_count as f64)
        };

        let mut smoothed_winrates = Vec::with_capacity(hero_count);
        let mut effective_winrates = Vec::with_capacity(hero_count);
        let mut hero_positions = Vec::with_capacity(hero_count);
        let mut hero_log_fits = Vec::with_capacity(hero_count);

        for (index, &hero_id) in hero_ids.iter().enumerate() {
            let smoothed = smoothed_winrate_from_memory(hero_id, rank_bucket, database)?;
            smoothed_winrates.push(smoothed);
            effective_winrates.push(confidence_adjusted_winrate(
                smoothed,
                pick_counts[index] as f64,
                confidence_prior_picks,
            ));
            hero_positions.push(database.hero_position(hero_id));
            hero_log_fits.push(database.hero_log_position_fits(hero_id));
        }

        // Accumulate each pair table's own per-hero baseline win rate so cross-dataset
        // win-rate differences (rank stats vs matchup/synergy tables) never leak into pairs.
        let pair_capacity = hero_count * hero_count / 2;
        let mut matchup_pairs = Vec::with_capacity(pair_capacity);
        let mut synergy_pairs = Vec::with_capacity(pair_capacity);
        let mut matchup_totals = vec![(0.0_f64, 0.0_f64); hero_count];
        let mut synergy_totals = vec![(0.0_f64, 0.0_f64); hero_count];

        for (a_idx, &hero_a) in hero_ids.iter().enumerate() {
            for (b_idx, &hero_b) in hero_ids.iter().enumerate().skip(a_idx + 1) {
                if let Some((games_played, wins_for_a)) =
                    database.hero_matchup_counts(hero_a, hero_b)
                {
                    matchup_pairs.push((a_idx, b_idx, games_played, wins_for_a));
                    matchup_totals[a_idx].0 += games_played;
                    matchup_totals[a_idx].1 += wins_for_a;
                    matchup_totals[b_idx].0 += games_played;
                    matchup_totals[b_idx].1 += games_played - wins_for_a;
                }
                if let Some((games_played, wins_together)) =
                    database.hero_synergy_counts(hero_a, hero_b)
                {
                    synergy_pairs.push((a_idx, b_idx, games_played, wins_together));
                    synergy_totals[a_idx].0 += games_played;
                    synergy_totals[a_idx].1 += wins_together;
                    synergy_totals[b_idx].0 += games_played;
                    synergy_totals[b_idx].1 += wins_together;
                }
            }
        }

        let totals_to_logits = |totals: &[(f64, f64)]| -> Vec<f64> {
            totals
                .iter()
                .map(|&(games, wins)| {
                    let wr = (wins + 0.5 * TABLE_BASELINE_PRIOR_STRENGTH)
                        / (games + TABLE_BASELINE_PRIOR_STRENGTH);
                    logit(wr)
                })
                .collect()
        };
        let matchup_logits = totals_to_logits(&matchup_totals);
        let synergy_logits = totals_to_logits(&synergy_totals);

        let mut counter_deltas = vec![0.0; hero_count * hero_count];
        for &(a_idx, b_idx, games_played, wins_for_a) in &matchup_pairs {
            let delta = counter_delta_from_precomputed(
                games_played,
                wins_for_a,
                matchup_logits[a_idx],
                matchup_logits[b_idx],
            );
            counter_deltas[a_idx * hero_count + b_idx] = delta;
            counter_deltas[b_idx * hero_count + a_idx] = -delta;
        }

        let mut synergy_deltas = vec![0.0; hero_count * hero_count];
        for &(a_idx, b_idx, games_played, wins_together) in &synergy_pairs {
            let delta = synergy_delta_from_precomputed(
                games_played,
                wins_together,
                synergy_logits[a_idx],
                synergy_logits[b_idx],
            );
            synergy_deltas[a_idx * hero_count + b_idx] = delta;
            synergy_deltas[b_idx * hero_count + a_idx] = delta;
        }

        Ok(Self {
            hero_count,
            smoothed_winrates,
            effective_winrates,
            hero_positions,
            hero_log_fits,
            counter_deltas,
            synergy_deltas,
            #[cfg(test)]
            matchup_winrates: Self::build_test_matchup_winrates(rank_bucket, database)?,
        })
    }

    #[cfg(test)]
    fn build_test_matchup_winrates(
        rank_bucket: &[bool; 8],
        database: &InMemoryDatabase,
    ) -> Result<Vec<f64>, String> {
        const ALL_RANK_BUCKETS: [bool; 8] = [true; 8];
        let hero_ids = database.hero_ids();
        let hero_count = hero_ids.len();
        let has_selected_rank = rank_bucket.iter().any(|selected| *selected);

        let mut all_logits = Vec::with_capacity(hero_count);
        let mut rank_logits = Vec::with_capacity(if has_selected_rank { hero_count } else { 0 });
        for &hero_id in hero_ids {
            all_logits.push(logit(smoothed_winrate_from_memory(
                hero_id,
                &ALL_RANK_BUCKETS,
                database,
            )?));
            if has_selected_rank {
                rank_logits.push(logit(smoothed_winrate_from_memory(
                    hero_id,
                    rank_bucket,
                    database,
                )?));
            }
        }

        let mut matchup_winrates = vec![0.5; hero_count * hero_count];
        for (a_idx, &hero_a) in hero_ids.iter().enumerate() {
            let row_offset = a_idx * hero_count;
            let a_rank_logit = has_selected_rank.then(|| rank_logits[a_idx]);
            for (b_idx, &hero_b) in hero_ids.iter().enumerate() {
                if let Some(matchup) = database.hero_matchup(hero_a, hero_b) {
                    let b_rank_logit = has_selected_rank.then(|| rank_logits[b_idx]);
                    matchup_winrates[row_offset + b_idx] = matchup_winrate_from_precomputed(
                        matchup.games_played,
                        matchup.wins_for_a,
                        all_logits[a_idx],
                        all_logits[b_idx],
                        a_rank_logit,
                        b_rank_logit,
                    );
                }
            }
        }
        Ok(matchup_winrates)
    }

    #[inline]
    fn effective_winrate(&self, hero_index: usize) -> f64 {
        self.effective_winrates[hero_index]
    }

    #[cfg(test)]
    #[inline]
    fn matchup_winrate(&self, hero_a_index: usize, hero_b_index: usize) -> f64 {
        self.matchup_winrates[hero_a_index * self.hero_count + hero_b_index]
    }

    #[inline]
    fn counter_delta(&self, hero_a_index: usize, hero_b_index: usize) -> f64 {
        self.counter_deltas[hero_a_index * self.hero_count + hero_b_index]
    }

    #[inline]
    fn synergy_delta(&self, hero_a_index: usize, hero_b_index: usize) -> f64 {
        self.synergy_deltas[hero_a_index * self.hero_count + hero_b_index]
    }
}

#[derive(Clone)]
struct PlayerPreferences {
    #[cfg(test)]
    self_residuals: Vec<f64>,
    ally_residuals: Vec<f64>,
    enemy_vulnerabilities: Vec<f64>,
    /// Combined per-hero weight for the player piloting a hero at their assigned role
    /// (`PLAYER_SELF_WEIGHT * self - PLAYER_ALLY_WEIGHT * ally`).
    role_bound_contrib: Vec<f64>,
}

impl PlayerPreferences {
    fn from_hero_pool(
        hero_pool: &[OneHeroInPool],
        tables: &PrecomputedPoolTables,
        database: &InMemoryDatabase,
    ) -> Self {
        let hero_count = tables.hero_count;
        let mut self_counts = vec![(0.0, 0.0); hero_count];
        let mut ally_counts = vec![(0.0, 0.0); hero_count];
        let mut enemy_counts = vec![(0.0, 0.0); hero_count];

        let latest_played = hero_pool
            .iter()
            .filter(|hero| hero.games > 0 && hero.last_played > 0)
            .map(|hero| hero.last_played)
            .max();

        for hero in hero_pool {
            let Some(hero_idx) = database.hero_index(hero.hero_id) else {
                continue;
            };

            if hero.games > 0 && (0..=hero.games).contains(&hero.win) {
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
                self_counts[hero_idx].0 += f64::from(hero.games) * recency_weight;
                self_counts[hero_idx].1 += f64::from(hero.win) * recency_weight;
            }

            if hero.with_games > 0 && (0..=hero.with_games).contains(&hero.with_win) {
                ally_counts[hero_idx].0 += f64::from(hero.with_games);
                ally_counts[hero_idx].1 += f64::from(hero.with_win);
            }

            if hero.against_games > 0 && (0..=hero.against_games).contains(&hero.against_win) {
                enemy_counts[hero_idx].0 += f64::from(hero.against_games);
                enemy_counts[hero_idx].1 += f64::from(hero.against_win);
            }
        }

        let self_residuals =
            compute_centered_residuals(&self_counts, |idx| tables.smoothed_winrates[idx], false);
        let ally_residuals =
            compute_centered_residuals(&ally_counts, |idx| tables.smoothed_winrates[idx], false);
        // OpenDota `against_win` counts the queried player's wins against `hero_id`,
        // so inverting the residual makes positive values represent opponent vulnerability.
        let enemy_vulnerabilities = compute_centered_residuals(
            &enemy_counts,
            |idx| 1.0 - tables.smoothed_winrates[idx],
            true,
        );
        let role_bound_contrib = self_residuals
            .iter()
            .zip(ally_residuals.iter())
            .map(|(&self_res, &ally_res)| {
                PLAYER_SELF_WEIGHT * self_res - PLAYER_ALLY_WEIGHT * ally_res
            })
            .collect();

        Self {
            #[cfg(test)]
            self_residuals,
            ally_residuals,
            enemy_vulnerabilities,
            role_bound_contrib,
        }
    }
}

fn compute_centered_residuals(
    counts_and_wins: &[(f64, f64)],
    expected_baseline: impl Fn(usize) -> f64,
    invert_sign: bool,
) -> Vec<f64> {
    let mut total_games = 0.0;
    let mut total_excess_wins = 0.0;
    for (idx, &(games, wins)) in counts_and_wins.iter().enumerate() {
        if games > 0.0 {
            total_games += games;
            total_excess_wins += wins - games * expected_baseline(idx);
        }
    }
    if total_games <= 0.0 {
        return vec![0.0; counts_and_wins.len()];
    }

    counts_and_wins
        .iter()
        .enumerate()
        .map(|(idx, &(games, wins))| {
            if games <= 0.0 {
                return 0.0;
            }
            let base = expected_baseline(idx);
            // Leave-one-hero-out bias centers players relative to their broader pool
            // without overfitting single-hero spam records.
            let other_games = (total_games - games).max(0.0);
            let other_excess = total_excess_wins - (wins - games * base);
            let player_bias = if other_games > 0.0 {
                other_excess / (other_games + PLAYER_PREFERENCE_PRIOR_STRENGTH)
            } else {
                0.0
            };
            let expected = (base + player_bias).clamp(0.05, 0.95);
            let smoothed = (wins + PLAYER_PREFERENCE_PRIOR_STRENGTH * expected)
                / (games + PLAYER_PREFERENCE_PRIOR_STRENGTH);
            let residual = smoothed - expected;
            if invert_sign {
                -residual
            } else {
                residual
            }
        })
        .collect()
}

#[derive(Clone)]
struct BoundPlayerRecord {
    account_id: i32,
    hero_pool: Vec<OneHeroInPool>,
    inferred_positions: [f64; 5],
    manual_role: Option<usize>,
    preferences: Arc<PlayerPreferences>,
}

struct ResolvedTeamPlayers {
    role_to_entry: [Option<usize>; 5],
    entries: Vec<Arc<PlayerPreferences>>,
    total_ally_bonus_by_hero: Vec<f64>,
    total_enemy_vuln_by_hero: Vec<f64>,
}

impl ResolvedTeamPlayers {
    #[inline]
    fn role_scores_for_hero(&self, hero_idx: usize) -> [f64; 5] {
        let mut scores = [0.0; 5];
        for (role_idx, maybe_entry) in self.role_to_entry.iter().enumerate() {
            if let Some(entry_idx) = maybe_entry {
                scores[role_idx] = self.entries[*entry_idx].role_bound_contrib[hero_idx];
            }
        }
        scores
    }
}

fn resolve_team_players(
    slots: &[Option<BoundPlayerRecord>; 5],
    hero_count: usize,
) -> Result<Option<Arc<ResolvedTeamPlayers>>, String> {
    let mut role_inputs: [Option<PlayerRoleSlotInput>; 5] = [None; 5];
    let mut entries = Vec::new();
    let mut slot_to_entry = [None; 5];

    for (slot_idx, slot) in slots.iter().enumerate() {
        let Some(record) = slot else {
            continue;
        };
        role_inputs[slot_idx] = Some(PlayerRoleSlotInput {
            manual_role: record.manual_role,
            inferred_probabilities: record.inferred_positions,
        });
        let entry_idx = entries.len();
        entries.push(Arc::clone(&record.preferences));
        slot_to_entry[slot_idx] = Some(entry_idx);
    }

    if entries.is_empty() {
        return Ok(None);
    }

    let role_to_slot = resolve_team_player_roles(&role_inputs)?;
    let role_to_entry = role_to_slot.map(|maybe_slot| maybe_slot.and_then(|s| slot_to_entry[s]));

    let mut total_ally_bonus_by_hero = vec![0.0; hero_count];
    let mut total_enemy_vuln_by_hero = vec![0.0; hero_count];
    for prefs in &entries {
        for hero_idx in 0..hero_count {
            total_ally_bonus_by_hero[hero_idx] +=
                PLAYER_ALLY_WEIGHT * prefs.ally_residuals[hero_idx];
            total_enemy_vuln_by_hero[hero_idx] +=
                PLAYER_ENEMY_WEIGHT * prefs.enemy_vulnerabilities[hero_idx];
        }
    }

    Ok(Some(Arc::new(ResolvedTeamPlayers {
        role_to_entry,
        entries,
        total_ally_bonus_by_hero,
        total_enemy_vuln_by_hero,
    })))
}

#[derive(Clone)]
struct BpPool {
    /// Selected heroes, indexed logically by `HeroScore::position`.
    radiant: Vec<HeroScore>,
    dire: Vec<HeroScore>,

    /// Rank brackets included when reading global and matchup statistics.
    rank_bucket: [bool; 8],

    /// Bound player slots (`0..=4` per team) used for role-aware MCTS & lineup evaluation.
    radiant_player_slots: [Option<BoundPlayerRecord>; 5],
    dire_player_slots: [Option<BoundPlayerRecord>; 5],
    radiant_resolved_players: Option<Arc<ResolvedTeamPlayers>>,
    dire_resolved_players: Option<Arc<ResolvedTeamPlayers>>,

    /// Legacy player-specific hero data keyed by account ID (retained for existing unit tests).
    #[cfg_attr(not(test), allow(dead_code))]
    radiant_player_pool: Arc<HashMap<i32, PlayerHeroPool>>,
    #[cfg_attr(not(test), allow(dead_code))]
    dire_player_pool: Arc<HashMap<i32, PlayerHeroPool>>,

    /// Raw global win rate for every hero under the selected rank buckets.
    #[cfg_attr(not(test), allow(dead_code))]
    global_winrate_map: Arc<HashMap<i32, f64>>,

    /// Precomputed per-hero and pairwise matchup win rates for `rank_bucket`.
    tables: Arc<PrecomputedPoolTables>,

    /// Immutable local statistics used by all recommendation calculations.
    database: Arc<InMemoryDatabase>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ScoredHeroChoice {
    pub(crate) hero_id: i32,
    pub(crate) hero_idx: usize,
    pub(crate) utility: f64,
    pub(crate) base_utility: f64,
    pub(crate) position_adjustment: f64,
}

#[derive(Clone, Copy, Default)]
struct HeroIndexBitSet([u64; 4]);

impl HeroIndexBitSet {
    #[inline]
    fn contains(self, hero_idx: usize) -> bool {
        let word = hero_idx >> 6;
        word < self.0.len() && (self.0[word] & (1_u64 << (hero_idx & 63))) != 0
    }

    #[inline]
    fn insert(&mut self, hero_idx: usize) {
        let word = hero_idx >> 6;
        if word < self.0.len() {
            self.0[word] |= 1_u64 << (hero_idx & 63);
        }
    }
}

#[derive(Clone)]
struct BannedIds {
    inline_len: usize,
    inline: [i32; DRAFT_LENGTH],
    overflow: Vec<i32>,
}

impl BannedIds {
    fn from_slice(ids: &[i32]) -> Self {
        let mut inline = [0; DRAFT_LENGTH];
        let inline_len = ids.len().min(DRAFT_LENGTH);
        inline[..inline_len].copy_from_slice(&ids[..inline_len]);
        let overflow = if ids.len() > DRAFT_LENGTH {
            ids[DRAFT_LENGTH..].to_vec()
        } else {
            Vec::new()
        };
        Self {
            inline_len,
            inline,
            overflow,
        }
    }

    #[inline]
    fn len(&self) -> usize {
        self.inline_len + self.overflow.len()
    }

    #[inline]
    fn contains(&self, hero_id: i32) -> bool {
        self.inline[..self.inline_len].contains(&hero_id) || self.overflow.contains(&hero_id)
    }

    #[inline]
    fn push(&mut self, hero_id: i32) {
        if self.inline_len < self.inline.len() {
            self.inline[self.inline_len] = hero_id;
            self.inline_len += 1;
        } else {
            self.overflow.push(hero_id);
        }
    }

    fn to_vec(&self) -> Vec<i32> {
        let mut ids = Vec::with_capacity(self.len());
        ids.extend_from_slice(&self.inline[..self.inline_len]);
        ids.extend_from_slice(&self.overflow);
        ids
    }
}

/// An isolated complete draft state used for speculative search.
#[derive(Clone)]
pub(crate) struct BpPoolSnapshot {
    radiant: [Option<i32>; 5],
    dire: [Option<i32>; 5],
    radiant_indices: [Option<usize>; 5],
    dire_indices: [Option<usize>; 5],
    picked_mask: HeroIndexBitSet,
    banned_mask: HeroIndexBitSet,
    banned: BannedIds,
    sequence: DraftSequence,
    radiant_players: Option<Arc<ResolvedTeamPlayers>>,
    dire_players: Option<Arc<ResolvedTeamPlayers>>,
    tables: Arc<PrecomputedPoolTables>,
    database: Arc<InMemoryDatabase>,
}

impl BpPoolSnapshot {
    fn from_live_draft(draft: &LiveDraft) -> Self {
        let mut radiant = [None; 5];
        let mut radiant_indices = [None; 5];
        let mut picked_mask = HeroIndexBitSet::default();
        for hero in &draft.pool.radiant {
            if hero.position < 5 {
                radiant[hero.position] = Some(hero.hero_id);
                if let Some(hero_idx) = draft.pool.database.hero_index(hero.hero_id) {
                    radiant_indices[hero.position] = Some(hero_idx);
                    picked_mask.insert(hero_idx);
                }
            }
        }
        let mut dire = [None; 5];
        let mut dire_indices = [None; 5];
        for hero in &draft.pool.dire {
            if hero.position < 5 {
                dire[hero.position] = Some(hero.hero_id);
                if let Some(hero_idx) = draft.pool.database.hero_index(hero.hero_id) {
                    dire_indices[hero.position] = Some(hero_idx);
                    picked_mask.insert(hero_idx);
                }
            }
        }
        let mut banned_mask = HeroIndexBitSet::default();
        for &hero_id in &draft.banned {
            if let Some(hero_idx) = draft.pool.database.hero_index(hero_id) {
                banned_mask.insert(hero_idx);
            }
        }

        Self {
            radiant,
            dire,
            radiant_indices,
            dire_indices,
            picked_mask,
            banned_mask,
            banned: BannedIds::from_slice(&draft.banned),
            sequence: draft.sequence.clone(),
            radiant_players: draft.pool.radiant_resolved_players.clone(),
            dire_players: draft.pool.dire_resolved_players.clone(),
            tables: Arc::clone(&draft.pool.tables),
            database: Arc::clone(&draft.pool.database),
        }
    }

    #[inline]
    fn recompute_picked_mask(&mut self) {
        let mut mask = HeroIndexBitSet::default();
        for &hero_idx in self
            .radiant_indices
            .iter()
            .chain(self.dire_indices.iter())
            .flatten()
        {
            mask.insert(hero_idx);
        }
        self.picked_mask = mask;
    }

    #[inline]
    fn team_players_pair(
        &self,
        team: &str,
    ) -> Result<(Option<&ResolvedTeamPlayers>, Option<&ResolvedTeamPlayers>), String> {
        match team {
            "radiant" => Ok((
                self.radiant_players.as_deref(),
                self.dire_players.as_deref(),
            )),
            "dire" => Ok((
                self.dire_players.as_deref(),
                self.radiant_players.as_deref(),
            )),
            _ => Err("The team does not exist.".to_string()),
        }
    }

    #[inline]
    fn team_slots(&self, team: &str) -> Result<&[Option<i32>; 5], String> {
        match team {
            "radiant" => Ok(&self.radiant),
            "dire" => Ok(&self.dire),
            _ => Err("The team does not exist.".to_string()),
        }
    }

    #[inline]
    fn team_index_slots(&self, team: &str) -> Result<&[Option<usize>; 5], String> {
        match team {
            "radiant" => Ok(&self.radiant_indices),
            "dire" => Ok(&self.dire_indices),
            _ => Err("The team does not exist.".to_string()),
        }
    }

    /// Writes `(hero_id, hero_idx, utility, base_utility, position_adjustment)` into `out`
    /// without HashMap lookups, fused across counter, synergy, player, and position scores.
    pub(crate) fn append_scored_choices(
        &self,
        team: &str,
        position: usize,
        position_utility_weight: f64,
        skip_banned: bool,
        out: &mut Vec<ScoredHeroChoice>,
    ) -> Result<(), String> {
        out.clear();
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }

        let (current_idx_slots, target_idx_slots) = match team {
            "radiant" => (&self.radiant_indices, &self.dire_indices),
            "dire" => (&self.dire_indices, &self.radiant_indices),
            _ => return Err(String::from("Team name does not match.")),
        };
        let (current_players, target_players) = self.team_players_pair(team)?;

        let mut team_before_indices = [0_usize; 5];
        let mut team_before_len = 0;
        let mut existing_log_fits = [[0.0; 5]; 5];
        let mut existing_profiles = [[0.0; 5]; 5];
        for (slot_pos, slot) in current_idx_slots.iter().enumerate() {
            if slot_pos != position {
                if let Some(hero_idx) = *slot {
                    team_before_indices[team_before_len] = hero_idx;
                    existing_log_fits[team_before_len] = self.tables.hero_log_fits[hero_idx];
                    existing_profiles[team_before_len] = self.tables.hero_positions[hero_idx];
                    team_before_len += 1;
                }
            }
        }

        let mut target_indices = [0_usize; 5];
        let mut target_len = 0;
        for slot in target_idx_slots {
            if let Some(hero_idx) = *slot {
                target_indices[target_len] = hero_idx;
                target_len += 1;
            }
        }

        let mut baselines = [TargetThreatBaseline::default(); 5];
        compute_target_threat_baselines(
            &team_before_indices[..team_before_len],
            &target_indices[..target_len],
            &self.tables,
            &mut baselines[..target_len],
        );

        let compute_position_adj = position_utility_weight != 0.0 && team_before_len < 5;
        let (current_position_log_sum, best_existing_without) = if compute_position_adj {
            let best_without =
                best_existing_log_sums_excluding_position(&existing_log_fits[..team_before_len]);
            let current = if team_before_len == 0 {
                0.0
            } else {
                best_without
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max)
            };
            (current, best_without)
        } else {
            (0.0, [0.0; 5])
        };
        let progress = ((team_before_len + 1).min(5) as f64) / 5.0;

        let role_context = current_players.and_then(|players| {
            if team_before_len >= 5 {
                return None;
            }
            let mut existing_role_scores = [[0.0; 5]; 5];
            for (idx, &hero_idx) in team_before_indices[..team_before_len].iter().enumerate() {
                existing_role_scores[idx] = players.role_scores_for_hero(hero_idx);
            }
            let context = existing_role_position_context(
                &existing_log_fits[..team_before_len],
                &existing_profiles[..team_before_len],
                &existing_role_scores[..team_before_len],
            );
            Some((players, context))
        });

        let hero_ids = self.database.hero_ids();
        out.reserve(hero_ids.len());
        for (cand_idx, &hero_id) in hero_ids.iter().enumerate() {
            if self.picked_mask.contains(cand_idx)
                || (skip_banned && self.banned_mask.contains(cand_idx))
            {
                continue;
            }
            let mut base_utility = candidate_utility_from_baselines(
                cand_idx,
                &team_before_indices[..team_before_len],
                &baselines[..target_len],
                &self.tables,
            );
            if let Some((players, ref ctx)) = role_context {
                let cand_role_scores = players.role_scores_for_hero(cand_idx);
                base_utility += candidate_marginal_role_score(
                    ctx,
                    &self.tables.hero_log_fits[cand_idx],
                    &self.tables.hero_positions[cand_idx],
                    &cand_role_scores,
                );
                base_utility += players.total_ally_bonus_by_hero[cand_idx];
            }
            if let Some(enemy_players) = target_players {
                base_utility += enemy_players.total_enemy_vuln_by_hero[cand_idx];
            }
            if !base_utility.is_finite() {
                return Err(format!("Hero {hero_id} has a non-finite utility."));
            }

            let position_adjustment = if compute_position_adj {
                let candidate_log_sum = best_lineup_position_log_sum_with_candidate(
                    &best_existing_without,
                    &self.tables.hero_log_fits[cand_idx],
                );
                position_utility_weight * progress * (candidate_log_sum - current_position_log_sum)
            } else {
                0.0
            };

            out.push(ScoredHeroChoice {
                hero_id,
                hero_idx: cand_idx,
                utility: base_utility + position_adjustment,
                base_utility,
                position_adjustment,
            });
        }

        Ok(())
    }

    pub(crate) fn append_unpicked_zero_choices(
        &self,
        skip_banned: bool,
        out: &mut Vec<ScoredHeroChoice>,
    ) {
        out.clear();
        let hero_ids = self.database.hero_ids();
        out.reserve(hero_ids.len());
        for (cand_idx, &hero_id) in hero_ids.iter().enumerate() {
            if self.picked_mask.contains(cand_idx)
                || (skip_banned && self.banned_mask.contains(cand_idx))
            {
                continue;
            }
            out.push(ScoredHeroChoice {
                hero_id,
                hero_idx: cand_idx,
                utility: 0.0,
                base_utility: 0.0,
                position_adjustment: 0.0,
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn choice_values_unsorted(
        &self,
        team: &str,
        position: usize,
    ) -> Result<Vec<(i32, f64)>, String> {
        let mut choices = Vec::new();
        self.append_scored_choices(team, position, 0.0, false, &mut choices)?;
        Ok(choices
            .into_iter()
            .map(|c| (c.hero_id, c.base_utility))
            .collect())
    }

    pub(crate) fn select_hero_by_idx(
        &mut self,
        hero_id: i32,
        hero_idx: usize,
        team: &str,
        position: usize,
    ) -> Result<(), String> {
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }
        match team {
            "radiant" => {
                self.radiant[position] = Some(hero_id);
                self.radiant_indices[position] = Some(hero_idx);
            }
            "dire" => {
                self.dire[position] = Some(hero_id);
                self.dire_indices[position] = Some(hero_idx);
            }
            _ => return Err("The team does not exist.".to_string()),
        }
        self.recompute_picked_mask();
        Ok(())
    }

    pub(crate) fn picked_count(&self, team: &str) -> Result<usize, String> {
        Ok(self
            .team_slots(team)?
            .iter()
            .filter(|slot| slot.is_some())
            .count())
    }

    pub(crate) fn operation_count(&self) -> usize {
        self.radiant.iter().filter(|slot| slot.is_some()).count()
            + self.dire.iter().filter(|slot| slot.is_some()).count()
            + self.banned.len()
    }

    pub(crate) fn sequence(&self) -> &DraftSequence {
        &self.sequence
    }

    pub(crate) fn banned_count(&self) -> usize {
        self.banned.len()
    }

    pub(crate) fn banned_ids(&self) -> Vec<i32> {
        self.banned.to_vec()
    }

    pub(crate) fn is_banned(&self, hero_id: i32) -> bool {
        self.banned.contains(hero_id)
    }

    #[inline]
    pub(crate) fn is_banned_idx(&self, hero_idx: usize) -> bool {
        self.banned_mask.contains(hero_idx)
    }

    pub(crate) fn lineup_ids(&self, team: &str) -> Result<Vec<i32>, String> {
        Ok(self.team_slots(team)?.iter().flatten().copied().collect())
    }

    pub(crate) fn lineup_array(&self, team: &str) -> Result<([i32; 5], usize), String> {
        let slots = self.team_slots(team)?;
        let mut ids = [0; 5];
        let mut len = 0;
        for hero_id in slots.iter().flatten().copied() {
            ids[len] = hero_id;
            len += 1;
        }
        Ok((ids, len))
    }

    fn lineup_index_array(&self, team: &str) -> Result<([usize; 5], usize), String> {
        let slots = self.team_index_slots(team)?;
        let mut indices = [0; 5];
        let mut len = 0;
        for hero_idx in slots.iter().flatten().copied() {
            indices[len] = hero_idx;
            len += 1;
        }
        Ok((indices, len))
    }

    pub(crate) fn assign_lineup_positions(
        &self,
        team: &str,
    ) -> Result<LineupPositionAssignment, String> {
        let (ids, len) = self.lineup_array(team)?;
        self.database.assign_lineup_positions(&ids[..len])
    }

    pub(crate) fn ban_hero_by_idx(&mut self, hero_id: i32, hero_idx: usize) -> Result<(), String> {
        if self.picked_mask.contains(hero_idx) {
            return Err("A picked hero cannot be banned.".to_string());
        }
        if self.banned_mask.contains(hero_idx) {
            return Err("The hero is already banned.".to_string());
        }
        self.banned_mask.insert(hero_idx);
        self.banned.push(hero_id);
        Ok(())
    }

    pub(crate) fn radiant_advantage(&self, position_weight: f64) -> Result<f64, String> {
        let (radiant_indices, radiant_len) = self.lineup_index_array("radiant")?;
        let (dire_indices, dire_len) = self.lineup_index_array("dire")?;
        let (r_strength, r_synergy, r_counter, r_player, r_pos_log_sum) =
            lineup_breakdown_from_indices(
                &radiant_indices[..radiant_len],
                &dire_indices[..dire_len],
                self.radiant_players.as_deref(),
                self.dire_players.as_deref(),
                &self.tables,
            )?;
        let (d_strength, d_synergy, d_counter, d_player, d_pos_log_sum) =
            lineup_breakdown_from_indices(
                &dire_indices[..dire_len],
                &radiant_indices[..radiant_len],
                self.dire_players.as_deref(),
                self.radiant_players.as_deref(),
                &self.tables,
            )?;
        let radiant_score =
            r_strength + r_synergy + r_counter + r_player + position_weight * r_pos_log_sum;
        let dire_score =
            d_strength + d_synergy + d_counter + d_player + position_weight * d_pos_log_sum;
        Ok(radiant_score - dire_score)
    }

    fn evaluate_team(
        &self,
        selected_ids: &[i32],
        target_ids: &[i32],
        selected_players: Option<&ResolvedTeamPlayers>,
        target_players: Option<&ResolvedTeamPlayers>,
        position_weight: f64,
    ) -> Result<TeamEvaluation, String> {
        let (
            hero_strength_utility,
            synergy_utility,
            counter_utility,
            player_utility,
            position_log_sum,
        ) = lineup_breakdown_and_position_from_ids(
            selected_ids,
            target_ids,
            selected_players,
            target_players,
            &self.database,
            &self.tables,
        )?;
        let utility =
            hero_strength_utility + synergy_utility + counter_utility + player_utility;
        let position_score = position_weight * position_log_sum;
        let position_fit_score = if selected_ids.is_empty() {
            1.0
        } else {
            (position_log_sum / selected_ids.len() as f64).exp()
        };

        Ok(TeamEvaluation {
            total_score: utility + position_score,
            utility,
            hero_strength_utility,
            synergy_utility,
            counter_utility,
            player_utility,
            position_log_sum,
            position_score,
            position_fit_score,
        })
    }

    pub(crate) fn evaluate_draft(
        &self,
        position_weight: f64,
        value_scale: f64,
    ) -> Result<DraftEvaluation, String> {
        if !position_weight.is_finite() || position_weight < 0.0 {
            return Err("Position weight must be finite and non-negative.".to_string());
        }
        if !value_scale.is_finite() || value_scale <= 0.0 {
            return Err("Value scale must be finite and positive.".to_string());
        }

        let (radiant_ids, radiant_len) = self.lineup_array("radiant")?;
        let (dire_ids, dire_len) = self.lineup_array("dire")?;
        let radiant = self.evaluate_team(
            &radiant_ids[..radiant_len],
            &dire_ids[..dire_len],
            self.radiant_players.as_deref(),
            self.dire_players.as_deref(),
            position_weight,
        )?;
        let dire = self.evaluate_team(
            &dire_ids[..dire_len],
            &radiant_ids[..radiant_len],
            self.dire_players.as_deref(),
            self.radiant_players.as_deref(),
            position_weight,
        )?;
        let advantage = radiant.total_score - dire.total_score;
        let radiant_value = (advantage / value_scale).tanh();
        let radiant_win_probability = 0.5 * (1.0 + radiant_value);

        Ok(DraftEvaluation {
            radiant,
            dire,
            advantage,
            radiant_value,
            radiant_win_probability,
        })
    }
}

#[inline]
fn hero_index_or_err(database: &InMemoryDatabase, hero_id: i32) -> Result<usize, String> {
    database
        .hero_index(hero_id)
        .ok_or_else(|| format!("missing rank statistics for hero {hero_id}"))
}

const SYNERGY_UTILITY_WEIGHT: f64 = 0.5;
const COUNTER_DISADVANTAGE_MULTIPLIER: f64 = 1.35;

#[derive(Clone, Copy, Default)]
struct TargetThreatBaseline {
    target_idx: usize,
    base_threat: f64,
    raw_threat_before: f64,
    threat_before_sq: f64,
}

#[inline]
fn counter_threat_adjustment(base_threat: f64, counter_delta: f64) -> f64 {
    // Disadvantageous matchups carry extra tactical risk on top of equal-sized gains.
    let effective_delta = if counter_delta >= 0.0 {
        counter_delta
    } else {
        counter_delta * COUNTER_DISADVANTAGE_MULTIPLIER
    };
    let adjusted_threat = (base_threat - effective_delta).clamp(0.0, 1.0);
    adjusted_threat - base_threat
}

fn compute_target_threat_baselines(
    team_before_indices: &[usize],
    target_indices: &[usize],
    tables: &PrecomputedPoolTables,
    out: &mut [TargetThreatBaseline],
) {
    for (slot, &target_idx) in target_indices.iter().enumerate() {
        let base_threat = tables.effective_winrate(target_idx).clamp(0.0, 1.0);
        let mut existing_adjustment = 0.0;
        for &existing_idx in team_before_indices {
            existing_adjustment +=
                counter_threat_adjustment(base_threat, tables.counter_delta(existing_idx, target_idx));
        }
        let raw_threat_before = base_threat + existing_adjustment;
        let threat_before = raw_threat_before.clamp(0.0, 1.0);
        out[slot] = TargetThreatBaseline {
            target_idx,
            base_threat,
            raw_threat_before,
            threat_before_sq: threat_before * threat_before,
        };
    }
}

#[inline]
fn candidate_utility_from_baselines(
    candidate_idx: usize,
    team_before_indices: &[usize],
    baselines: &[TargetThreatBaseline],
    tables: &PrecomputedPoolTables,
) -> f64 {
    let mut utility = tables.effective_winrate(candidate_idx).clamp(0.0, 1.0) - 0.5;
    for &ally_idx in team_before_indices {
        utility += SYNERGY_UTILITY_WEIGHT * tables.synergy_delta(candidate_idx, ally_idx);
    }
    for target in baselines {
        let new_hero_adjustment = counter_threat_adjustment(
            target.base_threat,
            tables.counter_delta(candidate_idx, target.target_idx),
        );
        let raw_threat_after = target.raw_threat_before + new_hero_adjustment;
        let threat_after = raw_threat_after.clamp(0.0, 1.0);
        utility += target.threat_before_sq - threat_after * threat_after;
    }
    utility
}

#[cfg(test)]
fn average_lineup_utility_from_ids(
    selected_ids: &[i32],
    target_ids: &[i32],
    selected_players: Option<&ResolvedTeamPlayers>,
    target_players: Option<&ResolvedTeamPlayers>,
    database: &InMemoryDatabase,
    tables: &PrecomputedPoolTables,
) -> Result<f64, String> {
    let (strength, synergy, counter, player, _) = lineup_breakdown_and_position_from_ids(
        selected_ids,
        target_ids,
        selected_players,
        target_players,
        database,
        tables,
    )?;
    Ok(strength + synergy + counter + player)
}

fn lineup_breakdown_and_position_from_ids(
    selected_ids: &[i32],
    target_ids: &[i32],
    selected_players: Option<&ResolvedTeamPlayers>,
    target_players: Option<&ResolvedTeamPlayers>,
    database: &InMemoryDatabase,
    tables: &PrecomputedPoolTables,
) -> Result<(f64, f64, f64, f64, f64), String> {
    if selected_ids.is_empty() {
        return Ok((0.0, 0.0, 0.0, 0.0, 0.0));
    }

    let mut selected_indices = [0_usize; 5];
    for (index, &hero_id) in selected_ids.iter().enumerate() {
        selected_indices[index] = hero_index_or_err(database, hero_id)?;
    }

    let mut target_indices = [0_usize; 5];
    for (index, &hero_id) in target_ids.iter().enumerate() {
        target_indices[index] = hero_index_or_err(database, hero_id)?;
    }

    lineup_breakdown_from_indices(
        &selected_indices[..selected_ids.len()],
        &target_indices[..target_ids.len()],
        selected_players,
        target_players,
        tables,
    )
}

fn lineup_breakdown_from_indices(
    selected_indices: &[usize],
    target_indices: &[usize],
    selected_players: Option<&ResolvedTeamPlayers>,
    target_players: Option<&ResolvedTeamPlayers>,
    tables: &PrecomputedPoolTables,
) -> Result<(f64, f64, f64, f64, f64), String> {
    if selected_indices.is_empty() {
        return Ok((0.0, 0.0, 0.0, 0.0, 0.0));
    }

    let count = selected_indices.len();
    let mut base_threats = [0.0_f64; 5];
    let mut existing_adjustments = [0.0_f64; 5];
    for (index, &target_idx) in target_indices.iter().enumerate() {
        base_threats[index] = tables.effective_winrate(target_idx).clamp(0.0, 1.0);
    }

    let mut total_strength = 0.0;
    let mut total_synergy = 0.0;
    let mut total_counter = 0.0;
    let mut total_player = 0.0;
    for (pos, &selected_idx) in selected_indices.iter().enumerate() {
        total_strength += tables.effective_winrate(selected_idx).clamp(0.0, 1.0) - 0.5;
        // Adding each prior ally once preserves the telescoping sum of step utilities
        // and keeps full-lineup evaluation invariant to pick order.
        for &ally_idx in &selected_indices[..pos] {
            total_synergy += SYNERGY_UTILITY_WEIGHT * tables.synergy_delta(selected_idx, ally_idx);
        }
        for j in 0..target_indices.len() {
            let base_threat = base_threats[j];
            let raw_threat_before = base_threat + existing_adjustments[j];
            let new_hero_adjustment = counter_threat_adjustment(
                base_threat,
                tables.counter_delta(selected_idx, target_indices[j]),
            );
            let raw_threat_after = raw_threat_before + new_hero_adjustment;
            let threat_before = raw_threat_before.clamp(0.0, 1.0);
            let threat_after = raw_threat_after.clamp(0.0, 1.0);
            total_counter += threat_before * threat_before - threat_after * threat_after;
            existing_adjustments[j] += new_hero_adjustment;
        }
        if let Some(players) = selected_players {
            total_player += players.total_ally_bonus_by_hero[selected_idx];
        }
        if let Some(enemy_players) = target_players {
            total_player += enemy_players.total_enemy_vuln_by_hero[selected_idx];
        }
    }

    let position_log_sum = if let Some(players) = selected_players {
        let mut profiles = [[0.0; 5]; 5];
        for (index, &selected_idx) in selected_indices.iter().enumerate() {
            profiles[index] = tables.hero_positions[selected_idx];
        }
        let (log_sum, role_to_hero) = assign_lineup_role_indices(&profiles[..count])?;
        for (role_idx, maybe_hero_pos) in role_to_hero.into_iter().enumerate() {
            if let (Some(hero_pos), Some(entry_idx)) =
                (maybe_hero_pos, players.role_to_entry[role_idx])
            {
                let hero_idx = selected_indices[hero_pos];
                total_player += players.entries[entry_idx].role_bound_contrib[hero_idx];
            }
        }
        log_sum
    } else {
        let mut log_fits = [[0.0; 5]; 5];
        for (index, &selected_idx) in selected_indices.iter().enumerate() {
            log_fits[index] = tables.hero_log_fits[selected_idx];
        }
        best_lineup_position_log_sum_from_log_fits(&log_fits[..count])
    };

    let denom = count as f64;
    Ok((
        total_strength / denom,
        total_synergy / denom,
        total_counter / denom,
        total_player / denom,
        position_log_sum,
    ))
}

impl BpPool {
    fn new(rank_bucket: [bool; 8]) -> Result<Self, String> {
        let database = Arc::new(load_database_into_memory().map_err(|error| error.to_string())?);
        let global_winrate_map = Arc::new(get_raw_global_winrate_map(&rank_bucket, &database)?);
        let tables = Arc::new(PrecomputedPoolTables::build(&rank_bucket, &database)?);
        let mut res = Self {
            radiant: Vec::new(),
            dire: Vec::new(),
            rank_bucket,
            radiant_player_slots: [None, None, None, None, None],
            dire_player_slots: [None, None, None, None, None],
            radiant_resolved_players: None,
            dire_resolved_players: None,
            radiant_player_pool: Arc::new(HashMap::new()),
            dire_player_pool: Arc::new(HashMap::new()),
            global_winrate_map,
            tables,
            database,
        };
        res.add_player(0, &[], "radiant")?;
        res.add_player(0, &[], "dire")?;
        Ok(res)
    }

    fn reset(&mut self, rank_bucket: [bool; 8]) -> Result<(), String> {
        let database = Arc::new(load_database_into_memory().map_err(|error| error.to_string())?);
        let global_winrate_map = Arc::new(get_raw_global_winrate_map(&rank_bucket, &database)?);
        let tables = Arc::new(PrecomputedPoolTables::build(&rank_bucket, &database)?);

        self.rank_bucket = rank_bucket;
        self.radiant.clear();
        self.dire.clear();
        self.radiant_player_slots = [None, None, None, None, None];
        self.dire_player_slots = [None, None, None, None, None];
        self.radiant_resolved_players = None;
        self.dire_resolved_players = None;
        Arc::make_mut(&mut self.radiant_player_pool).clear();
        Arc::make_mut(&mut self.dire_player_pool).clear();
        self.global_winrate_map = global_winrate_map;
        self.tables = tables;
        self.database = database;
        self.add_player(0, &[], "radiant")?;
        self.add_player(0, &[], "dire")?;
        Ok(())
    }

    fn reload_database(&mut self) -> Result<(), String> {
        let database = Arc::new(load_database_into_memory().map_err(|error| error.to_string())?);
        let global_winrate_map =
            Arc::new(get_raw_global_winrate_map(&self.rank_bucket, &database)?);
        let tables = Arc::new(PrecomputedPoolTables::build(&self.rank_bucket, &database)?);

        for hero in &mut self.radiant {
            let hero_idx = hero_index_or_err(&database, hero.hero_id)?;
            hero.winrate_global = tables.effective_winrate(hero_idx);
        }
        for hero in &mut self.dire {
            let hero_idx = hero_index_or_err(&database, hero.hero_id)?;
            hero.winrate_global = tables.effective_winrate(hero_idx);
        }

        self.database = database;
        self.global_winrate_map = global_winrate_map;
        self.tables = tables;

        for slot in self
            .radiant_player_slots
            .iter_mut()
            .chain(self.dire_player_slots.iter_mut())
        {
            if let Some(record) = slot {
                record.inferred_positions = infer_player_position_probabilities(
                    &record.hero_pool,
                    self.database.hero_position_map(),
                )
                .unwrap_or(UNKNOWN_POSITION_PROFILE);
                record.preferences = Arc::new(PlayerPreferences::from_hero_pool(
                    &record.hero_pool,
                    &self.tables,
                    &self.database,
                ));
            }
        }
        self.rebuild_resolved_players("radiant")?;
        self.rebuild_resolved_players("dire")?;

        for hero in &mut self.radiant {
            hero.calculate_threat_counter_from_tables(&self.dire, &self.tables, &self.database)?;
        }
        for hero in &mut self.dire {
            hero.calculate_threat_counter_from_tables(&self.radiant, &self.tables, &self.database)?;
        }

        Ok(())
    }

    fn select_hero(&mut self, hero_id: i32, team: &str, position: usize) -> Result<(), String> {
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }

        let mut hero = HeroScore::from_tables(hero_id, position, &self.tables, &self.database)?;
        // `team` is the candidate's own team; its threat targets are therefore
        // the heroes currently selected by the opposite team.
        self.set_hero_threat_counter(&mut hero, team)?;
        //self.set_utility(&mut hero, team)?;
        self.add_hero(hero, team)?;
        self.refresh_opposing_team_threat_counters(team)
    }

    fn add_hero(&mut self, hero: HeroScore, team: &str) -> Result<(), String> {
        let selected_team = match team {
            "radiant" => &mut self.radiant,
            "dire" => &mut self.dire,
            _ => return Err(String::from("Team name does not match.")),
        };

        // A position is a draft slot, so selecting another hero for the same
        // slot replaces the previous choice instead of adding a sixth hero.
        if let Some(existing_hero) = selected_team
            .iter_mut()
            .find(|existing_hero| existing_hero.position == hero.position)
        {
            *existing_hero = hero;
        } else {
            selected_team.push(hero);
            selected_team.sort_by_key(|hero| hero.position);
        }

        Ok(())
    }

    fn pop_last_hero(&mut self, team: &str) -> Result<HeroScore, String> {
        let removed = {
            let selected_team = match team {
                "radiant" => &mut self.radiant,
                "dire" => &mut self.dire,
                _ => return Err(String::from("Team name does not match.")),
            };
            let expected_position = selected_team
                .len()
                .checked_sub(1)
                .ok_or_else(|| format!("No picked hero is available to undo for '{team}'."))?;
            let remove_index = selected_team
                .iter()
                .position(|hero| hero.position == expected_position)
                .unwrap_or(selected_team.len() - 1);
            selected_team.remove(remove_index)
        };
        self.refresh_opposing_team_threat_counters(team)?;
        Ok(removed)
    }

    fn set_hero_threat_counter(&self, hero: &mut HeroScore, team: &str) -> Result<(), String> {
        match team {
            "radiant" => {
                hero.calculate_threat_counter_from_tables(&self.dire, &self.tables, &self.database)
            }
            "dire" => hero.calculate_threat_counter_from_tables(
                &self.radiant,
                &self.tables,
                &self.database,
            ),
            _ => Err(String::from("Team name does not match.")),
        }
    }

    fn refresh_opposing_team_threat_counters(&mut self, changed_team: &str) -> Result<(), String> {
        // Heroes on the unchanged team now face a different enemy lineup, so
        // their cached per-enemy threat values must be rebuilt.
        match changed_team {
            "radiant" => {
                for hero in &mut self.dire {
                    hero.calculate_threat_counter_from_tables(
                        &self.radiant,
                        &self.tables,
                        &self.database,
                    )?;
                }
            }
            "dire" => {
                for hero in &mut self.radiant {
                    hero.calculate_threat_counter_from_tables(
                        &self.dire,
                        &self.tables,
                        &self.database,
                    )?;
                }
            }
            _ => return Err(String::from("Team name does not match.")),
        }

        Ok(())
    }

    #[cfg(test)]
    fn new_hero_score(&self, id: &i32, team: &str, position: usize) -> Result<HeroScore, String> {
        let mut hero_score = HeroScore::from_tables(*id, position, &self.tables, &self.database)?;

        self.set_hero_threat_counter(&mut hero_score, team)?;

        Ok(hero_score)
    }

    #[cfg(test)]
    fn sorted_choices(
        &self,
        team: &str,
        position: usize,
        player_id: i32,
        mode: [bool; 3],
    ) -> Result<Vec<(HeroScore, f64)>, String> {
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }

        // `current_team` owns the pick; `target_team` is the lineup being
        // countered by each recommendation candidate.
        let (current_team, target_team) = match team {
            "radiant" => (&self.radiant, &self.dire),
            "dire" => (&self.dire, &self.radiant),
            _ => return Err(String::from("Team name does not match.")),
        };

        let mut team_before_indices = [0_usize; 5];
        let mut team_before_len = 0;
        for hero in current_team.iter().filter(|hero| hero.position != position) {
            team_before_indices[team_before_len] = hero_index_or_err(&self.database, hero.hero_id)?;
            team_before_len += 1;
        }

        let mut target_indices = [0_usize; 5];
        for (idx, target_hero) in target_team.iter().enumerate() {
            target_indices[idx] = hero_index_or_err(&self.database, target_hero.hero_id)?;
        }

        let mut baselines = [TargetThreatBaseline::default(); 5];
        compute_target_threat_baselines(
            &team_before_indices[..team_before_len],
            &target_indices[..target_team.len()],
            &self.tables,
            &mut baselines[..target_team.len()],
        );

        let picked = self.picked()?;
        let mut utility_map = HashMap::with_capacity(self.database.hero_ids().len());
        for (cand_idx, &hero_id) in self.database.hero_ids().iter().enumerate() {
            if picked.contains(&hero_id) {
                continue;
            }
            let hero_score = self.new_hero_score(&hero_id, team, position)?;
            let utility = candidate_utility_from_baselines(
                cand_idx,
                &team_before_indices[..team_before_len],
                &baselines[..target_team.len()],
                &self.tables,
            );
            utility_map.insert(hero_score, utility);
        }

        utility_map = adjuste_all_utilities_by_player(utility_map, self, player_id, team, mode)?;
        Ok(transform_utility_map_to_list(utility_map))
    }

    fn picked(&self) -> Result<Vec<i32>, String> {
        let mut res = Vec::new();

        for hero_score in &self.radiant {
            res.push(hero_score.hero_id);
        }

        for hero_score in &self.dire {
            res.push(hero_score.hero_id);
        }

        Ok(res)
    }

    fn rebuild_resolved_players(&mut self, team: &str) -> Result<(), String> {
        let hero_count = self.tables.hero_count;
        match team {
            "radiant" => {
                self.radiant_resolved_players =
                    resolve_team_players(&self.radiant_player_slots, hero_count)?;
            }
            "dire" => {
                self.dire_resolved_players =
                    resolve_team_players(&self.dire_player_slots, hero_count)?;
            }
            _ => return Err("The team does not exist.".into()),
        }
        Ok(())
    }

    fn set_player(
        &mut self,
        slot_index: Option<usize>,
        id: i32,
        one_hero_in_pool_list: &[OneHeroInPool],
        team: &str,
        manual_role: Option<usize>,
    ) -> Result<(), String> {
        if let Some(idx) = slot_index {
            if idx >= 5 {
                return Err("Player slot index must be between 0 and 4.".into());
            }
        }
        if let Some(role) = manual_role {
            if !(1..=5).contains(&role) {
                return Err("Player manual role must be between 1 and 5.".into());
            }
        }

        // Store the same OpenDota response in three views for legacy test callers.
        let pool = PlayerHeroPool::new(id, one_hero_in_pool_list);
        match team {
            "radiant" => Arc::make_mut(&mut self.radiant_player_pool).insert(pool.account_id, pool),
            "dire" => Arc::make_mut(&mut self.dire_player_pool).insert(pool.account_id, pool),
            _ => return Err("The team does not exist.".into()),
        };

        // Sentinel anonymous placeholder (account_id 0 with empty stats) should not bind a slot.
        if id == 0 && one_hero_in_pool_list.is_empty() {
            return Ok(());
        }

        let inferred_positions = infer_player_position_probabilities(
            one_hero_in_pool_list,
            self.database.hero_position_map(),
        )
        .unwrap_or(UNKNOWN_POSITION_PROFILE);
        let preferences = Arc::new(PlayerPreferences::from_hero_pool(
            one_hero_in_pool_list,
            &self.tables,
            &self.database,
        ));

        let slots = match team {
            "radiant" => &mut self.radiant_player_slots,
            "dire" => &mut self.dire_player_slots,
            _ => return Err("The team does not exist.".into()),
        };

        let target_idx = if let Some(idx) = slot_index {
            idx
        } else if let Some(existing_idx) = slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|rec| rec.account_id == id))
        {
            existing_idx
        } else if let Some(empty_idx) = slots.iter().position(|slot| slot.is_none()) {
            empty_idx
        } else {
            return Err("All five player slots on this team are occupied.".into());
        };

        for (idx, slot) in slots.iter_mut().enumerate() {
            if idx == target_idx {
                continue;
            }
            if slot.as_ref().is_some_and(|rec| rec.account_id == id) {
                *slot = None;
            } else if let (Some(role), Some(rec)) = (manual_role, slot.as_mut()) {
                if rec.manual_role == Some(role) {
                    rec.manual_role = None;
                }
            }
        }

        slots[target_idx] = Some(BoundPlayerRecord {
            account_id: id,
            hero_pool: one_hero_in_pool_list.to_vec(),
            inferred_positions,
            manual_role,
            preferences,
        });
        self.rebuild_resolved_players(team)
    }

    fn remove_player_slot(
        &mut self,
        slot_index: Option<usize>,
        id: i32,
        team: &str,
    ) -> Result<(), String> {
        if let Some(idx) = slot_index {
            if idx >= 5 {
                return Err("Player slot index must be between 0 and 4.".into());
            }
        }

        match team {
            "radiant" => Arc::make_mut(&mut self.radiant_player_pool).remove(&id),
            "dire" => Arc::make_mut(&mut self.dire_player_pool).remove(&id),
            _ => return Err("The team does not exist".into()),
        };

        let slots = match team {
            "radiant" => &mut self.radiant_player_slots,
            "dire" => &mut self.dire_player_slots,
            _ => return Err("The team does not exist".into()),
        };

        if let Some(idx) = slot_index {
            slots[idx] = None;
        } else {
            for slot in slots.iter_mut() {
                if slot.as_ref().is_some_and(|rec| rec.account_id == id) {
                    *slot = None;
                }
            }
        }
        self.rebuild_resolved_players(team)
    }

    fn set_player_roles(&mut self, team: &str, roles: [Option<usize>; 5]) -> Result<(), String> {
        let mut seen_mask = 0_u8;
        for maybe_role in roles {
            if let Some(role) = maybe_role {
                if !(1..=5).contains(&role) {
                    return Err("Player manual role must be between 1 and 5.".into());
                }
                let bit = 1_u8 << (role - 1);
                if seen_mask & bit != 0 {
                    return Err(format!("Duplicate manual role Pos {role}."));
                }
                seen_mask |= bit;
            }
        }

        let slots = match team {
            "radiant" => &mut self.radiant_player_slots,
            "dire" => &mut self.dire_player_slots,
            _ => return Err("The team does not exist.".into()),
        };
        for (idx, slot) in slots.iter_mut().enumerate() {
            if let Some(record) = slot.as_mut() {
                record.manual_role = roles[idx];
            }
        }
        self.rebuild_resolved_players(team)
    }

    fn add_player(
        &mut self,
        id: i32,
        one_hero_in_pool_list: &[OneHeroInPool],
        team: &str,
    ) -> Result<(), String> {
        self.set_player(None, id, one_hero_in_pool_list, team, None)
    }
}

#[derive(Clone)]
pub(crate) struct HeroScore {
    hero_id: i32,

    /// Draft-slot index (0..=4), not the Dota 1-to-5 role/position.
    position: usize,

    /// Smoothed global win rate for the pool's selected rank buckets.
    winrate_global: f64,

    /// `(enemy_hero_id, adjusted_threat)` for the current opposing lineup.
    threat_counter: Vec<(i32, f64)>,
}

impl HeroScore {
    fn from_tables(
        id: i32,
        position: usize,
        tables: &PrecomputedPoolTables,
        database: &InMemoryDatabase,
    ) -> Result<Self, String> {
        let hero_idx = hero_index_or_err(database, id)?;
        Ok(HeroScore {
            hero_id: id,
            position,
            winrate_global: tables.effective_winrate(hero_idx),
            threat_counter: Vec::new(),
        })
    }

    fn calculate_threat_counter_from_tables(
        &mut self,
        team: &[HeroScore],
        tables: &PrecomputedPoolTables,
        database: &InMemoryDatabase,
    ) -> Result<(), String> {
        let self_idx = hero_index_or_err(database, self.hero_id)?;
        let mut threat_counter = Vec::with_capacity(team.len());

        for target_hero in team {
            let target_idx = hero_index_or_err(database, target_hero.hero_id)?;
            let base_threat = target_hero.winrate_global.clamp(0.0, 1.0);
            let adjusted_threat = (base_threat
                + counter_threat_adjustment(base_threat, tables.counter_delta(self_idx, target_idx)))
            .clamp(0.0, 1.0);
            threat_counter.push((target_hero.hero_id, adjusted_threat));
        }

        self.threat_counter = threat_counter;
        Ok(())
    }
}

impl PartialEq for HeroScore {
    fn eq(&self, other: &Self) -> bool {
        self.hero_id == other.hero_id
    }
}

impl Eq for HeroScore {}

// Recommendation maps identify a candidate by hero ID. Other mutable scoring
// fields deliberately do not participate in equality or hashing.
impl Hash for HeroScore {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.hero_id.hash(state)
    }
}

// Allows HashMap<HeroScore, _> lookups directly with an `i32` hero ID.
impl Borrow<i32> for HeroScore {
    fn borrow(&self) -> &i32 {
        &self.hero_id
    }
}

/// Converts the working map into the API result ordered from best to worst.
#[cfg(test)]
fn transform_utility_map_to_list(map: HashMap<HeroScore, f64>) -> Vec<(HeroScore, f64)> {
    let mut res: Vec<_> = map.into_iter().collect();

    res.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| a.0.hero_id.cmp(&b.0.hero_id))
    });

    res
}

/// One player's raw record for one hero in a particular relationship.
///
/// Depending on the containing pool, `games`/`wins` describe playing the hero,
/// playing with the hero, or playing against the hero.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone)]
struct HeroWithPlayer {
    id: i32,
    games: i32,
    wins: i32,
}

/// Three views of a single player's OpenDota hero-pool data.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone)]
struct PlayerHeroPool {
    account_id: i32,
    /// The player's own games and wins while playing each hero.
    self_pool: Vec<HeroWithPlayer>,
    /// The player's games and wins while each hero was an ally.
    ally_pool: Vec<HeroWithPlayer>,
    /// The player's games and wins while each hero was an opponent.
    enemy_pool: Vec<HeroWithPlayer>,
}

impl PlayerHeroPool {
    fn new(account_id: i32, one_hero_in_pool_list: &[OneHeroInPool]) -> PlayerHeroPool {
        let mut self_pool = Vec::new();
        let mut ally_pool = Vec::new();
        let mut enemy_pool = Vec::new();

        for &OneHeroInPool {
            hero_id,
            last_played: _,
            games,
            win,
            with_games,
            with_win,
            against_games,
            against_win,
        } in one_hero_in_pool_list
        {
            self_pool.push(HeroWithPlayer {
                id: hero_id,
                games: games,
                wins: win,
            });

            ally_pool.push(HeroWithPlayer {
                id: hero_id,
                games: with_games,
                wins: with_win,
            });

            enemy_pool.push(HeroWithPlayer {
                id: hero_id,
                games: against_games,
                wins: against_win,
            });
        }

        PlayerHeroPool {
            account_id,
            self_pool,
            ally_pool,
            enemy_pool,
        }
    }
}

/// Loads the raw global win-rate baseline used by player-specific adjustments.
fn get_raw_global_winrate_map(
    rank_bucket: &[bool; 8],
    database: &InMemoryDatabase,
) -> Result<HashMap<i32, f64>, String> {
    let mut res_map = HashMap::new();

    for &id in database.hero_ids() {
        res_map.insert(id, raw_winrate_from_memory(id, rank_bucket, database)?);
    }

    Ok(res_map)
}

/// Measures how far a player's smoothed record is above or below the global rate.
///
/// The global rate acts as a 50-game prior, which keeps small samples close to
/// zero preference. Missing or invalid records are neutral and return `0.0`.
#[cfg(test)]
fn hero_preference(games_played: &i32, wins: &i32, global_winrate: &f64) -> f64 {
    const PLAYER_HERO_PRIOR_STRENGTH: f64 = 50.0;

    let games_played = *games_played;
    let wins = *wins;

    if games_played <= 0 || wins < 0 || wins > games_played {
        return 0.0;
    }

    let global_winrate = global_winrate.clamp(0.0, 1.0);
    let games_played = f64::from(games_played);
    let wins = f64::from(wins);

    let player_smoothed_winrate = (wins + PLAYER_HERO_PRIOR_STRENGTH * global_winrate)
        / (games_played + PLAYER_HERO_PRIOR_STRENGTH);

    player_smoothed_winrate - global_winrate
}

#[cfg(test)]
fn utility_adjusted_by_self_preference(utility: &f64, preference: &f64) -> f64 {
    // Personal proficiency matters more than ally/enemy history, but remains a
    // correction to the lineup-based utility rather than replacing it.
    const PROFICIENCY_WEIGHT: f64 = 0.5;

    utility + PROFICIENCY_WEIGHT * preference
}

/// Applies the picking player's self-pool adjustment to matching candidates.
/// Candidates without a self-pool entry are left unchanged.
#[cfg(test)]
fn adjuste_all_utility_by_self_preference(
    mut utility_map: HashMap<HeroScore, f64>,
    self_pool: &Vec<HeroWithPlayer>,
    winrate_map: &HashMap<i32, f64>,
) -> Result<HashMap<HeroScore, f64>, String> {
    for HeroWithPlayer { id, games, wins } in self_pool {
        let preference = hero_preference(games, wins, winrate_map.get(id).unwrap());

        let old_utility = match utility_map.get(id) {
            Some(x) => x,
            // The candidate may already have been filtered out (for example,
            // because it was picked). Its player-pool record is irrelevant.
            _ => continue,
        };

        let new_utility = utility_adjusted_by_self_preference(old_utility, &preference);

        if let Some(x) = utility_map.get_mut(id) {
            *x = new_utility;
        }
    }

    Ok(utility_map)
}

/// Computes one teammate's relative performance when paired with a hero.
#[cfg(test)]
fn ally_preference(games_played: &i32, wins: &i32, global_winrate: &f64) -> f64 {
    if !global_winrate.is_finite() {
        return 0.0;
    }

    hero_preference(games_played, wins, global_winrate)
}

/// Averages teammates' preferences so the effect does not grow with team size.
/// An empty list is neutral; explicit zero values participate in the average.
#[cfg(test)]
fn accumulated_ally_preference(preference_list: &Vec<f64>) -> f64 {
    if preference_list.is_empty() {
        return 0.0;
    }

    preference_list.iter().sum::<f64>() / preference_list.len() as f64
}

#[cfg(test)]
fn utility_adjusted_by_ally_preference(utility: &f64, accumulated_ally_preference: &f64) -> f64 {
    // Teammate history is intentionally weaker than the picking player's own
    // hero proficiency.
    const ALLY_PREFERENCE_WEIGHT: f64 = 0.1;

    utility + ALLY_PREFERENCE_WEIGHT * accumulated_ally_preference
}

/// Groups all teammates' preferences by hero, averages them, and adjusts each
/// matching candidate once. Heroes absent from all ally pools remain unchanged.
#[cfg(test)]
fn adjuste_all_utility_by_ally_preference(
    mut utility_map: HashMap<HeroScore, f64>,
    ally_pools: Vec<&Vec<HeroWithPlayer>>,
    winrate_map: &HashMap<i32, f64>,
) -> Result<HashMap<HeroScore, f64>, String> {
    let mut preference_map = HashMap::new();
    for ally_pool in ally_pools {
        for HeroWithPlayer { id, games, wins } in ally_pool {
            let Some(x) = winrate_map.get(id) else {
                return Err("The global_winrate does not exist in winrate_map.".into());
            };
            let preference = ally_preference(games, wins, x);

            preference_map
                .entry(id)
                .or_insert_with(Vec::<f64>::new)
                .push(preference);
        }
    }

    for (id, preference_list) in preference_map {
        let accumulated_preference = accumulated_ally_preference(&preference_list);

        let Some(old_utility) = utility_map.get(id) else {
            // Player-pool data can contain heroes that are not current
            // candidates. Skip those records instead of failing every result.
            continue;
        };

        let new_utility = utility_adjusted_by_ally_preference(old_utility, &accumulated_preference);

        if let Some(value) = utility_map.get_mut(id) {
            *value = new_utility;
        }
    }

    Ok(utility_map)
}

/// `global_winrate` is the candidate hero's rate; `wins` counts the opponent's wins.
/// Positive values mean the opponent underperforms against the candidate.
#[cfg(test)]
fn enemy_not_preference(games_played: &i32, wins: &i32, global_winrate: &f64) -> f64 {
    if !global_winrate.is_finite() {
        return 0.0;
    }

    let expected_enemy_winrate = 1.0 - global_winrate.clamp(0.0, 1.0);

    -hero_preference(games_played, wins, &expected_enemy_winrate)
}

/// Averages opponent weaknesses so adding more known opponents does not increase
/// the adjustment solely because more records are available.
#[cfg(test)]
fn accumulated_enemy_not_preference(preference_list: &Vec<f64>) -> f64 {
    if preference_list.is_empty() {
        return 0.0;
    }

    preference_list.iter().sum::<f64>() / preference_list.len() as f64
}

#[cfg(test)]
fn utility_adjusted_by_enemy_preference(utility: &f64, preference: &f64) -> f64 {
    // Positive "not preference" means the opponent historically struggles
    // against the candidate, so it increases the candidate's utility.
    const ENEMY_PREFERENCE_WEIGHT: f64 = 0.1;

    utility + ENEMY_PREFERENCE_WEIGHT * preference
}

/// Groups all opponents' weaknesses by hero, averages them, and adjusts each
/// matching candidate once. Heroes absent from all enemy pools remain unchanged.
#[cfg(test)]
fn adjuste_all_utility_by_enemy_preference(
    mut utility_map: HashMap<HeroScore, f64>,
    enemy_pools: Vec<&Vec<HeroWithPlayer>>,
    winrate_map: &HashMap<i32, f64>,
) -> Result<HashMap<HeroScore, f64>, String> {
    let mut preference_map = HashMap::new();
    for enemy_pool in enemy_pools {
        for HeroWithPlayer { id, games, wins } in enemy_pool {
            let Some(x) = winrate_map.get(&id) else {
                return Err("The global_winrate does not exist in winrate_map.".into());
            };
            let preference = enemy_not_preference(&games, &wins, x);

            preference_map
                .entry(id)
                .or_insert_with(Vec::<f64>::new)
                .push(preference);
        }
    }

    for (id, preference_list) in preference_map {
        let accumulated_preference = accumulated_enemy_not_preference(&preference_list);

        let Some(old_utility) = utility_map.get(id) else {
            // Player-pool data can contain heroes that are not current
            // candidates. Skip those records instead of failing every result.
            continue;
        };

        let new_utility =
            utility_adjusted_by_enemy_preference(old_utility, &accumulated_preference);

        if let Some(value) = utility_map.get_mut(id) {
            *value = new_utility;
        }
    }

    Ok(utility_map)
}

/// Returns the hero-playing history of the player receiving the recommendation.
#[cfg(test)]
fn get_self_pool<'a>(
    bp_pool: &'a BpPool,
    player_id: i32,
    team: &str,
) -> Result<&'a Vec<HeroWithPlayer>, String> {
    match team {
        "radiant" => {
            for (id, player_hero_pool) in bp_pool.radiant_player_pool.iter() {
                if *id == player_id {
                    return Ok(&player_hero_pool.self_pool);
                }
            }
        }
        "dire" => {
            for (id, player_hero_pool) in bp_pool.dire_player_pool.iter() {
                if *id == player_id {
                    return Ok(&player_hero_pool.self_pool);
                }
            }
        }
        _ => return Err("The team does not exist.".into()),
    }

    Err("The player does not exist.".into())
}

/// Returns every teammate's "played with this hero" records, excluding the
/// player who will make the pick.
#[cfg(test)]
fn get_ally_pools<'a>(
    bp_pool: &'a BpPool,
    player_id: i32,
    team: &str,
) -> Result<Vec<&'a Vec<HeroWithPlayer>>, String> {
    let mut res = Vec::new();

    match team {
        "radiant" => {
            for (id, player_hero_pool) in bp_pool.radiant_player_pool.iter() {
                if *id != player_id {
                    res.push(&player_hero_pool.ally_pool);
                }
            }
        }
        "dire" => {
            for (id, player_hero_pool) in bp_pool.dire_player_pool.iter() {
                if *id != player_id {
                    res.push(&player_hero_pool.ally_pool);
                }
            }
        }
        _ => return Err("The team does not exist.".into()),
    }

    Ok(res)
}

/// Returns the opposing players' "played against this hero" records.
/// `team` is the team receiving the recommendation, not the source of the data.
#[cfg(test)]
fn get_enemy_pools<'a>(
    bp_pool: &'a BpPool,
    player_id: i32,
    team: &str,
) -> Result<Vec<&'a Vec<HeroWithPlayer>>, String> {
    let mut res = Vec::new();

    match team {
        "radiant" => {
            for (id, player_hero_pool) in bp_pool.dire_player_pool.iter() {
                if *id != player_id {
                    res.push(&player_hero_pool.enemy_pool);
                }
            }
        }
        "dire" => {
            for (id, player_hero_pool) in bp_pool.radiant_player_pool.iter() {
                if *id != player_id {
                    res.push(&player_hero_pool.enemy_pool);
                }
            }
        }
        _ => return Err("The team does not exist.".into()),
    }

    Ok(res)
}

/// Applies enabled player-specific adjustments to every candidate utility.
///
/// `mode` is `[self, ally, enemy]`. All three adjustments are additive, so their
/// execution order does not materially change the result. Missing hero records
/// are absent from the corresponding preference map and therefore leave utility
/// unchanged.
#[cfg(test)]
fn adjuste_all_utilities_by_player(
    mut utility_map: HashMap<HeroScore, f64>,
    bp_pool: &BpPool,
    player_id: i32,
    team: &str,
    mode: [bool; 3],
) -> Result<HashMap<HeroScore, f64>, String> {
    let [self_adjustement, ally_adjustement, enemy_adjustement] = mode;
    let winrate_map = &bp_pool.global_winrate_map;

    if self_adjustement {
        let self_pool = get_self_pool(bp_pool, player_id, team)?;
        utility_map = adjuste_all_utility_by_self_preference(utility_map, self_pool, winrate_map)?;
    }

    if ally_adjustement {
        let ally_pools = get_ally_pools(bp_pool, player_id, team)?;
        utility_map = adjuste_all_utility_by_ally_preference(utility_map, ally_pools, winrate_map)?;
    }

    if enemy_adjustement {
        let enemy_pools = get_enemy_pools(bp_pool, player_id, team)?;
        utility_map =
            adjuste_all_utility_by_enemy_preference(utility_map, enemy_pools, winrate_map)?;
    }

    Ok(utility_map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::winrate::smoothed_winrate_counter_from_memory;

    #[test]
    fn precomputed_tables_and_snapshot_match_direct_winrate_calculations() {
        let rank_bucket = [false, false, false, false, false, false, true, false];
        let database = load_database_into_memory().unwrap();
        let tables = PrecomputedPoolTables::build(&rank_bucket, &database).unwrap();

        let total_picks: i64 = database
            .hero_ids()
            .iter()
            .map(|&hero_id| rank_pick_count_from_memory(hero_id, &rank_bucket, &database).unwrap())
            .sum();
        let avg_picks = total_picks as f64 / database.hero_ids().len() as f64;
        let sample_ids: Vec<_> = database.hero_ids().iter().copied().take(8).collect();
        for &hero_a in &sample_ids {
            let a_idx = database.hero_index(hero_a).unwrap();
            let direct_wr = smoothed_winrate_from_memory(hero_a, &rank_bucket, &database).unwrap();
            let picks = rank_pick_count_from_memory(hero_a, &rank_bucket, &database).unwrap();
            let direct_eff = confidence_adjusted_winrate(
                direct_wr,
                picks as f64,
                PICK_CONFIDENCE_SCALE * avg_picks,
            );
            assert!((tables.effective_winrate(a_idx) - direct_eff).abs() < 1e-12);

            for &hero_b in &sample_ids {
                let b_idx = database.hero_index(hero_b).unwrap();
                let direct_matchup =
                    smoothed_winrate_counter_from_memory(hero_a, hero_b, &rank_bucket, &database)
                        .unwrap();
                assert!((tables.matchup_winrate(a_idx, b_idx) - direct_matchup).abs() < 1e-12);
            }
        }

        let state = BpPoolState::default();
        state.create(rank_bucket).unwrap();
        state.select_hero(sample_ids[0], "radiant", 0).unwrap();
        state.select_hero(sample_ids[1], "radiant", 1).unwrap();
        state.select_hero(sample_ids[2], "dire", 0).unwrap();
        state.select_hero(sample_ids[3], "dire", 1).unwrap();

        let pool_choices = state.sorted_choices("radiant", 2, 0, [false; 3]).unwrap();
        let mut snapshot_choices = state
            .snapshot()
            .unwrap()
            .choice_values_unsorted("radiant", 2)
            .unwrap();
        snapshot_choices.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        assert_eq!(pool_choices.len(), snapshot_choices.len());
        for ((hero, pool_util), (snap_id, snap_util)) in
            pool_choices.iter().zip(snapshot_choices.iter())
        {
            assert_eq!(hero.hero_id, *snap_id);
            assert!((pool_util - snap_util).abs() < 1e-12);
        }
    }

    #[test]
    fn precomputed_synergy_matrix_is_symmetric_and_zero_diagonal() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let database = load_database_into_memory().unwrap();
        let tables = PrecomputedPoolTables::build(&rank_bucket, &database).unwrap();

        for i in 0..tables.hero_count {
            assert_eq!(tables.synergy_delta(i, i), 0.0);
            assert_eq!(tables.counter_delta(i, i), 0.0);
            for j in (i + 1)..tables.hero_count {
                assert_eq!(tables.synergy_delta(i, j), tables.synergy_delta(j, i));
                assert_eq!(tables.counter_delta(i, j), -tables.counter_delta(j, i));
            }
        }
    }

    #[test]
    fn average_lineup_utility_is_invariant_to_ally_order_and_matches_step_sum() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let state = BpPoolState::default();
        state.create(rank_bucket).unwrap();
        let snapshot = state.snapshot().unwrap();

        let radiant = [67, 52, 91, 135, 112];
        let reversed_radiant = [112, 135, 91, 52, 67];
        let rotated_radiant = [91, 112, 67, 135, 52];
        let dire = [44, 97, 76, 88, 121];

        let baseline = average_lineup_utility_from_ids(
            &radiant,
            &dire,
            None,
            None,
            &snapshot.database,
            &snapshot.tables,
        )
        .unwrap();
        let reversed = average_lineup_utility_from_ids(
            &reversed_radiant,
            &dire,
            None,
            None,
            &snapshot.database,
            &snapshot.tables,
        )
        .unwrap();
        let rotated = average_lineup_utility_from_ids(
            &rotated_radiant,
            &dire,
            None,
            None,
            &snapshot.database,
            &snapshot.tables,
        )
        .unwrap();

        assert!((baseline - reversed).abs() < 1e-12);
        assert!((baseline - rotated).abs() < 1e-12);

        // Verify telescoping equality between sequential step choices and average_lineup_utility_from_ids.
        state.create(rank_bucket).unwrap();
        for (pos, &enemy_id) in dire.iter().enumerate() {
            state.select_hero(enemy_id, "dire", pos).unwrap();
        }
        let mut step_sum = 0.0;
        for (pos, &ally_id) in radiant.iter().enumerate() {
            let step_choices = state
                .snapshot()
                .unwrap()
                .choice_values_unsorted("radiant", pos)
                .unwrap();
            let (_, step_utility) = step_choices
                .into_iter()
                .find(|(hero_id, _)| *hero_id == ally_id)
                .unwrap();
            step_sum += step_utility;
            state.select_hero(ally_id, "radiant", pos).unwrap();
        }
        assert!((step_sum / radiant.len() as f64 - baseline).abs() < 1e-12);
    }

    #[test]
    fn synergy_adjusts_combo_up_and_greedy_overlap_down() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let state = BpPoolState::default();
        state.create(rank_bucket).unwrap();

        let empty_choices: HashMap<i32, f64> = state
            .snapshot()
            .unwrap()
            .choice_values_unsorted("radiant", 0)
            .unwrap()
            .into_iter()
            .collect();

        // Pick Leshrac (52): Io (91) should receive a noticeable positive synergy boost.
        state.select_hero(52, "radiant", 0).unwrap();
        let after_leshrac: HashMap<i32, f64> = state
            .snapshot()
            .unwrap()
            .choice_values_unsorted("radiant", 1)
            .unwrap()
            .into_iter()
            .collect();
        let io_boost = after_leshrac[&91] - empty_choices[&91];
        assert!(io_boost > 0.03, "expected Leshrac+Io boost > 0.03, got {io_boost}");

        // Reset and pick Phantom Assassin (44): greedy carry overlap with Riki (32) should penalize Riki.
        state.reset(rank_bucket).unwrap();
        state.select_hero(44, "radiant", 0).unwrap();
        let after_pa: HashMap<i32, f64> = state
            .snapshot()
            .unwrap()
            .choice_values_unsorted("radiant", 1)
            .unwrap()
            .into_iter()
            .collect();
        let riki_shift = after_pa[&32] - empty_choices[&32];
        assert!(
            riki_shift < -0.01,
            "expected PA+Riki negative synergy < -0.01, got {riki_shift}"
        );
    }

    #[test]
    fn pure_counter_deprioritizes_broodmother_last_pick_into_earthshaker() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let state = BpPoolState::default();
        state.create(rank_bucket).unwrap();

        for (pos, &hero_id) in [121, 7, 135, 41, 110].iter().enumerate() {
            state.select_hero(hero_id, "radiant", pos).unwrap();
        }
        for (pos, &hero_id) in [38, 114, 112, 105].iter().enumerate() {
            state.select_hero(hero_id, "dire", pos).unwrap();
        }
        for &banned_id in &[82, 32, 44, 66, 88, 136, 113, 57, 92, 50, 102, 56, 111, 62] {
            state.ban_hero(banned_id).unwrap();
        }

        let position_weight = crate::service::bp_confrontation::MctsConfig::default().position_weight;
        let brood_snapshot = {
            state.select_hero(61, "dire", 4).unwrap();
            state.snapshot().unwrap().radiant_advantage(position_weight).unwrap()
        };

        let kotl_advantage = {
            state.select_hero(90, "dire", 4).unwrap();
            state.snapshot().unwrap().radiant_advantage(position_weight).unwrap()
        };

        let viper_advantage = {
            state.select_hero(47, "dire", 4).unwrap();
            state.snapshot().unwrap().radiant_advantage(position_weight).unwrap()
        };

        let sf_advantage = {
            state.select_hero(11, "dire", 4).unwrap();
            state.snapshot().unwrap().radiant_advantage(position_weight).unwrap()
        };

        assert!(
            viper_advantage < brood_snapshot
                && kotl_advantage < brood_snapshot
                && sf_advantage < brood_snapshot,
            "expected Viper ({viper_advantage:.4}), KOTL ({kotl_advantage:.4}), and SF ({sf_advantage:.4}) to outperform Broodmother ({brood_snapshot:.4}) for Dire"
        );
        assert!(
            brood_snapshot > 0.0 && sf_advantage < 0.0 && kotl_advantage < 0.0,
            "expected Radiant favored vs Brood ({brood_snapshot:.4}) and Dire favored with SF ({sf_advantage:.4}) / KOTL ({kotl_advantage:.4})"
        );
    }

    #[test]
    fn evaluate_draft_breakdown_matches_radiant_advantage_and_sums_components() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let state = BpPoolState::default();
        state.create(rank_bucket).unwrap();

        for (pos, &hero_id) in [121, 7, 135, 41, 110].iter().enumerate() {
            state.select_hero(hero_id, "radiant", pos).unwrap();
        }
        for (pos, &hero_id) in [38, 114, 112, 105, 47].iter().enumerate() {
            state.select_hero(hero_id, "dire", pos).unwrap();
        }

        let position_weight = crate::service::bp_confrontation::MctsConfig::default().position_weight;
        let snapshot = state.snapshot().unwrap();
        let eval = snapshot.evaluate_draft(position_weight, 0.12).unwrap();
        let direct_adv = snapshot.radiant_advantage(position_weight).unwrap();

        assert!((eval.advantage - direct_adv).abs() < 1e-12);
        for team in [eval.radiant, eval.dire] {
            let component_sum = team.hero_strength_utility
                + team.synergy_utility
                + team.counter_utility
                + team.player_utility;
            assert!((component_sum - team.utility).abs() < 1e-12);
            assert!((team.utility + team.position_score - team.total_score).abs() < 1e-12);
            assert!(team.position_fit_score > 0.0 && team.position_fit_score <= 1.0);
        }
        assert!((eval.radiant_value - (eval.advantage / 0.12).tanh()).abs() < 1e-12);
        assert!(eval.radiant_win_probability > 0.0 && eval.radiant_win_probability < 1.0);
    }

    #[test]
    fn confidence_shrinkage_deprioritizes_niche_specialists_while_preserving_weak_heroes() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let database = load_database_into_memory().unwrap();
        let tables = PrecomputedPoolTables::build(&rank_bucket, &database).unwrap();

        let riki_eff = tables.effective_winrate(database.hero_index(32).unwrap());
        let dazzle_eff = tables.effective_winrate(database.hero_index(50).unwrap());
        let abaddon_eff = tables.effective_winrate(database.hero_index(102).unwrap());
        let meepo_eff = tables.effective_winrate(database.hero_index(82).unwrap());
        let visage_eff = tables.effective_winrate(database.hero_index(92).unwrap());
        let brood_eff = tables.effective_winrate(database.hero_index(61).unwrap());
        let huskar_eff = tables.effective_winrate(database.hero_index(59).unwrap());

        assert!(riki_eff > meepo_eff && dazzle_eff > meepo_eff && abaddon_eff > meepo_eff);
        assert!(meepo_eff > 0.5 && visage_eff > 0.5 && brood_eff > 0.5);
        let huskar_raw = smoothed_winrate_from_memory(59, &rank_bucket, &database).unwrap();
        assert!((huskar_eff - huskar_raw).abs() < 1e-12);
    }

    #[test]
    fn pair_residuals_are_centered_for_both_meta_and_niche_heroes() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let database = load_database_into_memory().unwrap();
        let tables = PrecomputedPoolTables::build(&rank_bucket, &database).unwrap();
        let denom = (tables.hero_count - 1) as f64;

        for hero_id in [32, 44, 67, 7, 82, 61, 113, 92] {
            let hero_idx = database.hero_index(hero_id).unwrap();
            let mean_counter = (0..tables.hero_count)
                .filter(|&other| other != hero_idx)
                .map(|other| tables.counter_delta(hero_idx, other))
                .sum::<f64>()
                / denom;
            let mean_synergy = (0..tables.hero_count)
                .filter(|&other| other != hero_idx)
                .map(|other| tables.synergy_delta(hero_idx, other))
                .sum::<f64>()
                / denom;
            assert!(
                mean_counter.abs() < 0.004,
                "expected centered counter mean for hero {hero_id}, got {mean_counter:.5}"
            );
            assert!(
                mean_synergy.abs() < 0.004,
                "expected centered synergy mean for hero {hero_id}, got {mean_synergy:.5}"
            );
        }
    }

    #[test]
    fn infer_player_position_uses_live_pool_database() {
        let state = BpPoolState::default();
        // Also works cleanly before pool creation via database fallback.
        let carry_pool = vec![OneHeroInPool {
            hero_id: 67, // Spectre
            last_played: 1_700_000_000,
            games: 120,
            win: 70,
            with_games: 0,
            with_win: 0,
            against_games: 0,
            against_win: 0,
        }];
        let carry_result = state.infer_player_position(&carry_pool).unwrap();
        assert_eq!(carry_result.preferred_position, Some(1));

        state
            .create([false, false, false, false, false, false, true, true])
            .unwrap();
        let support_pool = vec![OneHeroInPool {
            hero_id: 112, // Winter Wyvern
            last_played: 1_700_000_000,
            games: 80,
            win: 45,
            with_games: 0,
            with_win: 0,
            against_games: 0,
            against_win: 0,
        }];
        let support_result = state.infer_player_position(&support_pool).unwrap();
        assert_eq!(support_result.preferred_position, Some(5));

        let empty_result = state.infer_player_position(&[]).unwrap();
        assert_eq!(empty_result.preferred_position, None);
    }

    #[test]
    fn player_bias_centers_low_and_high_winrate_accounts() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let database = load_database_into_memory().unwrap();
        let tables = PrecomputedPoolTables::build(&rank_bucket, &database).unwrap();
        let hero_ids: Vec<i32> = database.hero_ids().iter().copied().take(8).collect();
        let target_hero = hero_ids[0];
        let target_idx = database.hero_index(target_hero).unwrap();
        let target_meta_wr = tables.smoothed_winrates[target_idx];

        // Low-WR player (~40% WR across other heroes), 48% on target hero:
        // should still receive a positive centered residual relative to their own baseline.
        let mut low_wr_pool = vec![OneHeroInPool {
            hero_id: target_hero,
            last_played: 1_700_000_000,
            games: 120,
            win: (120.0 * (target_meta_wr - 0.01)).round() as i32,
            with_games: 0,
            with_win: 0,
            against_games: 0,
            against_win: 0,
        }];
        for &other_hero in &hero_ids[1..6] {
            let meta = tables.smoothed_winrates[database.hero_index(other_hero).unwrap()];
            low_wr_pool.push(OneHeroInPool {
                hero_id: other_hero,
                last_played: 1_700_000_000,
                games: 200,
                win: (200.0 * (meta - 0.12)).round() as i32,
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            });
        }
        let low_prefs = PlayerPreferences::from_hero_pool(&low_wr_pool, &tables, &database);
        assert!(
            low_prefs.self_residuals[target_idx] > 0.0,
            "expected low-WR player's better-than-usual hero to be > 0, got {}",
            low_prefs.self_residuals[target_idx]
        );
        let unplayed_idx = database.hero_index(hero_ids[7]).unwrap();
        assert_eq!(low_prefs.self_residuals[unplayed_idx], 0.0);

        // High-WR player (+12% above meta across other heroes), only +1% above meta on target hero:
        // should score negatively relative to their usual baseline.
        let mut high_wr_pool = vec![OneHeroInPool {
            hero_id: target_hero,
            last_played: 1_700_000_000,
            games: 120,
            win: (120.0 * (target_meta_wr + 0.01)).round() as i32,
            with_games: 0,
            with_win: 0,
            against_games: 0,
            against_win: 0,
        }];
        for &other_hero in &hero_ids[1..6] {
            let meta = tables.smoothed_winrates[database.hero_index(other_hero).unwrap()];
            high_wr_pool.push(OneHeroInPool {
                hero_id: other_hero,
                last_played: 1_700_000_000,
                games: 200,
                win: (200.0 * (meta + 0.12)).round() as i32,
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            });
        }
        let high_prefs = PlayerPreferences::from_hero_pool(&high_wr_pool, &tables, &database);
        assert!(
            high_prefs.self_residuals[target_idx] < 0.0,
            "expected high-WR player's weaker-than-usual hero to be < 0, got {}",
            high_prefs.self_residuals[target_idx]
        );
    }

    #[test]
    fn player_recency_downweights_old_patch_records() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let database = load_database_into_memory().unwrap();
        let tables = PrecomputedPoolTables::build(&rank_bucket, &database).unwrap();

        let hero_recent = 67; // Spectre
        let hero_old = 112; // Winter Wyvern
        let recent_idx = database.hero_index(hero_recent).unwrap();
        let old_idx = database.hero_index(hero_old).unwrap();

        let latest_ts = 1_700_000_000;
        let pool = vec![
            OneHeroInPool {
                hero_id: hero_recent,
                last_played: latest_ts,
                games: 100,
                win: 70,
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            },
            OneHeroInPool {
                hero_id: hero_old,
                last_played: latest_ts - 730 * 86_400,
                games: 100,
                win: 70,
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            },
        ];

        let prefs = PlayerPreferences::from_hero_pool(&pool, &tables, &database);
        assert!(
            prefs.self_residuals[recent_idx] > prefs.self_residuals[old_idx] * 2.0,
            "expected recent hero residual ({:.4}) to dominate 2-year-old hero ({:.4})",
            prefs.self_residuals[recent_idx],
            prefs.self_residuals[old_idx]
        );
    }

    #[test]
    fn sparse_player_binding_isolates_matched_role_telescopes_and_is_order_invariant() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let base_state = BpPoolState::default();
        base_state.create(rank_bucket).unwrap();
        let bound_state = BpPoolState::default();
        bound_state.create(rank_bucket).unwrap();

        // Bind a single player manually on Pos 4 (row index 1) with high WR on Bounty Hunter (62)
        // and high ally synergy with Leshrac (52), while Spectre (67) is unplayed Pos 1.
        let p4_pool = vec![
            OneHeroInPool {
                hero_id: 62, // Bounty Hunter (Pos 4)
                last_played: 1_700_000_000,
                games: 150,
                win: 105,
                with_games: 0,
                with_win: 0,
                against_games: 0,
                against_win: 0,
            },
            OneHeroInPool {
                hero_id: 52, // Leshrac (ally stat only)
                last_played: 0,
                games: 0,
                win: 0,
                with_games: 120,
                with_win: 84,
                against_games: 0,
                against_win: 0,
            },
        ];
        bound_state
            .set_player(Some(1), 1001, &p4_pool, "radiant", Some(4))
            .unwrap();

        // Even with a high self winrate hero on Pos 4, Pos 1 Carry Spectre (67) gets zero distortion.
        let base_step1: HashMap<i32, f64> = base_state
            .snapshot()
            .unwrap()
            .choice_values_unsorted("radiant", 0)
            .unwrap()
            .into_iter()
            .collect();
        let bound_step1: HashMap<i32, f64> = bound_state
            .snapshot()
            .unwrap()
            .choice_values_unsorted("radiant", 0)
            .unwrap()
            .into_iter()
            .collect();

        assert!(
            (bound_step1[&67] - base_step1[&67]).abs() < 1e-12,
            "Pos 1 hero should be unaffected by Pos 4 player's self pool"
        );
        assert!(
            bound_step1[&62] > base_step1[&62] + 0.015,
            "Pos 4 signature hero Bounty Hunter should receive meaningful self boost"
        );
        assert!(
            bound_step1[&52] > base_step1[&52],
            "Leshrac should receive positive ally boost from bound teammate"
        );

        // Also bind an opponent on Dire with strong enemy vulnerability to Ember Spirit (106).
        let dire_pool = vec![OneHeroInPool {
            hero_id: 106,
            last_played: 0,
            games: 0,
            win: 0,
            with_games: 0,
            with_win: 0,
            against_games: 120,
            against_win: 30, // Dire player wins only 25% against Ember -> Ember boosted for Radiant.
        }];
        bound_state
            .set_player(Some(0), 2001, &dire_pool, "dire", Some(2))
            .unwrap();

        let radiant = [67, 106, 91, 62, 112]; // Pos1, Pos2, Pos3/5 flex, Pos4, Pos5
        let reversed_radiant = [112, 62, 91, 106, 67];
        let dire = [44, 97, 76, 88, 121];

        for (pos, &enemy_id) in dire.iter().enumerate() {
            bound_state.select_hero(enemy_id, "dire", pos).unwrap();
        }
        let mut step_sum = 0.0;
        for (pos, &ally_id) in radiant.iter().enumerate() {
            let snap = bound_state.snapshot().unwrap();
            let choices = snap.choice_values_unsorted("radiant", pos).unwrap();
            let (_, util) = choices
                .into_iter()
                .find(|(hero_id, _)| *hero_id == ally_id)
                .unwrap();
            step_sum += util;
            bound_state.select_hero(ally_id, "radiant", pos).unwrap();
        }

        let position_weight =
            crate::service::bp_confrontation::MctsConfig::default().position_weight;
        let snap = bound_state.snapshot().unwrap();
        let eval = snap.evaluate_draft(position_weight, 0.12).unwrap();
        let adv = snap.radiant_advantage(position_weight).unwrap();
        assert!((eval.advantage - adv).abs() < 1e-12);
        assert!(
            (step_sum / radiant.len() as f64 - eval.radiant.utility).abs() < 1e-12,
            "step_sum avg ({}) must telescope to radiant.utility ({})",
            step_sum / radiant.len() as f64,
            eval.radiant.utility
        );
        assert!(eval.radiant.player_utility > 0.0);

        // Lineup order invariance check with players bound.
        let reversed_eval = average_lineup_utility_from_ids(
            &reversed_radiant,
            &dire,
            snap.radiant_players.as_deref(),
            snap.dire_players.as_deref(),
            &snap.database,
            &snap.tables,
        )
        .unwrap();
        assert!((reversed_eval - eval.radiant.utility).abs() < 1e-12);

        // Updating manual role via set_player_roles swaps which hero matches the player.
        bound_state
            .set_player_roles("radiant", [None, Some(1), None, None, None])
            .unwrap();
        let swapped_eval = bound_state
            .snapshot()
            .unwrap()
            .evaluate_draft(position_weight, 0.12)
            .unwrap();
        assert!(
            swapped_eval.radiant.player_utility < eval.radiant.player_utility,
            "moving Bounty Hunter player to Pos 1 (Spectre) should drop Bounty Hunter self bonus"
        );

        // Removing the bound player cleanly zeroes out player contributions.
        bound_state
            .remove_player_slot(Some(1), 1001, "radiant")
            .unwrap();
        bound_state
            .remove_player_slot(Some(0), 2001, "dire")
            .unwrap();
        let cleared_eval = bound_state
            .snapshot()
            .unwrap()
            .evaluate_draft(position_weight, 0.12)
            .unwrap();
        assert_eq!(cleared_eval.radiant.player_utility, 0.0);
        assert_eq!(cleared_eval.dire.player_utility, 0.0);
    }

    #[test]
    fn niche_off_role_penalty_is_calibrated_without_saturating_win_probability() {
        let rank_bucket = [false, false, false, false, false, false, true, true];
        let position_weight =
            crate::service::bp_confrontation::MctsConfig::default().position_weight;

        // Fill Pos 2..5 with specialized heroes so the 5th hero is forced into Pos 1.
        let eval_with_forced_pos1 = |hero_id: i32| {
            let state = BpPoolState::default();
            state.create(rank_bucket).unwrap();
            for (pos, &ally_id) in [hero_id, 13, 2, 88, 50].iter().enumerate() {
                state.select_hero(ally_id, "radiant", pos).unwrap();
            }
            state
                .snapshot()
                .unwrap()
                .evaluate_draft(position_weight, 0.12)
                .unwrap()
        };

        let am_pos1 = eval_with_forced_pos1(1); // Standard Pos 1 carry
        let bb_pos1 = eval_with_forced_pos1(99); // Niche Pos 1 (~5.6% role share)
        let cm_pos1 = eval_with_forced_pos1(5); // Off-role support forced Pos 1 (<0.5% role share)

        let pos_only_win_prob = |pos_score: f64| 0.5 * (1.0 + (pos_score / 0.12).tanh());
        let bb_pos_prob = pos_only_win_prob(bb_pos1.radiant.position_score);
        let cm_pos_prob = pos_only_win_prob(cm_pos1.radiant.position_score);

        assert!(
            am_pos1.radiant.position_score <= 0.0
                && bb_pos1.radiant.position_score < am_pos1.radiant.position_score
                && cm_pos1.radiant.position_score < bb_pos1.radiant.position_score,
            "expected AM ({}) >= Bristleback ({}) > Crystal Maiden ({}) position score",
            am_pos1.radiant.position_score,
            bb_pos1.radiant.position_score,
            cm_pos1.radiant.position_score
        );
        assert!(
            bb_pos_prob > 0.38 && bb_pos_prob < 0.47,
            "expected Bristleback Pos 1 isolated win probability in (0.38, 0.47), got {bb_pos_prob}"
        );
        assert!(
            cm_pos_prob > 0.30 && cm_pos_prob < 0.40 && cm_pos_prob < bb_pos_prob,
            "expected Crystal Maiden Pos 1 ({cm_pos_prob}) < Bristleback Pos 1 ({bb_pos_prob}) and within (0.30, 0.40)"
        );
        assert!(
            bb_pos1.radiant_win_probability > 0.35 && bb_pos1.radiant_win_probability < 0.65,
            "expected full-lineup win probability not saturated near 0.1%/99.9%, got {}",
            bb_pos1.radiant_win_probability
        );
    }
}
