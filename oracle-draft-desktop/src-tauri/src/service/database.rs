use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tauri::Manager;

use crate::service::hero_position::{
    assign_lineup_positions, log_relative_fits, position_probabilities_from_weeks,
    LineupPositionAssignment, UNKNOWN_LOG_POSITION_FITS, UNKNOWN_POSITION_PROFILE,
};

const DENSE_HERO_LOOKUP_LIMIT: usize = 512;
const DATABASE_FILE_NAME: &str = "database.db";

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS heroes(
    hero_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    localized_name TEXT NOT NULL,
    primary_attr TEXT NOT NULL,
    attack_type TEXT NOT NULL,
    legs INTEGER NOT NULL,
    roles JSON,
    base_health REAL NOT NULL,
    base_health_regen REAL NOT NULL,
    base_mana REAL NOT NULL,
    base_mana_regen REAL NOT NULL,
    base_armor REAL NOT NULL,
    base_mr REAL NOT NULL,
    base_attack_min REAL NOT NULL,
    base_attack_max REAL NOT NULL,
    base_str REAL NOT NULL,
    base_agi REAL NOT NULL,
    base_int REAL NOT NULL,
    str_gain REAL NOT NULL,
    agi_gain REAL NOT NULL,
    int_gain REAL NOT NULL,
    attack_range REAL NOT NULL,
    projectile_speed REAL NOT NULL,
    attack_rate REAL NOT NULL,
    base_attack_time REAL NOT NULL,
    attack_point REAL NOT NULL,
    move_speed REAL NOT NULL,
    turn_rate REAL,
    cm_enabled INTEGER NOT NULL,
    day_vision REAL NOT NULL,
    night_vision REAL NOT NULL,
    img TEXT NOT NULL DEFAULT '',
    icon TEXT NOT NULL DEFAULT '',
    PRIMARY KEY(hero_id)
);

CREATE TABLE IF NOT EXISTS hero_matchups(
    hero_a_id INTEGER NOT NULL,
    hero_b_id INTEGER NOT NULL,
    games_played INTEGER NOT NULL,
    wins_for_a INTEGER NOT NULL,
    raw_winrate REAL,
    CHECK(hero_b_id != hero_a_id),
    CHECK(games_played >= wins_for_a),
    CHECK(raw_winrate >= 0 AND raw_winrate <= 1),
    PRIMARY KEY(hero_a_id, hero_b_id)
);

CREATE TABLE IF NOT EXISTS hero_rank_stats(
    hero_id INTEGER NOT NULL,
    rank_bucket TEXT NOT NULL,
    pick_count INTEGER NOT NULL,
    win_count INTEGER NOT NULL,
    PRIMARY KEY(hero_id, rank_bucket)
);

CREATE TABLE IF NOT EXISTS hero_benchmarks(
    hero_id INTEGER NOT NULL,
    benchmark_key TEXT NOT NULL,
    percentile REAL NOT NULL,
    benchmark_value REAL NOT NULL,
    CHECK(percentile >= 0 AND percentile <= 1),
    PRIMARY KEY(hero_id, benchmark_key, percentile)
);

CREATE TABLE IF NOT EXISTS hero_position (
    hero_id INTEGER NOT NULL,
    week INTEGER NOT NULL,
    position INTEGER NOT NULL,
    value INTEGER,
    PRIMARY KEY (hero_id, week, position)
);

CREATE TABLE IF NOT EXISTS hero_synergies (
    hero_a_id INTEGER NOT NULL,
    hero_b_id INTEGER NOT NULL,
    games_played INTEGER NOT NULL,
    wins_for_a INTEGER NOT NULL,
    raw_winrate REAL,
    source_week INTEGER NOT NULL,
    rank_group TEXT NOT NULL,
    CHECK(hero_a_id != hero_b_id),
    CHECK(games_played >= wins_for_a),
    CHECK(raw_winrate >= 0 AND raw_winrate <= 1),
    PRIMARY KEY(hero_a_id, hero_b_id)
);
"#;

#[derive(Clone, Debug)]
struct RuntimePaths {
    database_path: PathBuf,
    api_cache_dir: PathBuf,
}

static RUNTIME_PATHS: OnceLock<RuntimePaths> = OnceLock::new();

#[cfg(any(debug_assertions, test))]
fn dev_workspace_root() -> Option<PathBuf> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

#[cfg(not(any(debug_assertions, test)))]
fn dev_workspace_root() -> Option<PathBuf> {
    None
}

