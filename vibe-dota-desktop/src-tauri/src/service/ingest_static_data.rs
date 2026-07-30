use std::{
    collections::HashMap,
    fs::File,
    io::{BufReader, BufWriter},
    path::{Path, PathBuf},
    time::Duration,
};

use reqwest::{Client, RequestBuilder};
use rusqlite::{params, Connection, Transaction};
use serde_json::Value;

const HEROES_URL: &str = "https://api.opendota.com/api/heroes";
const HERO_STATS_URL: &str = "https://api.opendota.com/api/heroStats";
const BENCHMARKS_URL: &str = "https://api.opendota.com/api/benchmarks";
const API_REQUEST_TIMEOUT_SECS: u64 = 30;

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestProgress {
    pub phase: String,
    pub completed: usize,
    pub total: usize,
    pub message: String,
}

struct IngestProgressTracker<F>
where
    F: FnMut(IngestProgress) + Send,
{
    completed: usize,
    total: usize,
    emit_progress: F,
}

impl<F> IngestProgressTracker<F>
where
    F: FnMut(IngestProgress) + Send,
{
    fn new(total: usize, emit_progress: F) -> Self {
        Self {
            completed: 0,
            total,
            emit_progress,
        }
    }

    fn emit(&mut self, phase: &str, message: impl Into<String>) {
        (self.emit_progress)(IngestProgress {
            phase: phase.to_string(),
            completed: self.completed,
            total: self.total,
            message: message.into(),
        });
    }

    fn complete_api_file(&mut self, message: impl Into<String>) {
        self.completed += 1;
        self.emit("api_cache", message);
    }
}

pub async fn run_full_ingest() -> Result<(), String> {
    run_full_ingest_with_progress(|_| {}).await
}

pub async fn run_full_ingest_with_progress<F>(mut emit_progress: F) -> Result<(), String>
where
    F: FnMut(IngestProgress) + Send,
{
    emit_progress(IngestProgress {
        phase: "starting".to_string(),
        completed: 0,
        total: 0,
        message: "Starting static data update...".to_string(),
    });

    let mut progress = IngestProgressTracker::new(estimated_api_cache_total(), emit_progress);

    progress.emit("api_cache", "Preparing API data cache...");
    fetch_all_to_cache(&mut progress).await?;

    progress.emit("database", "Writing API data into database...");

    let heroes = load_cached_array(&heroes_cache_path(), "heroes cache")?;
    let hero_stats = load_cached_array(&hero_stats_cache_path(), "heroStats cache")?;

    let db_path = database_path()?;
    let mut con = Connection::open(db_path).map_err(|e| e.to_string())?;
    let tx = con.transaction().map_err(|e| e.to_string())?;

    ingest_heroes(&tx, &heroes, &hero_stats)?;
    ingest_hero_rank_stats(&tx, &hero_stats)?;
    ingest_all_hero_matchups(&tx, &heroes)?;
    ingest_all_hero_benchmarks(&tx, &heroes)?;

    tx.commit().map_err(|e| e.to_string())?;
    clear_static_data_cache()?;
    progress.emit("complete", "Update completed.");
    Ok(())
}

async fn fetch_all_to_cache<F>(progress: &mut IngestProgressTracker<F>) -> Result<(), String>
where
    F: FnMut(IngestProgress) + Send,
{
    let client = build_http_client()?;

    progress.emit("api_cache", "Fetching heroes.json...");
    ensure_json_cache(client.get(HEROES_URL), &heroes_cache_path(), "heroes").await?;
    progress.complete_api_file("API data cache ready: heroes.json");

    progress.emit("api_cache", "Fetching hero_stats.json...");
    ensure_json_cache(
        client.get(HERO_STATS_URL),
        &hero_stats_cache_path(),
        "heroStats",
    )
    .await?;
    progress.complete_api_file("API data cache ready: hero_stats.json");

    let heroes = load_cached_array(&heroes_cache_path(), "heroes cache")?;

    for (index, hero) in heroes.iter().enumerate() {
        let hero_id = required_i64(hero, "id")?;
        let hero_number = index + 1;
        let hero_total = heroes.len();

        progress.emit(
            "api_cache",
            format!("Fetching matchup {hero_number}/{hero_total}..."),
        );
        ensure_json_cache(
            client.get(format!(
                "https://api.opendota.com/api/heroes/{hero_id}/matchups"
            )),
            &hero_matchup_cache_path(hero_id),
            "hero matchups",
        )
        .await?;
        progress.complete_api_file(format!(
            "API data cache ready: matchup {hero_number}/{hero_total}"
        ));

        progress.emit(
            "api_cache",
            format!("Fetching benchmark {hero_number}/{hero_total}..."),
        );
        ensure_json_cache(
            client
                .get(BENCHMARKS_URL)
                .query(&[("hero_id", hero_id.to_string())]),
            &hero_benchmarks_cache_path(hero_id),
            "hero benchmarks",
        )
        .await?;
        progress.complete_api_file(format!(
            "API data cache ready: benchmark {hero_number}/{hero_total}"
        ));
    }

    Ok(())
}

