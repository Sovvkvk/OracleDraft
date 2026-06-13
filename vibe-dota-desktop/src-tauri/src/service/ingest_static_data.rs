use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use reqwest::{Client, RequestBuilder};
use rusqlite::{params, Connection, Transaction};
use serde_json::Value;

const HEROES_URL: &str = "https://api.opendota.com/api/heroes";
const HERO_STATS_URL: &str = "https://api.opendota.com/api/heroStats";
const BENCHMARKS_URL: &str = "https://api.opendota.com/api/benchmarks";

pub async fn run_full_ingest() -> Result<(), String> {
    let client = Client::new();
    let heroes = fetch_array(client.get(HEROES_URL), "heroes").await?;
    let hero_stats = fetch_array(client.get(HERO_STATS_URL), "heroStats").await?;

    let mut matchups_by_hero = Vec::new();
    let mut benchmarks_by_hero = Vec::new();

    for hero in &heroes {
        let hero_id = required_i64(hero, "id")?;

        let matchups_url = format!("https://api.opendota.com/api/heroes/{hero_id}/matchups");
        let matchups = fetch_array(client.get(matchups_url), "hero matchups").await?;
        matchups_by_hero.push((hero_id, matchups));

        let benchmarks = fetch_value(
            client
                .get(BENCHMARKS_URL)
                .query(&[("hero_id", hero_id.to_string())]),
            "hero benchmarks",
        )
        .await?;
        benchmarks_by_hero.push((hero_id, benchmarks));
    }

    let db_path = database_path()?;
    let mut con = Connection::open(db_path).map_err(|e| e.to_string())?;
    let tx = con.transaction().map_err(|e| e.to_string())?;

    ingest_heroes(&tx, &heroes, &hero_stats)?;
    ingest_hero_rank_stats(&tx, &hero_stats)?;

    for (hero_id, matchups) in &matchups_by_hero {
        ingest_hero_matchups(&tx, *hero_id, matchups)?;
    }

    for (hero_id, benchmarks) in &benchmarks_by_hero {
        ingest_hero_benchmarks(&tx, *hero_id, benchmarks)?;
    }

    tx.commit().map_err(|e| e.to_string())?;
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

fn database_path() -> Result<PathBuf, String> {
    Ok(workspace_root()?.join("sql").join("database.db"))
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

async fn fetch_array(request: RequestBuilder, label: &str) -> Result<Vec<Value>, String> {
    let payload = fetch_value(request, label).await?;

    payload
        .as_array()
        .cloned()
        .ok_or_else(|| format!("{label} payload is not an array"))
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
        return Ok(i64::from(flag));
    }

    value
        .as_i64()
        .ok_or_else(|| format!("field {key} is not a boolean or integer"))
}
