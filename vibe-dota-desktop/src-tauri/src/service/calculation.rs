use crate::service::database::{self, get_hero_ids};
use std::collections::HashMap;

pub fn smoothed_winrate(hero_id: i32, rank_bucket: [bool; 8]) -> Result<f64, rusqlite::Error> {
    const PRIOR_STRENGTH: f64 = 100.0;

    let pick_counts = database::get_pick_count(hero_id)?;
    let win_counts = database::get_win_count(hero_id)?;

    let mut selected_picks = 0_i64;
    let mut selected_wins = 0_i64;
    let mut total_picks = 0_i64;
    let mut total_wins = 0_i64;

    for index in 0..8 {
        let picks = i64::from(pick_counts[index]);
        let wins = i64::from(win_counts[index]);

        total_picks += picks;
        total_wins += wins;

        if rank_bucket[index] {
            selected_picks += picks;
            selected_wins += wins;
        }
    }

    let prior_picks = total_picks - selected_picks;
    let prior_wins = total_wins - selected_wins;

    let prior_winrate = if prior_picks > 0 {
        prior_wins as f64 / prior_picks as f64
    } else if total_picks > 0 {
        total_wins as f64 / total_picks as f64
    } else {
        0.5
    };

    Ok((selected_wins as f64 + PRIOR_STRENGTH * prior_winrate)
        / (selected_picks as f64 + PRIOR_STRENGTH))
}

pub fn all_smoothed_winrate(rank_bucket: [bool; 8]) -> Result<HashMap<i32, f64>, rusqlite::Error> {
    let ids = database::get_hero_ids()?;

    let mut result = HashMap::new();

    for id in ids {
        result.insert(id, smoothed_winrate(id, rank_bucket)?);
    }

    Ok(result)
}

//*
pub fn sorted_smoothed_winrate(rank_bucket: [bool; 8]) -> Result<Vec<(i32, f64)>, rusqlite::Error> {
    let all_heroes = all_smoothed_winrate(rank_bucket)?;
    let mut result: Vec<(i32, f64)>;

    result = all_heroes.into_iter().collect();

    result.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());

    Ok(result)
}

pub fn smoothed_winrate_counter(
    hero_a: i32,
    hero_b: i32,
    rank_bucket: [bool; 8],
) -> Result<f64, rusqlite::Error> {
    const ALL_RANK_BUCKETS: [bool; 8] = [true; 8];
    const HERO_STRENGTH_WEIGHT: f64 = 0.5;
    const MATCHUP_PRIOR_STRENGTH: f64 = 20.0;
    const RANK_ADJUSTMENT_WEIGHT: f64 = 0.5;

    let games_played = f64::from(database::get_games_played(hero_a, hero_b)?);
    let wins_for_a = f64::from(database::get_wins_for_a(hero_a, hero_b)?);

    let hero_a_all_winrate = smoothed_winrate(hero_a, ALL_RANK_BUCKETS)?;
    let hero_b_all_winrate = smoothed_winrate(hero_b, ALL_RANK_BUCKETS)?;

    let prior_winrate =
        sigmoid(HERO_STRENGTH_WEIGHT * (logit(hero_a_all_winrate) - logit(hero_b_all_winrate)));
    let matchup_winrate = (wins_for_a + MATCHUP_PRIOR_STRENGTH * prior_winrate)
        / (games_played + MATCHUP_PRIOR_STRENGTH);

    if !rank_bucket.iter().any(|selected| *selected) {
        return Ok(matchup_winrate);
    }

    let hero_a_rank_winrate = smoothed_winrate(hero_a, rank_bucket)?;
    let hero_b_rank_winrate = smoothed_winrate(hero_b, rank_bucket)?;
    let rank_adjustment = (logit(hero_a_rank_winrate) - logit(hero_a_all_winrate))
        - (logit(hero_b_rank_winrate) - logit(hero_b_all_winrate));

    Ok(sigmoid(
        logit(matchup_winrate) + RANK_ADJUSTMENT_WEIGHT * rank_adjustment,
    ))
}

// *
pub fn sorted_smoothed_winrate_counter(
    hero_id: i32,
    rank_bucket: [bool; 8],
) -> Result<Vec<(i32, f64)>, rusqlite::Error> {
    let heroes = get_hero_ids()?;

    let mut result = Vec::new();

    for hero in heroes {
        match smoothed_winrate_counter(hero_id, hero, rank_bucket) {
            Ok(winrate) => result.push((hero, winrate)),
            Err(_) => continue,
        }
    }

    result.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());

    Ok(result)
}

fn logit(probability: f64) -> f64 {
    let probability = clamp_probability(probability);
    (probability / (1.0 - probability)).ln()
}

fn sigmoid(value: f64) -> f64 {
    1.0 / (1.0 + (-value).exp())
}

fn clamp_probability(probability: f64) -> f64 {
    const EPSILON: f64 = 1e-6;

    probability.clamp(EPSILON, 1.0 - EPSILON)
}