fn build_http_client() -> Result<Client, String> {
    Client::builder()
        .timeout(Duration::from_secs(API_REQUEST_TIMEOUT_SECS))
        .build()
        .map_err(|e| format!("failed to build API client: {e}"))
}

fn estimated_api_cache_total() -> usize {
    2 + 2 * current_database_hero_count().unwrap_or(0)
}

fn current_database_hero_count() -> Result<usize, String> {
    let db_path = database_path()?;

    if !db_path.exists() {
        return Ok(0);
    }

    let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM heroes", [], |row| row.get(0))
        .unwrap_or(0);

    Ok(count.max(0) as usize)
}

fn clear_static_data_cache() -> Result<(), String> {
    remove_file_if_exists(&heroes_cache_path())?;
    remove_file_if_exists(&hero_stats_cache_path())?;
    clear_directory(&hero_matchups_dir())?;
    clear_directory(&hero_benchmarks_dir())?;
    Ok(())
}

fn workspace_root() -> Result<PathBuf, String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "failed to resolve workspace root".to_string())
}

fn api_data_root() -> Result<PathBuf, String> {
    Ok(workspace_root()?.join("api_data"))
}

fn database_path() -> Result<PathBuf, String> {
    Ok(workspace_root()?.join("sql").join("database.db"))
}

fn heroes_cache_path() -> PathBuf {
    api_data_root().unwrap().join("heroes.json")
}

fn hero_stats_cache_path() -> PathBuf {
    api_data_root().unwrap().join("hero_stats.json")
}

fn hero_matchups_dir() -> PathBuf {
    api_data_root().unwrap().join("matchups")
}

fn hero_matchup_cache_path(hero_id: i64) -> PathBuf {
    hero_matchups_dir().join(format!("{hero_id}.json"))
}

fn hero_benchmarks_dir() -> PathBuf {
    api_data_root().unwrap().join("hero_benchmarks")
}

fn hero_benchmarks_cache_path(hero_id: i64) -> PathBuf {
    hero_benchmarks_dir().join(format!("{hero_id}_benchmarks.json"))
}

async fn fetch_json_to_cache(
    request: RequestBuilder,
    cache_path: &Path,
    label: &str,
) -> Result<(), String> {
    let payload = fetch_value(request, label).await?;
    write_json(cache_path, &payload, label)
}

async fn ensure_json_cache(
    request: RequestBuilder,
    cache_path: &Path,
    label: &str,
) -> Result<(), String> {
    if cache_path.exists() {
        return Ok(());
    }

    fetch_json_to_cache(request, cache_path, label).await
}

async fn fetch_value(request: RequestBuilder, label: &str) -> Result<Value, String> {
    request
        .send()
        .await
        .map_err(|e| format!("failed to fetch {label}: {e}"))?
        .error_for_status()
        .map_err(|e| format!("failed to fetch {label}: {e}"))?
        .json::<Value>()
        .await
        .map_err(|e| format!("failed to parse {label}: {e}"))
}

fn write_json(path: &Path, payload: &Value, label: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create cache directory for {label}: {e}"))?;
    }

    let file =
        File::create(path).map_err(|e| format!("failed to create cache file for {label}: {e}"))?;
    let writer = BufWriter::new(file);

    serde_json::to_writer(writer, payload)
        .map_err(|e| format!("failed to write cache file for {label}: {e}"))
}

fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| format!("failed to remove {:?}: {e}", path))?;
    }

    Ok(())
}

fn clear_directory(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }

    for entry in std::fs::read_dir(path).map_err(|e| format!("failed to read {:?}: {e}", path))? {
        let entry = entry.map_err(|e| format!("failed to read entry in {:?}: {e}", path))?;
        let child_path = entry.path();

        if child_path.is_dir() {
            std::fs::remove_dir_all(&child_path)
                .map_err(|e| format!("failed to remove directory {:?}: {e}", child_path))?;
        } else {
            std::fs::remove_file(&child_path)
                .map_err(|e| format!("failed to remove file {:?}: {e}", child_path))?;
        }
    }

    Ok(())
}