fn ensure_database_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(SCHEMA_SQL)
}

fn prepare_packaged_database(
    db_path: &Path,
    seed_path: Option<&Path>,
) -> Result<(), String> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create database directory {:?}: {e}", parent))?;
    }

    let needs_seed = fs::metadata(db_path)
        .map(|metadata| metadata.len() == 0)
        .unwrap_or(true);

    if needs_seed {
        if let Some(seed) = seed_path.filter(|path| path.is_file()) {
            fs::copy(seed, db_path).map_err(|e| {
                format!(
                    "failed to copy bundled database from {:?} to {:?}: {e}",
                    seed, db_path
                )
            })?;
        }
    }

    let conn = Connection::open(db_path)
        .map_err(|e| format!("failed to open database {:?}: {e}", db_path))?;
    ensure_database_schema(&conn)
        .map_err(|e| format!("failed to initialize database schema in {:?}: {e}", db_path))
}

/// Initializes writable runtime paths for the SQLite database and API cache.
///
/// Debug builds reuse the workspace `sql/` and `api_data/` directories when
/// `sql/database.db` is present so local development and tests stay aligned,
/// while packaged release builds store writable state under the OS app data
/// and cache directories and seed `database.db` from bundled resources.
pub(crate) fn init_runtime_paths(app: &tauri::AppHandle) -> Result<(), String> {
    if RUNTIME_PATHS.get().is_some() {
        return Ok(());
    }

    let paths = if cfg!(debug_assertions) {
        if let Some(workspace_root) = dev_workspace_root() {
            let dev_db = workspace_root.join("sql").join(DATABASE_FILE_NAME);
            if dev_db.is_file() {
                let conn = Connection::open(&dev_db)
                    .map_err(|e| format!("failed to open workspace database {:?}: {e}", dev_db))?;
                ensure_database_schema(&conn)
                    .map_err(|e| format!("failed to verify workspace database schema: {e}"))?;
                Some(RuntimePaths {
                    database_path: dev_db,
                    api_cache_dir: workspace_root.join("api_data"),
                })
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let paths = match paths {
        Some(paths) => paths,
        None => {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("failed to resolve app data directory: {e}"))?;
            let db_path = app_data_dir.join(DATABASE_FILE_NAME);
            let bundled_seed = app
                .path()
                .resolve(DATABASE_FILE_NAME, tauri::path::BaseDirectory::Resource)
                .ok();
            prepare_packaged_database(&db_path, bundled_seed.as_deref())?;

            let cache_base = app
                .path()
                .app_cache_dir()
                .unwrap_or_else(|_| app_data_dir.clone());
            RuntimePaths {
                database_path: db_path,
                api_cache_dir: cache_base.join("api_data"),
            }
        }
    };

    let _ = RUNTIME_PATHS.set(paths);
    Ok(())
}

pub(crate) fn try_database_path() -> Result<PathBuf, String> {
    if let Some(paths) = RUNTIME_PATHS.get() {
        return Ok(paths.database_path.clone());
    }

    if let Some(workspace_root) = dev_workspace_root() {
        return Ok(workspace_root.join("sql").join(DATABASE_FILE_NAME));
    }

    Err("runtime database path is not initialized".to_string())
}

pub(crate) fn api_cache_root() -> Result<PathBuf, String> {
    if let Some(paths) = RUNTIME_PATHS.get() {
        return Ok(paths.api_cache_dir.clone());
    }

    if let Some(workspace_root) = dev_workspace_root() {
        return Ok(workspace_root.join("api_data"));
    }

    Err("runtime API cache path is not initialized".to_string())
}

pub(crate) fn open_writable_database() -> Result<Connection, String> {
    let db_path = try_database_path()?;
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create database directory {:?}: {e}", parent))?;
    }
    let conn = Connection::open(&db_path)
        .map_err(|e| format!("failed to open database {:?}: {e}", db_path))?;
    ensure_database_schema(&conn)
        .map_err(|e| format!("failed to ensure database schema: {e}"))?;
    Ok(conn)
}

pub fn database_path() -> PathBuf {
    try_database_path().unwrap_or_else(|_| PathBuf::from(DATABASE_FILE_NAME))
}

/// Rank and matchup data used repeatedly by the BP recommendation hot path.
///
/// The cache is immutable after construction, so it can be shared cheaply by
/// live drafts and MCTS snapshots through an `Arc`.
#[derive(Clone, Debug)]
pub(crate) struct InMemoryDatabase {
    hero_ids: Vec<i32>,
    hero_index_lookup: Vec<Option<usize>>,
    extra_hero_indices: HashMap<i32, usize>,
    hero_rank_stats: HashMap<i32, HeroRankStats>,
    hero_matchups: HashMap<(i32, i32), HeroMatchupStats>,
    hero_synergies: HashMap<(i32, i32), HeroMatchupStats>,
    hero_positions: HashMap<i32, [f64; 5]>,
    hero_log_position_fits: Vec<[f64; 5]>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HeroRankStats {
    pub(crate) pick_counts: [i32; 8],
    pub(crate) win_counts: [i32; 8],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct HeroMatchupStats {
    pub(crate) games_played: i32,
    pub(crate) wins_for_a: i32,
}

impl InMemoryDatabase {
    pub(crate) fn hero_ids(&self) -> &[i32] {
        &self.hero_ids
    }

    pub(crate) fn hero_index(&self, hero_id: i32) -> Option<usize> {
        if let Ok(raw_id) = usize::try_from(hero_id) {
            if let Some(&index) = self.hero_index_lookup.get(raw_id) {
                return index;
            }
        }
        self.extra_hero_indices.get(&hero_id).copied()
    }

    pub(crate) fn hero_rank_stats(&self, hero_id: i32) -> Option<&HeroRankStats> {
        self.hero_rank_stats.get(&hero_id)
    }

    #[cfg(test)]
    pub(crate) fn hero_matchup(&self, hero_a: i32, hero_b: i32) -> Option<&HeroMatchupStats> {
        self.hero_matchups.get(&(hero_a, hero_b))
    }

    /// Returns symmetrized `(games_played, wins_for_a)` for `hero_a` facing `hero_b`.
    ///
    /// Combining the forward row with the complement of the reverse row preserves
    /// sample size while eliminating per-hero STRATZ sampling asymmetry.
    pub(crate) fn hero_matchup_counts(&self, hero_a: i32, hero_b: i32) -> Option<(f64, f64)> {
        symmetrize_pair_counts(
            self.hero_matchups.get(&(hero_a, hero_b)),
            self.hero_matchups.get(&(hero_b, hero_a)),
            false,
        )
    }

    /// Returns symmetrized `(games_played, wins_together)` for two allied heroes.
    ///
    /// Averaging both stored directions preserves the real-world sample size
    /// while removing slight per-hero query asymmetries from STRATZ.
    pub(crate) fn hero_synergy_counts(&self, hero_a: i32, hero_b: i32) -> Option<(f64, f64)> {
        symmetrize_pair_counts(
            self.hero_synergies.get(&(hero_a, hero_b)),
            self.hero_synergies.get(&(hero_b, hero_a)),
            true,
        )
    }

    pub(crate) fn hero_position(&self, hero_id: i32) -> [f64; 5] {
        self.hero_positions
            .get(&hero_id)
            .copied()
            .unwrap_or(UNKNOWN_POSITION_PROFILE)
    }

    pub(crate) fn hero_position_map(&self) -> &HashMap<i32, [f64; 5]> {
        &self.hero_positions
    }

    pub(crate) fn assign_lineup_positions(
        &self,
        hero_ids: &[i32],
    ) -> Result<LineupPositionAssignment, String> {
        if hero_ids.len() > 5 {
            return Err("A lineup cannot contain more than five heroes.".to_string());
        }
        let mut heroes = Vec::with_capacity(hero_ids.len());
        for &hero_id in hero_ids {
            heroes.push((hero_id, self.hero_position(hero_id)));
        }
        assign_lineup_positions(&heroes)
    }

    pub(crate) fn hero_log_position_fits(&self, hero_id: i32) -> [f64; 5] {
        self.hero_index(hero_id)
            .and_then(|index| self.hero_log_position_fits.get(index).copied())
            .unwrap_or(UNKNOWN_LOG_POSITION_FITS)
    }
}

/// Loads every database row needed by BP recommendation into typed maps.
///
/// This is the only SQLite access required by a `BpPool`: later hero strength
/// and matchup calculations read this immutable cache instead of reopening the
/// database for every candidate and every opposing hero.
pub(crate) fn load_database_into_memory() -> Result<InMemoryDatabase, rusqlite::Error> {
    let conn = Connection::open(database_path())?;

    let hero_ids = {
        let mut stmt = conn.prepare("SELECT hero_id FROM heroes ORDER BY hero_id")?;
        let rows = stmt.query_map([], |row| row.get::<_, i32>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    let hero_rank_stats = {
        let mut stmt = conn.prepare(
            "SELECT hero_id, CAST(rank_bucket AS INTEGER), pick_count, win_count
             FROM hero_rank_stats",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i32>(0)?,
                row.get::<_, i32>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, i32>(3)?,
            ))
        })?;
        let mut stats = HashMap::<i32, HeroRankStats>::new();

        for row in rows {
            let (hero_id, rank_bucket, pick_count, win_count) = row?;
            let Some(index) = usize::try_from(rank_bucket)
                .ok()
                .and_then(|rank| rank.checked_sub(1))
                .filter(|index| *index < 8)
            else {
                return Err(rusqlite::Error::InvalidQuery);
            };
            let hero_stats = stats.entry(hero_id).or_default();
            hero_stats.pick_counts[index] = pick_count;
            hero_stats.win_counts[index] = win_count;
        }

        stats
    };

    let hero_matchups = load_hero_pair_stats(&conn, "hero_matchups", true)?;
    let hero_synergies = load_hero_pair_stats(&conn, "hero_synergies", false)?;

    let hero_positions: HashMap<i32, [f64; 5]> = {
        let mut stmt = conn.prepare(
            "SELECT hero_id, week, position, value
             FROM hero_position
             ORDER BY hero_id, week, position",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i32>(0)?,
                row.get::<_, i32>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, i32>(3)?,
            ))
        })?;
        let mut histories: HashMap<i32, BTreeMap<i32, [i32; 6]>> = HashMap::new();

        for row in rows {
            let (hero_id, week, position, value) = row?;
            if !(0..=5).contains(&position) {
                continue;
            }
            histories
                .entry(hero_id)
                .or_default()
                .entry(week)
                .or_insert([0; 6])[position as usize] = value;
        }

        histories
            .into_iter()
            .filter_map(|(hero_id, weeks)| {
                let weeks: Vec<_> = weeks.into_values().collect();
                position_probabilities_from_weeks(&weeks)
                    .map(|probabilities| (hero_id, probabilities))
            })
            .collect()
    };

    let dense_len = hero_ids
        .iter()
        .filter_map(|&id| usize::try_from(id).ok())
        .filter(|&id| id < DENSE_HERO_LOOKUP_LIMIT)
        .max()
        .map_or(0, |max_id| max_id + 1);
    let mut hero_index_lookup = vec![None; dense_len];
    let mut extra_hero_indices = HashMap::new();
    let mut hero_log_position_fits = vec![UNKNOWN_LOG_POSITION_FITS; hero_ids.len()];

    for (index, &hero_id) in hero_ids.iter().enumerate() {
        if let Ok(raw_id) = usize::try_from(hero_id) {
            if raw_id < dense_len {
                hero_index_lookup[raw_id] = Some(index);
            } else {
                extra_hero_indices.insert(hero_id, index);
            }
        } else {
            extra_hero_indices.insert(hero_id, index);
        }

        if let Some(profile) = hero_positions.get(&hero_id) {
            hero_log_position_fits[index] =
                log_relative_fits(profile).map_err(|_| rusqlite::Error::InvalidQuery)?;
        }
    }

    Ok(InMemoryDatabase {
        hero_ids,
        hero_index_lookup,
        extra_hero_indices,
        hero_rank_stats,
        hero_matchups,
        hero_synergies,
        hero_positions,
        hero_log_position_fits,
    })
}

