use crate::service::database::{self, get_hero_ids, InMemoryDatabase};
use crate::service::player::OneHeroInPool;

const MIN_PLAYER_HERO_GAMES: i32 = 15;

#[cfg(test)]
pub fn raw_winrate(hero_id: &i32, rank_bucket: &[bool; 8]) -> Result<f64, rusqlite::Error> {
    let mut i = 0;
    let mut total_pick = 0;
    let mut total_win = 0;

    for pick_counts in database::get_pick_count(*hero_id)? {
        if rank_bucket[i] {
            total_pick += pick_counts;
        }
        i += 1;
    }

    i = 0;

    for win_counts in database::get_win_count(*hero_id)? {
        if rank_bucket[i] {
            total_win += win_counts;
        }
        i += 1
    }

    Ok(total_win as f64 / total_pick as f64)
}

pub fn smoothed_winrate(hero_id: i32, rank_bucket: &[bool; 8]) -> Result<f64, rusqlite::Error> {
    let pick_counts = database::get_pick_count(hero_id)?;
    let win_counts = database::get_win_count(hero_id)?;

    calculate_smoothed_winrate(pick_counts, win_counts, rank_bucket)
        .map_err(|_| rusqlite::Error::InvalidQuery)
}

/// Calculates a raw global win rate without querying SQLite.
pub(crate) fn raw_winrate_from_memory(
    hero_id: i32,
    rank_bucket: &[bool; 8],
    database: &InMemoryDatabase,
) -> Result<f64, String> {
    let stats = database
        .hero_rank_stats(hero_id)
        .ok_or_else(|| format!("missing rank statistics for hero {hero_id}"))?;
    let mut total_picks = 0_i64;
    let mut total_wins = 0_i64;

    for index in 0..8 {
        if rank_bucket[index] {
            total_picks += i64::from(stats.pick_counts[index]);
            total_wins += i64::from(stats.win_counts[index]);
        }
    }

    Ok(total_wins as f64 / total_picks as f64)
}

/// Calculates a smoothed global win rate from the in-memory rank-stat cache.
pub(crate) fn smoothed_winrate_from_memory(
    hero_id: i32,
    rank_bucket: &[bool; 8],
    database: &InMemoryDatabase,
) -> Result<f64, String> {
    let stats = database
        .hero_rank_stats(hero_id)
        .ok_or_else(|| format!("missing rank statistics for hero {hero_id}"))?;

    calculate_smoothed_winrate(stats.pick_counts, stats.win_counts, rank_bucket)
}

/// Returns total picks for a hero in `rank_bucket` (or across all ranks if none selected).
pub(crate) fn rank_pick_count_from_memory(
    hero_id: i32,
    rank_bucket: &[bool; 8],
    database: &InMemoryDatabase,
) -> Result<i64, String> {
    let stats = database
        .hero_rank_stats(hero_id)
        .ok_or_else(|| format!("missing rank statistics for hero {hero_id}"))?;
    let has_selected = rank_bucket.iter().any(|selected| *selected);
    let mut picks = 0_i64;
    for index in 0..8 {
        if !has_selected || rank_bucket[index] {
            picks += i64::from(stats.pick_counts[index].max(0));
        }
    }
    Ok(picks)
}

/// Shrinks positive above-50% win-rate edges toward 0.50 when pick volume is low.
///
/// Low-pick specialist heroes often carry selection and smurf bias in their
/// positive edges, whereas weak heroes below 50% remain uninflated.
pub(crate) fn confidence_adjusted_winrate(
    smoothed_winrate: f64,
    pick_count: f64,
    confidence_prior_picks: f64,
) -> f64 {
    if smoothed_winrate <= 0.5 || confidence_prior_picks <= 0.0 {
        return smoothed_winrate;
    }
    if pick_count <= 0.0 {
        return 0.5;
    }
    0.5 + (smoothed_winrate - 0.5) * (pick_count / (pick_count + confidence_prior_picks))
}