fn load_cached_value(path: &Path, label: &str) -> Result<Value, String> {
    let file = File::open(path).map_err(|e| format!("failed to open {label}: {e}"))?;
    let reader = BufReader::new(file);

    serde_json::from_reader(reader).map_err(|e| format!("failed to parse {label}: {e}"))
}

fn load_cached_array(path: &Path, label: &str) -> Result<Vec<Value>, String> {
    load_cached_value(path, label)?
        .as_array()
        .cloned()
        .ok_or_else(|| format!("{label} is not an array"))
}

fn build_stats_by_id<'a>(hero_stats: &'a [Value]) -> Result<HashMap<i64, &'a Value>, String> {
    let mut stats_by_id = HashMap::new();

    for stat in hero_stats {
        stats_by_id.insert(required_i64(stat, "id")?, stat);
    }

    Ok(stats_by_id)
}

fn ingest_heroes(
    tx: &Transaction<'_>,
    heroes: &[Value],
    hero_stats: &[Value],
) -> Result<(), String> {
    let stats_by_id = build_stats_by_id(hero_stats)?;
    let mut stmt = tx
        .prepare(
            r#"
            INSERT OR REPLACE INTO heroes
            (
                hero_id, name, localized_name, primary_attr,
                attack_type, legs, roles, base_health, base_health_regen,
                base_mana, base_mana_regen, base_armor,
                base_mr, base_attack_min, base_attack_max,
                base_str, base_agi, base_int, str_gain, agi_gain,
                int_gain, attack_range, projectile_speed,
                attack_rate, base_attack_time, attack_point,
                move_speed, turn_rate, cm_enabled,
                day_vision, night_vision
            )
            VALUES(
                ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
            )
            "#,
        )
        .map_err(|e| e.to_string())?;

    for hero in heroes {
        let hero_id = required_i64(hero, "id")?;
        let hero_stat = stats_by_id
            .get(&hero_id)
            .ok_or_else(|| format!("missing heroStats row for hero_id={hero_id}"))?;
        let roles = serde_json::to_string(required_value(hero, "roles")?)
            .map_err(|e| format!("failed to serialize roles for hero_id={hero_id}: {e}"))?;

        stmt.execute(params![
            hero_id,
            required_str(hero, "name")?,
            required_str(hero, "localized_name")?,
            required_str(hero, "primary_attr")?,
            required_str(hero, "attack_type")?,
            required_i64(hero, "legs")?,
            roles,
            required_f64(hero_stat, "base_health")?,
            required_f64(hero_stat, "base_health_regen")?,
            required_f64(hero_stat, "base_mana")?,
            required_f64(hero_stat, "base_mana_regen")?,
            required_f64(hero_stat, "base_armor")?,
            required_f64(hero_stat, "base_mr")?,
            required_f64(hero_stat, "base_attack_min")?,
            required_f64(hero_stat, "base_attack_max")?,
            required_f64(hero_stat, "base_str")?,
            required_f64(hero_stat, "base_agi")?,
            required_f64(hero_stat, "base_int")?,
            required_f64(hero_stat, "str_gain")?,
            required_f64(hero_stat, "agi_gain")?,
            required_f64(hero_stat, "int_gain")?,
            required_f64(hero_stat, "attack_range")?,
            required_f64(hero_stat, "projectile_speed")?,
            required_f64(hero_stat, "attack_rate")?,
            required_f64(hero_stat, "base_attack_time")?,
            required_f64(hero_stat, "attack_point")?,
            required_f64(hero_stat, "move_speed")?,
            optional_f64(hero_stat, "turn_rate"),
            required_bool_i64(hero_stat, "cm_enabled")?,
            required_f64(hero_stat, "day_vision")?,
            required_f64(hero_stat, "night_vision")?,
        ])
        .map_err(|e| e.to_string())?;
    }

    Ok(())
}