fn load_hero_pair_stats(
    conn: &Connection,
    table_name: &str,
    required: bool,
) -> Result<HashMap<(i32, i32), HeroMatchupStats>, rusqlite::Error> {
    if !required {
        let exists: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table_name],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Ok(HashMap::new());
        }
    }

    let query = format!(
        "SELECT hero_a_id, hero_b_id, games_played, wins_for_a FROM {table_name}"
    );
    let mut stmt = conn.prepare(&query)?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i32>(0)?,
            row.get::<_, i32>(1)?,
            HeroMatchupStats {
                games_played: row.get(2)?,
                wins_for_a: row.get(3)?,
            },
        ))
    })?;
    let mut pair_stats = HashMap::new();
    for row in rows {
        let (hero_a, hero_b, stats) = row?;
        pair_stats.insert((hero_a, hero_b), stats);
    }
    Ok(pair_stats)
}

fn symmetrize_pair_counts(
    forward: Option<&HeroMatchupStats>,
    reverse: Option<&HeroMatchupStats>,
    reverse_same_perspective: bool,
) -> Option<(f64, f64)> {
    let reverse_wins = |stats: &HeroMatchupStats| {
        if reverse_same_perspective {
            f64::from(stats.wins_for_a)
        } else {
            f64::from(stats.games_played - stats.wins_for_a)
        }
    };

    match (forward, reverse) {
        (Some(f), Some(r)) => Some((
            0.5 * (f64::from(f.games_played) + f64::from(r.games_played)),
            0.5 * (f64::from(f.wins_for_a) + reverse_wins(r)),
        )),
        (Some(f), None) => Some((f64::from(f.games_played), f64::from(f.wins_for_a))),
        (None, Some(r)) => Some((f64::from(r.games_played), reverse_wins(r))),
        (None, None) => None,
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeroInfo {
    pub hero_id: i32,
    pub localized_name: String,
    pub primary_attr: String,
    pub attack_type: String,
    pub img: String,
    pub icon: String,
}

// hero_matchups

pub fn get_games_played(hero_a: i32, hero_b: i32) -> Result<i32, rusqlite::Error> {
    if hero_a == hero_b {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }

    let path_database = database_path();

    let conn = Connection::open(path_database)?;

    let mut stmt = conn.prepare(
        "SELECT games_played FROM hero_matchups
        WHERE hero_a_id = ?1 AND hero_b_id = ?2",
    )?;

    let games_played = stmt.query_row([hero_a, hero_b], |row| row.get::<_, i32>(0))?;

    return Ok(games_played);
}

pub fn get_wins_for_a(hero_a: i32, hero_b: i32) -> Result<i32, rusqlite::Error> {
    if hero_a == hero_b {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }

    let path_database = database_path();

    let conn = Connection::open(path_database)?;

    let mut stmt = conn.prepare(
        "SELECT wins_for_a FROM hero_matchups
        WHERE hero_a_id = ?1 AND hero_b_id = ?2",
    )?;

    let wins_for_a = stmt.query_row((hero_a, hero_b), |row| row.get::<_, i32>(0))?;

    return Ok(wins_for_a);
}

// hero_rank_stats

pub fn get_pick_count(hero_id: i32) -> Result<[i32; 8], rusqlite::Error> {
    let path_database = database_path();

    let conn = Connection::open(path_database)?;

    let mut stmt = conn.prepare(
        "
    SELECT pick_count FROM hero_rank_stats WHERE hero_id = ?1
    ORDER BY CAST(rank_bucket AS INTEGER)
    ",
    )?;

    let rows = stmt.query_map((hero_id,), |row| row.get::<_, i32>(0))?;

    let mut result = [0; 8];

    let mut index = 0;

    for row in rows {
        let value = row?;
        result[index] = value;
        index += 1;
    }

    return Ok(result);
}

pub fn get_win_count(hero_id: i32) -> Result<[i32; 8], rusqlite::Error> {
    let path_database = database_path();

    let conn = Connection::open(path_database)?;

    let mut stmt = conn.prepare(
        "
    SELECT win_count FROM hero_rank_stats WHERE hero_id = ?1
    ORDER BY CAST(rank_bucket AS INTEGER)
    ",
    )?;

    let rows = stmt.query_map((hero_id,), |row| row.get::<_, i32>(0))?;

    let mut result = [0; 8];

    let mut index = 0;

    for row in rows {
        let value = row?;
        result[index] = value;
        index += 1;
    }

    return Ok(result);
}

// heroes

pub fn get_hero_ids() -> Result<Vec<i32>, rusqlite::Error> {
    let path_database = database_path();

    let conn = Connection::open(path_database)?;

    let mut stmt = conn.prepare(
        "
    SELECT hero_id FROM heroes
    ",
    )?;

    let rows = stmt.query_map((), |row| row.get::<_, i32>(0))?;

    let mut result = Vec::new();

    for row in rows {
        result.push(row?);
    }

    Ok(result)
}

pub fn get_all_hero_info() -> Result<Vec<HeroInfo>, rusqlite::Error> {
    let path_database = database_path();

    let conn = Connection::open(path_database)?;
    let mut stmt = conn.prepare(
        "SELECT hero_id, localized_name, primary_attr, attack_type, img, icon
         FROM heroes
         ORDER BY hero_id",
    )?;

    let rows = stmt.query_map((), |row| {
        Ok(HeroInfo {
            hero_id: row.get(0)?,
            localized_name: row.get(1)?,
            primary_attr: row.get(2)?,
            attack_type: row.get(3)?,
            img: row.get(4)?,
            icon: row.get(5)?,
        })
    })?;

    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaded_hero_position_profiles_are_probability_distributions() {
        let database = load_database_into_memory().unwrap();
        assert!(!database.hero_positions.is_empty());
        assert_eq!(database.hero_positions.len(), database.hero_ids.len());

        for (hero_id, probabilities) in &database.hero_positions {
            assert!(probabilities
                .iter()
                .all(|probability| probability.is_finite() && *probability >= 0.0));
            assert!(
                (probabilities.iter().sum::<f64>() - 1.0).abs() < 1e-9,
                "hero {hero_id} position probabilities do not sum to one"
            );
        }
    }

    #[test]
    fn assigns_positions_for_known_five_hero_lineup() {
        let database = load_database_into_memory().unwrap();
        // Deliberately pass reversed role order: Grimstroke(121), Nyx(88),
        // Dawnbreaker(135), Outworld Destroyer(76), Spectre(67).
        let assignment = database
            .assign_lineup_positions(&[121, 88, 135, 76, 67])
            .unwrap();
        assert_eq!(
            assignment.positions,
            [Some(67), Some(76), Some(135), Some(88), Some(121)]
        );
        assert!(assignment.score > 0.9);
    }

    #[test]
    fn hero_synergy_counts_are_loaded_and_symmetrized() {
        let database = load_database_into_memory().unwrap();
        let hero_ids = database.hero_ids();
        assert!(hero_ids.len() >= 2);

        let hero_a = hero_ids[0];
        let hero_b = hero_ids[1];
        let forward = database.hero_synergy_counts(hero_a, hero_b).unwrap();
        let reverse = database.hero_synergy_counts(hero_b, hero_a).unwrap();

        assert!(forward.0 > 0.0);
        assert_eq!(forward, reverse);

        let m_forward = database.hero_matchup_counts(hero_a, hero_b).unwrap();
        let m_reverse = database.hero_matchup_counts(hero_b, hero_a).unwrap();
        assert!(m_forward.0 > 0.0);
        assert!((m_forward.0 - m_reverse.0).abs() < 1e-12);
        assert!((m_forward.1 + m_reverse.1 - m_forward.0).abs() < 1e-12);
    }

    #[test]
    fn prepare_packaged_database_creates_schema_without_seed() {
        let temp_dir = std::env::temp_dir().join(format!(
            "oracle_draft_db_schema_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        let db_path = temp_dir.join("nested").join("database.db");

        prepare_packaged_database(&db_path, None).unwrap();

        let conn = Connection::open(&db_path).unwrap();
        for table in [
            "heroes",
            "hero_matchups",
            "hero_rank_stats",
            "hero_benchmarks",
            "hero_position",
            "hero_synergies",
        ] {
            let exists: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(exists, 1, "missing table {table}");
        }

        drop(conn);
        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn prepare_packaged_database_seeds_missing_db_and_preserves_existing() {
        let temp_dir = std::env::temp_dir().join(format!(
            "oracle_draft_db_seed_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        let seed_path = temp_dir.join("seed.db");
        {
            let seed_conn = Connection::open(&seed_path).unwrap();
            ensure_database_schema(&seed_conn).unwrap();
            seed_conn
                .execute(
                    "INSERT INTO hero_rank_stats (hero_id, rank_bucket, pick_count, win_count) VALUES (1, '1', 100, 55)",
                    [],
                )
                .unwrap();
        }

        let target_path = temp_dir.join("app_data").join("database.db");
        prepare_packaged_database(&target_path, Some(&seed_path)).unwrap();

        {
            let target_conn = Connection::open(&target_path).unwrap();
            let picks: i64 = target_conn
                .query_row(
                    "SELECT pick_count FROM hero_rank_stats WHERE hero_id = 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(picks, 100);

            target_conn
                .execute(
                    "UPDATE hero_rank_stats SET pick_count = 250 WHERE hero_id = 1",
                    [],
                )
                .unwrap();
        }

        // Re-running must keep user's updated database instead of overwriting with the seed.
        prepare_packaged_database(&target_path, Some(&seed_path)).unwrap();
        let target_conn = Connection::open(&target_path).unwrap();
        let picks_after: i64 = target_conn
            .query_row(
                "SELECT pick_count FROM hero_rank_stats WHERE hero_id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(picks_after, 250);

        drop(target_conn);
        let _ = fs::remove_dir_all(&temp_dir);
    }
}