#[cfg(test)]
pub fn calculate_smoothed_winrate_meta(games: i32, wins: i32) -> f64 {
    const PRIOR_STRENGTH: f64 = 100.0;

    smooth_winrate(f64::from(games), f64::from(wins), 0.5, PRIOR_STRENGTH)
}

fn smooth_winrate(games: f64, wins: f64, prior_winrate: f64, prior_strength: f64) -> f64 {
    (wins + prior_strength * prior_winrate) / (games + prior_strength)
}

pub fn calculate_smoothed_winrate(
    games: [i32; 8],
    wins: [i32; 8],
    rank_bucket: &[bool; 8],
) -> Result<f64, String> {
    const PRIOR_STRENGTH: f64 = 100.0;

    let mut selected_picks = 0_i64;
    let mut selected_wins = 0_i64;
    let mut total_picks = 0_i64;
    let mut total_wins = 0_i64;

    for index in 0..8 {
        if games[index] < 0 {
            return Err(format!("games at rank bucket {index} cannot be negative"));
        }
        if wins[index] < 0 {
            return Err(format!("wins at rank bucket {index} cannot be negative"));
        }
        if wins[index] > games[index] {
            return Err(format!("wins at rank bucket {index} cannot exceed games"));
        }

        let picks = i64::from(games[index]);
        let wins = i64::from(wins[index]);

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

    Ok(smooth_winrate(
        selected_picks as f64,
        selected_wins as f64,
        prior_winrate,
        PRIOR_STRENGTH,
    ))
}

pub fn smoothed_winrate_counter(
    hero_a: i32,
    hero_b: i32,
    rank_bucket: &[bool; 8],
) -> Result<f64, rusqlite::Error> {
    const ALL_RANK_BUCKETS: [bool; 8] = [true; 8];
    const HERO_STRENGTH_WEIGHT: f64 = 0.5;
    const MATCHUP_PRIOR_STRENGTH: f64 = 200.0;
    const RANK_ADJUSTMENT_WEIGHT: f64 = 0.5;

    let games_played = match database::get_games_played(hero_a, hero_b) {
        Ok(value) => f64::from(value),
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(0.5),
        Err(error) => return Err(error),
    };
    let wins_for_a = match database::get_wins_for_a(hero_a, hero_b) {
        Ok(value) => f64::from(value),
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(0.5),
        Err(error) => return Err(error),
    };

    let hero_a_all_winrate = smoothed_winrate(hero_a, &ALL_RANK_BUCKETS)?;
    let hero_b_all_winrate = smoothed_winrate(hero_b, &ALL_RANK_BUCKETS)?;

    let prior_winrate =
        sigmoid(HERO_STRENGTH_WEIGHT * (logit(hero_a_all_winrate) - logit(hero_b_all_winrate)));
    let matchup_winrate = smooth_winrate(
        games_played,
        wins_for_a,
        prior_winrate,
        MATCHUP_PRIOR_STRENGTH,
    );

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

/// Calculates directional matchup win rate using only the in-memory database.
#[cfg(test)]
pub(crate) fn smoothed_winrate_counter_from_memory(
    hero_a: i32,
    hero_b: i32,
    rank_bucket: &[bool; 8],
    database: &InMemoryDatabase,
) -> Result<f64, String> {
    const ALL_RANK_BUCKETS: [bool; 8] = [true; 8];

    let Some(matchup) = database.hero_matchup(hero_a, hero_b) else {
        return Ok(0.5);
    };

    let hero_a_all_logit = logit(smoothed_winrate_from_memory(
        hero_a,
        &ALL_RANK_BUCKETS,
        database,
    )?);
    let hero_b_all_logit = logit(smoothed_winrate_from_memory(
        hero_b,
        &ALL_RANK_BUCKETS,
        database,
    )?);

    let (hero_a_rank_logit, hero_b_rank_logit) = if rank_bucket.iter().any(|selected| *selected) {
        (
            Some(logit(smoothed_winrate_from_memory(
                hero_a,
                rank_bucket,
                database,
            )?)),
            Some(logit(smoothed_winrate_from_memory(
                hero_b,
                rank_bucket,
                database,
            )?)),
        )
    } else {
        (None, None)
    };

    Ok(matchup_winrate_from_precomputed(
        matchup.games_played,
        matchup.wins_for_a,
        hero_a_all_logit,
        hero_b_all_logit,
        hero_a_rank_logit,
        hero_b_rank_logit,
    ))
}

/// Calculates directional matchup win rate from precomputed per-hero logits.
#[cfg(test)]
pub(crate) fn matchup_winrate_from_precomputed(
    games_played: i32,
    wins_for_a: i32,
    hero_a_all_logit: f64,
    hero_b_all_logit: f64,
    hero_a_rank_logit: Option<f64>,
    hero_b_rank_logit: Option<f64>,
) -> f64 {
    const HERO_STRENGTH_WEIGHT: f64 = 0.5;
    const MATCHUP_PRIOR_STRENGTH: f64 = 200.0;
    const RANK_ADJUSTMENT_WEIGHT: f64 = 0.5;

    let prior_winrate = sigmoid(HERO_STRENGTH_WEIGHT * (hero_a_all_logit - hero_b_all_logit));
    let matchup_winrate = smooth_winrate(
        f64::from(games_played),
        f64::from(wins_for_a),
        prior_winrate,
        MATCHUP_PRIOR_STRENGTH,
    );

    let (Some(hero_a_rank_logit), Some(hero_b_rank_logit)) = (hero_a_rank_logit, hero_b_rank_logit)
    else {
        return matchup_winrate;
    };

    let rank_adjustment =
        (hero_a_rank_logit - hero_a_all_logit) - (hero_b_rank_logit - hero_b_all_logit);

    sigmoid(logit(matchup_winrate) + RANK_ADJUSTMENT_WEIGHT * rank_adjustment)
}

fn pair_excess_residual(games_played: f64, wins: f64, combined_logit: f64) -> f64 {
    const BASELINE_LOGIT_WEIGHT: f64 = 1.0;
    const PAIR_PRIOR_STRENGTH: f64 = 200.0;

    let prior_winrate = sigmoid(BASELINE_LOGIT_WEIGHT * combined_logit);
    let smoothed_winrate = smooth_winrate(games_played, wins, prior_winrate, PAIR_PRIOR_STRENGTH);
    smoothed_winrate - prior_winrate
}

/// Calculates pure opposing counter residual relative to independent strength baseline.
pub(crate) fn counter_delta_from_precomputed(
    games_played: f64,
    wins_for_a: f64,
    hero_a_baseline_logit: f64,
    hero_b_baseline_logit: f64,
) -> f64 {
    pair_excess_residual(
        games_played,
        wins_for_a,
        hero_a_baseline_logit - hero_b_baseline_logit,
    )
}

/// Calculates excess allied synergy win rate relative to independent strength baseline.
pub(crate) fn synergy_delta_from_precomputed(
    games_played: f64,
    wins_together: f64,
    hero_a_baseline_logit: f64,
    hero_b_baseline_logit: f64,
) -> f64 {
    pair_excess_residual(
        games_played,
        wins_together,
        hero_a_baseline_logit + hero_b_baseline_logit,
    )
}

// *
pub fn sorted_smoothed_winrate_counter(
    hero_id: i32,
    rank_bucket: [bool; 8],
) -> Result<Vec<(i32, f64)>, rusqlite::Error> {
    let heroes = get_hero_ids()?;

    let mut result = Vec::new();

    for hero in heroes {
        match smoothed_winrate_counter(hero_id, hero, &rank_bucket) {
            Ok(winrate) => result.push((hero, winrate)),
            Err(_) => continue,
        }
    }

    result.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());

    Ok(result)
}

pub(crate) fn logit(probability: f64) -> f64 {
    const EPSILON: f64 = 1e-6;

    let probability = probability.clamp(EPSILON, 1.0 - EPSILON);
    (probability / (1.0 - probability)).ln()
}

fn sigmoid(value: f64) -> f64 {
    1.0 / (1.0 + (-value).exp())
}

// player hero pool winrate
pub fn player_hero_winrate(hero_id: i32, games: i32, win: i32, rank: i32) -> Result<f64, String> {
    const PLAYER_PRIOR_STRENGTH: f64 = 20.0;

    if !(0..=7).contains(&rank) {
        return Err("rank must be between 0 and 7".to_string());
    }
    if games < 0 {
        return Err("games cannot be negative".to_string());
    }
    if win < 0 {
        return Err("win cannot be negative".to_string());
    }
    if win > games {
        return Err("win cannot exceed games".to_string());
    }
    if games < MIN_PLAYER_HERO_GAMES {
        return Err(format!("games must be at least {MIN_PLAYER_HERO_GAMES}"));
    }

    let mut rank_bucket = [false; 8];
    rank_bucket[rank as usize] = true;

    let hero_rank_winrate =
        smoothed_winrate(hero_id, &rank_bucket).map_err(|error| error.to_string())?;

    Ok(smooth_winrate(
        f64::from(games),
        f64::from(win),
        hero_rank_winrate,
        PLAYER_PRIOR_STRENGTH,
    ))
}

pub fn sorted_hero_winrate(
    all_hero: Vec<OneHeroInPool>,
    rank: i32,
) -> Result<[Vec<(i32, f64)>; 3], String> {
    if !(0..=7).contains(&rank) {
        return Err("rank must be between 0 and 7".to_string());
    }

    let mut result: [Vec<(i32, f64)>; 3] = [Vec::new(), Vec::new(), Vec::new()];

    for hero in all_hero {
        // index = 0 is hero pool
        if hero.games < 0
            || hero.win < 0
            || hero.win > hero.games
            || hero.games >= MIN_PLAYER_HERO_GAMES
        {
            let winrate_hero_pool = player_hero_winrate(hero.hero_id, hero.games, hero.win, rank)?;
            result[0].push((hero.hero_id, winrate_hero_pool));
        }

        // index = 1 is favorite ally hero
        if hero.with_games < 0
            || hero.with_win < 0
            || hero.with_win > hero.with_games
            || hero.with_games >= MIN_PLAYER_HERO_GAMES
        {
            let winrate_favorite_ally =
                player_hero_winrate(hero.hero_id, hero.with_games, hero.with_win, rank)?;
            result[1].push((hero.hero_id, winrate_favorite_ally));
        }

        // index = 2 is "least favorite enemy hero
        if hero.against_games < 0
            || hero.against_win < 0
            || hero.against_win > hero.against_games
            || hero.against_games >= MIN_PLAYER_HERO_GAMES
        {
            let winrate_least_favorite_enemy =
                player_hero_winrate(hero.hero_id, hero.against_games, hero.against_win, rank)?;
            result[2].push((hero.hero_id, winrate_least_favorite_enemy));
        }
    }

    result[0].sort_by(|a, b| b.1.total_cmp(&a.1));
    result[1].sort_by(|a, b| b.1.total_cmp(&a.1));
    result[2].sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{
        calculate_smoothed_winrate, calculate_smoothed_winrate_meta, raw_winrate,
        raw_winrate_from_memory, smooth_winrate, smoothed_winrate, smoothed_winrate_counter,
        smoothed_winrate_counter_from_memory, smoothed_winrate_from_memory,
    };
    use crate::service::database::load_database_into_memory;

    #[test]
    fn meta_winrate_uses_neutral_prior() {
        assert_eq!(calculate_smoothed_winrate_meta(0, 0), 0.5);
        assert_eq!(calculate_smoothed_winrate_meta(100, 75), 0.625);
    }

    #[test]
    fn rank_winrate_uses_unselected_rank_as_prior() {
        let mut games = [0; 8];
        let mut wins = [0; 8];
        games[0] = 10;
        games[1] = 20;
        wins[0] = 8;
        wins[1] = 10;

        assert_eq!(
            calculate_smoothed_winrate(
                games,
                wins,
                &[true, false, false, false, false, false, false, false]
            ),
            Ok(58.0 / 110.0),
        );
    }

    #[test]
    fn smoothing_supports_other_priors_and_strengths() {
        assert_eq!(smooth_winrate(10.0, 8.0, 0.25, 20.0), 13.0 / 30.0);
        assert_eq!(smooth_winrate(10.0, 8.0, 0.25, 200.0), 58.0 / 210.0);
    }

    #[test]
    fn in_memory_calculations_match_sqlite_calculations() {
        let database = load_database_into_memory().expect("database cache should load");
        let hero_ids = database.hero_ids();
        assert!(hero_ids.len() >= 2);
        let rank_bucket = [true, false, true, false, true, false, true, false];

        for &hero_id in hero_ids.iter().take(3) {
            let raw_from_sqlite = raw_winrate(&hero_id, &rank_bucket).unwrap();
            let raw_from_memory =
                raw_winrate_from_memory(hero_id, &rank_bucket, &database).unwrap();
            assert_eq!(raw_from_memory, raw_from_sqlite);

            let smoothed_from_sqlite = smoothed_winrate(hero_id, &rank_bucket).unwrap();
            let smoothed_from_memory =
                smoothed_winrate_from_memory(hero_id, &rank_bucket, &database).unwrap();
            assert_eq!(smoothed_from_memory, smoothed_from_sqlite);
        }

        let hero_a = hero_ids[0];
        let hero_b = hero_ids[1];
        let counter_from_sqlite = smoothed_winrate_counter(hero_a, hero_b, &rank_bucket).unwrap();
        let counter_from_memory =
            smoothed_winrate_counter_from_memory(hero_a, hero_b, &rank_bucket, &database).unwrap();
        assert_eq!(counter_from_memory, counter_from_sqlite);
    }

    #[test]
    fn synergy_delta_vanishes_without_games_and_is_symmetric() {
        assert_eq!(super::synergy_delta_from_precomputed(0.0, 0.0, 0.2, -0.1), 0.0);

        let ab = super::synergy_delta_from_precomputed(1000.0, 600.0, 0.1, -0.05);
        let ba = super::synergy_delta_from_precomputed(1000.0, 600.0, -0.05, 0.1);
        assert!((ab - ba).abs() < 1e-12);
        assert!(ab > 0.0);
    }

    #[test]
    fn counter_delta_vanishes_without_games_and_is_antisymmetric() {
        assert_eq!(super::counter_delta_from_precomputed(0.0, 0.0, 0.2, -0.1), 0.0);

        let ab = super::counter_delta_from_precomputed(1000.0, 600.0, 0.1, -0.05);
        let ba = super::counter_delta_from_precomputed(1000.0, 400.0, -0.05, 0.1);
        assert!((ab + ba).abs() < 1e-12);
        assert!(ab > 0.0);
    }

    #[test]
    fn confidence_shrinkage_attenuates_low_pick_positive_edges_only() {
        let niche_good = super::confidence_adjusted_winrate(0.56, 10_000.0, 25_000.0);
        let meta_good = super::confidence_adjusted_winrate(0.56, 75_000.0, 25_000.0);
        assert!(niche_good > 0.5 && niche_good < meta_good && meta_good < 0.56);

        let weak = super::confidence_adjusted_winrate(0.42, 10_000.0, 25_000.0);
        assert_eq!(weak, 0.42);
    }
}
