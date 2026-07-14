use rusqlite::Connection;

fn database_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("sql")
        .join("database.db")
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeroInfo {
    pub hero_id: i32,
    pub localized_name: String,
    pub primary_attr: String,
    pub attack_type: String,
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

pub fn get_raw_winrate(hero_a: i32, hero_b: i32) -> Result<f64, rusqlite::Error> {
    let path_database = database_path();

    let conn = Connection::open(path_database)?;

    let mut stmt = conn.prepare(
        "SELECT raw_winrate FROM hero_matchups
        WHERE hero_a_id = ?1 AND hero_b_id = ?2",
    )?;

    let raw_winrate = stmt.query_row([hero_a, hero_b], |row| row.get::<_, f64>(0))?;

    return Ok(raw_winrate);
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

// hero_benchmarks

pub fn get_benchmark_value(
    hero_id: i32,
    benchmark_key: &str,
) -> Result<[f64; 11], rusqlite::Error> {
    let path_database = database_path();

    let conn = Connection::open(path_database)?;

    let mut stmt = conn.prepare(
        "
    SELECT benchmark_value FROM hero_benchmarks WHERE hero_id = ?1 AND benchmark_key=?2",
    )?;

    let rows = stmt.query_map((hero_id, benchmark_key), |row| row.get::<_, f64>(0))?;

    let mut result = [0.0; 11];

    let mut index = 0;
    for row in rows {
        let value = row?;
        result[index] = value;
        index += 1;
    }

    return Ok(result);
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
        "SELECT hero_id, localized_name, primary_attr, attack_type
         FROM heroes
         ORDER BY hero_id",
    )?;

    let rows = stmt.query_map((), |row| {
        Ok(HeroInfo {
            hero_id: row.get(0)?,
            localized_name: row.get(1)?,
            primary_attr: row.get(2)?,
            attack_type: row.get(3)?,
        })
    })?;

    rows.collect()
}

pub fn get_hero_info(hero_id: i32) -> Result<[String; 3], rusqlite::Error> {
    let path_database = database_path();

    let conn = Connection::open(path_database)?;
    let mut stmt = conn.prepare(
        "
    SELECT localized_name, primary_attr, attack_type FROM heroes WHERE hero_id = ?1",
    )?;

    let result = stmt.query_row((hero_id,), |row| {
        Ok([
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ])
    });

    return result;
}