fn ingest_hero_rank_stats(tx: &Transaction<'_>, hero_stats: &[Value]) -> Result<(), String> {
    let mut stmt = tx
        .prepare(
            r#"
            INSERT OR REPLACE INTO hero_rank_stats
            (
                hero_id, rank_bucket, pick_count, win_count
            )
            VALUES(?, ?, ?, ?)
            "#,
        )
        .map_err(|e| e.to_string())?;

    for stat in hero_stats {
        let hero_id = required_i64(stat, "id")?;

        for rank in 1..=8 {
            stmt.execute(params![
                hero_id,
                rank.to_string(),
                required_i64(stat, &format!("{rank}_pick"))?,
                required_i64(stat, &format!("{rank}_win"))?,
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

fn ingest_all_hero_matchups(tx: &Transaction<'_>, heroes: &[Value]) -> Result<(), String> {
    for hero in heroes {
        let hero_id = required_i64(hero, "id")?;
        let matchups =
            load_cached_array(&hero_matchup_cache_path(hero_id), "hero matchup cache")?;
        ingest_hero_matchups(tx, hero_id, &matchups)?;
    }

    Ok(())
}

fn ingest_hero_matchups(
    tx: &Transaction<'_>,
    hero_a_id: i64,
    matchups: &[Value],
) -> Result<(), String> {
    let mut stmt = tx
        .prepare(
            r#"
            INSERT OR REPLACE INTO hero_matchups
            (
                hero_a_id, hero_b_id, games_played,
                wins_for_a, raw_winrate
            )
            VALUES(?, ?, ?, ?, ?)
            "#,
        )
        .map_err(|e| e.to_string())?;

    for matchup in matchups {
        let games_played = required_i64(matchup, "games_played")?;
        let wins_for_a = required_i64(matchup, "wins")?;
        let raw_winrate = if games_played == 0 {
            None
        } else {
            Some(wins_for_a as f64 / games_played as f64)
        };

        stmt.execute(params![
            hero_a_id,
            required_i64(matchup, "hero_id")?,
            games_played,
            wins_for_a,
            raw_winrate,
        ])
        .map_err(|e| e.to_string())?;
    }

    Ok(())
}

fn ingest_all_hero_benchmarks(tx: &Transaction<'_>, heroes: &[Value]) -> Result<(), String> {
    for hero in heroes {
        let hero_id = required_i64(hero, "id")?;
        let benchmarks =
            load_cached_value(&hero_benchmarks_cache_path(hero_id), "hero benchmark cache")?;
        ingest_hero_benchmarks(tx, hero_id, &benchmarks)?;
    }

    Ok(())
}

fn ingest_hero_benchmarks(
    tx: &Transaction<'_>,
    hero_id: i64,
    benchmarks: &Value,
) -> Result<(), String> {
    let result = required_value(benchmarks, "result")?
        .as_object()
        .ok_or_else(|| format!("benchmarks result for hero_id={hero_id} is not an object"))?;
    let mut stmt = tx
        .prepare(
            r#"
            INSERT OR REPLACE INTO hero_benchmarks
            (
                hero_id, benchmark_key, percentile, benchmark_value
            )
            VALUES(?, ?, ?, ?)
            "#,
        )
        .map_err(|e| e.to_string())?;

    for (benchmark_key, rows) in result {
        let rows = rows
            .as_array()
            .ok_or_else(|| format!("benchmark rows for {benchmark_key} are not an array"))?;

        for row in rows {
            stmt.execute(params![
                hero_id,
                benchmark_key,
                required_f64(row, "percentile")?,
                required_f64(row, "value")?,
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

fn required_value<'a>(row: &'a Value, key: &str) -> Result<&'a Value, String> {
    row.get(key).ok_or_else(|| format!("missing field {key}"))
}

fn required_str<'a>(row: &'a Value, key: &str) -> Result<&'a str, String> {
    required_value(row, key)?
        .as_str()
        .ok_or_else(|| format!("field {key} is not a string"))
}

fn required_i64(row: &Value, key: &str) -> Result<i64, String> {
    required_value(row, key)?
        .as_i64()
        .ok_or_else(|| format!("field {key} is not an integer"))
}

fn required_f64(row: &Value, key: &str) -> Result<f64, String> {
    required_value(row, key)?
        .as_f64()
        .ok_or_else(|| format!("field {key} is not a number"))
}

fn optional_f64(row: &Value, key: &str) -> Option<f64> {
    row.get(key).and_then(Value::as_f64)
}

fn required_bool_i64(row: &Value, key: &str) -> Result<i64, String> {
    let value = required_value(row, key)?;

    if let Some(flag) = value.as_bool() {
        return Ok(if flag { 1 } else { 0 });
    }

    value
        .as_i64()
        .ok_or_else(|| format!("field {key} is not a boolean or integer"))
}
