use std::{
    collections::{BTreeSet, HashMap, HashSet},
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
const STRATZ_GRAPHQL_URL: &str = "https://api.stratz.com/graphql";
const STRATZ_DIVINE_PLUS_BRACKET: &str = "DIVINE_IMMORTAL";
const STRATZ_POSITIONS: [&str; 5] = [
    "POSITION_1",
    "POSITION_2",
    "POSITION_3",
    "POSITION_4",
    "POSITION_5",
];
const STRATZ_RANK_BRACKETS: [(i64, &str); 8] = [
    (1, "HERALD"),
    (2, "GUARDIAN"),
    (3, "CRUSADER"),
    (4, "ARCHON"),
    (5, "LEGEND"),
    (6, "ANCIENT"),
    (7, "DIVINE"),
    (8, "IMMORTAL"),
];
const API_REQUEST_TIMEOUT_SECS: u64 = 30;

const STRATZ_TOTAL_MATCHES_QUERY: &str = r#"
query TotalHeroMatches($brackets: [RankBracket!]) {
  constants {
    heroes {
      id
      displayName
    }
  }
  heroStats {
    winWeek(bracketIds: $brackets, take: 200) {
      heroId
      matchCount
    }
  }
}
"#;

const STRATZ_POSITION_MATCHES_QUERY: &str = r#"
query HeroMatchesByPosition(
  $position: [MatchPlayerPositionType!]
  $brackets: [RankBracket!]
) {
  heroStats {
    winWeek(
      positionIds: $position
      bracketIds: $brackets
      take: 200
    ) {
      heroId
      matchCount
    }
  }
}
"#;

const STRATZ_HERO_MATCHUPS_QUERY: &str = r#"
query HeroMatchups($heroId: Short!, $brackets: [RankBracketBasicEnum!]) {
  heroStats {
    matchUp(heroId: $heroId, bracketBasicIds: $brackets, take: 200) {
      vs {
        heroId1
        heroId2
        week
        matchCount
        winCount
      }
    }
  }
}
"#;

const STRATZ_HERO_SYNERGIES_QUERY: &str = r#"
query HeroSynergies($heroId: Short!, $brackets: [RankBracketBasicEnum!]) {
  heroStats {
    matchUp(heroId: $heroId, bracketBasicIds: $brackets, take: 200) {
      with {
        heroId2
        week
        matchCount
        winCount
      }
    }
  }
}
"#;

const STRATZ_HERO_RANK_STATS_QUERY: &str = r#"
query HeroRankStats($brackets: [RankBracket!]) {
  heroStats {
    winWeek(bracketIds: $brackets, take: 200) {
      heroId
      week
      matchCount
      winCount
    }
  }
}
"#;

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
        self.complete("api_cache", message);
    }

    fn complete(&mut self, phase: &str, message: impl Into<String>) {
        self.completed += 1;
        self.emit(phase, message);
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeroMatchupUpdateResult {
    pub row_count: usize,
    pub week: i64,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeroSynergyUpdateResult {
    pub row_count: usize,
    pub week: i64,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeroRankStatsUpdateResult {
    pub row_count: usize,
    pub week: i64,
}

pub async fn update_stratz_hero_position(token: &str) -> Result<usize, String> {
    let preview = fetch_stratz_hero_position_preview(token).await?;
    let rows = parse_stratz_hero_position_preview(&preview)?;

    replace_hero_position_rows(&rows)
}

pub async fn update_stratz_hero_matchups_with_progress<F>(
    token: &str,
    emit_progress: F,
) -> Result<HeroMatchupUpdateResult, String>
where
    F: FnMut(IngestProgress) + Send,
{
    let token = token.trim();
    if token.is_empty() {
        return Err("STRATZ token is empty".to_string());
    }

    let hero_ids = load_database_hero_ids()?;
    let known_hero_ids: HashSet<i64> = hero_ids.iter().copied().collect();
    let client = build_http_client()?;
    let mut progress = IngestProgressTracker::new(hero_ids.len(), emit_progress);
    let mut rows_by_hero = HashMap::with_capacity(hero_ids.len());

    progress.emit("stratz_matchups", "Fetching STRATZ hero matchup data...");

    for (index, &hero_id) in hero_ids.iter().enumerate() {
        progress.emit(
            "stratz_matchups",
            format!(
                "Fetching hero matchup {}/{}, hero_id={hero_id}...",
                index + 1,
                hero_ids.len()
            ),
        );

        let payload = fetch_stratz_graphql(
            &client,
            token,
            STRATZ_HERO_MATCHUPS_QUERY,
            serde_json::json!({
                "heroId": hero_id,
                "brackets": [STRATZ_DIVINE_PLUS_BRACKET],
            }),
            &format!("hero matchup for hero_id={hero_id}"),
        )
        .await?;
        let rows = parse_stratz_hero_matchups(hero_id, &known_hero_ids, &payload)?;
        rows_by_hero.insert(hero_id, rows);

        progress.complete(
            "stratz_matchups",
            format!(
                "Fetched hero matchup {}/{hero_total}.",
                index + 1,
                hero_total = hero_ids.len()
            ),
        );
    }

    let (week, rows) = select_latest_common_matchup_week(&hero_ids, &rows_by_hero)?;
    if rows.is_empty() {
        return Err(format!(
            "STRATZ returned no Divine+ matchups for week {week}"
        ));
    }

    progress.emit(
        "database",
        format!("Replacing hero_matchups with Divine+ week {week} data..."),
    );
    let row_count = replace_hero_matchup_rows(&rows)?;
    progress.emit(
        "complete",
        format!("Updated {row_count} hero matchups from STRATZ week {week}."),
    );

    Ok(HeroMatchupUpdateResult { row_count, week })
}

pub async fn update_stratz_hero_synergies_with_progress<F>(
    token: &str,
    emit_progress: F,
) -> Result<HeroSynergyUpdateResult, String>
where
    F: FnMut(IngestProgress) + Send,
{
    let token = token.trim();
    if token.is_empty() {
        return Err("STRATZ token is empty".to_string());
    }

    let hero_ids = load_database_hero_ids()?;
    let known_hero_ids: HashSet<i64> = hero_ids.iter().copied().collect();
    let client = build_http_client()?;
    let mut progress = IngestProgressTracker::new(hero_ids.len(), emit_progress);
    let mut rows_by_hero = HashMap::with_capacity(hero_ids.len());

    progress.emit("stratz_synergies", "Fetching STRATZ hero synergy data...");

    for (index, &hero_id) in hero_ids.iter().enumerate() {
        progress.emit(
            "stratz_synergies",
            format!(
                "Fetching hero synergies {}/{}, hero_id={hero_id}...",
                index + 1,
                hero_ids.len()
            ),
        );

        let payload = fetch_stratz_graphql(
            &client,
            token,
            STRATZ_HERO_SYNERGIES_QUERY,
            serde_json::json!({
                "heroId": hero_id,
                "brackets": [STRATZ_DIVINE_PLUS_BRACKET],
            }),
            &format!("hero synergies for hero_id={hero_id}"),
        )
        .await?;
        let rows = parse_stratz_hero_synergies(hero_id, &known_hero_ids, &payload)?;
        rows_by_hero.insert(hero_id, rows);

        progress.complete(
            "stratz_synergies",
            format!(
                "Fetched hero synergies {}/{hero_total}.",
                index + 1,
                hero_total = hero_ids.len()
            ),
        );
    }

    let (week, rows) = select_latest_common_synergy_week(&hero_ids, &rows_by_hero)?;
    if rows.is_empty() {
        return Err(format!(
            "STRATZ returned no Divine+ hero synergies for week {week}"
        ));
    }

    progress.emit(
        "database",
        format!("Replacing hero_synergies with Divine+ week {week} data..."),
    );
    let row_count = replace_hero_synergy_rows(&rows, week)?;
    progress.emit(
        "complete",
        format!("Updated {row_count} hero synergies from STRATZ week {week}."),
    );

    Ok(HeroSynergyUpdateResult { row_count, week })
}

pub async fn update_stratz_hero_rank_stats_with_progress<F>(
    token: &str,
    emit_progress: F,
) -> Result<HeroRankStatsUpdateResult, String>
where
    F: FnMut(IngestProgress) + Send,
{
    let token = token.trim();
    if token.is_empty() {
        return Err("STRATZ token is empty".to_string());
    }

    let hero_ids = load_database_hero_ids()?;
    let known_hero_ids: HashSet<i64> = hero_ids.iter().copied().collect();
    let client = build_http_client()?;
    let mut progress = IngestProgressTracker::new(STRATZ_RANK_BRACKETS.len(), emit_progress);
    let mut rows_by_rank = HashMap::with_capacity(STRATZ_RANK_BRACKETS.len());

    progress.emit(
        "stratz_rank_stats",
        "Fetching STRATZ hero rank statistics...",
    );

    for &(rank_bucket, bracket) in &STRATZ_RANK_BRACKETS {
        progress.emit(
            "stratz_rank_stats",
            format!("Fetching {bracket} hero statistics..."),
        );
        let payload = fetch_stratz_graphql(
            &client,
            token,
            STRATZ_HERO_RANK_STATS_QUERY,
            serde_json::json!({ "brackets": [bracket] }),
            &format!("{bracket} hero rank statistics"),
        )
        .await?;
        let rows = parse_stratz_hero_rank_stats(rank_bucket, &known_hero_ids, &payload)?;
        rows_by_rank.insert(rank_bucket, rows);
        progress.complete(
            "stratz_rank_stats",
            format!("Fetched {bracket} hero statistics."),
        );
    }

    let (week, rows) = select_latest_common_rank_stats_week(&hero_ids, &rows_by_rank)?;
    progress.emit(
        "database",
        format!("Replacing hero_rank_stats with STRATZ week {week} data..."),
    );
    let row_count = replace_hero_rank_stats_rows(&rows)?;
    progress.emit(
        "complete",
        format!("Updated {row_count} hero rank rows from STRATZ week {week}."),
    );

    Ok(HeroRankStatsUpdateResult { row_count, week })
}

fn load_database_hero_ids() -> Result<Vec<i64>, String> {
    let conn = crate::service::database::open_writable_database()?;
    let mut stmt = conn
        .prepare("SELECT hero_id FROM heroes ORDER BY hero_id")
        .map_err(|e| e.to_string())?;
    let hero_ids = stmt
        .query_map([], |row| row.get::<_, i64>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;

    if hero_ids.is_empty() {
        return Err("The heroes table is empty; update static hero data first.".to_string());
    }

    Ok(hero_ids)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HeroRankStatsRow {
    hero_id: i64,
    rank_bucket: i64,
    pick_count: i64,
    win_count: i64,
}

type RankStatsRowsByWeek = HashMap<i64, HashMap<i64, HeroRankStatsRow>>;

fn parse_stratz_hero_rank_stats(
    rank_bucket: i64,
    known_hero_ids: &HashSet<i64>,
    payload: &Value,
) -> Result<RankStatsRowsByWeek, String> {
    let win_week = payload
        .pointer("/data/heroStats/winWeek")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!(
                "rank_bucket={rank_bucket}: data.heroStats.winWeek is missing or is not an array"
            )
        })?;
    let mut rows_by_week = HashMap::<i64, HashMap<i64, HeroRankStatsRow>>::new();

    for (row_index, row) in win_week.iter().enumerate() {
        let label = format!("rank_bucket={rank_bucket}, winWeek[{row_index}]");
        let hero_id = required_stratz_i64(row, "heroId", &label)?;
        let week = required_stratz_i64(row, "week", &label)?;
        let pick_count = required_stratz_i64(row, "matchCount", &label)?;
        let win_count = required_stratz_i64(row, "winCount", &label)?;

        if !known_hero_ids.contains(&hero_id) {
            continue;
        }
        if pick_count < 0 || win_count < 0 || win_count > pick_count {
            return Err(format!(
                "{label}: invalid counts matchCount={pick_count}, winCount={win_count}"
            ));
        }
        if pick_count > i64::from(i32::MAX) || win_count > i64::from(i32::MAX) {
            return Err(format!("{label}: counts exceed the database integer range"));
        }

        let parsed = HeroRankStatsRow {
            hero_id,
            rank_bucket,
            pick_count,
            win_count,
        };
        if rows_by_week
            .entry(week)
            .or_default()
            .insert(hero_id, parsed)
            .is_some()
        {
            return Err(format!(
                "{label}: duplicate hero_id={hero_id} in week {week}"
            ));
        }
    }

    Ok(rows_by_week)
}

fn select_latest_common_rank_stats_week(
    hero_ids: &[i64],
    rows_by_rank: &HashMap<i64, RankStatsRowsByWeek>,
) -> Result<(i64, Vec<HeroRankStatsRow>), String> {
    let mut common_weeks: Option<BTreeSet<i64>> = None;

    for &(rank_bucket, bracket) in &STRATZ_RANK_BRACKETS {
        let rank_rows = rows_by_rank.get(&rank_bucket).ok_or_else(|| {
            format!("missing STRATZ rank response for rank_bucket={rank_bucket} ({bracket})")
        })?;
        let weeks: BTreeSet<i64> = rank_rows.keys().copied().collect();
        if weeks.is_empty() {
            return Err(format!(
                "STRATZ returned no rank statistics for rank_bucket={rank_bucket} ({bracket})"
            ));
        }

        common_weeks = Some(match common_weeks {
            None => weeks,
            Some(common) => common.intersection(&weeks).copied().collect(),
        });
    }

    let latest_week = common_weeks
        .and_then(|weeks| weeks.into_iter().next_back())
        .ok_or_else(|| "STRATZ rank responses have no common week".to_string())?;
    let mut rows = Vec::with_capacity(hero_ids.len() * STRATZ_RANK_BRACKETS.len());

    for &(rank_bucket, bracket) in &STRATZ_RANK_BRACKETS {
        let rank_rows = rows_by_rank
            .get(&rank_bucket)
            .and_then(|weeks| weeks.get(&latest_week))
            .ok_or_else(|| {
                format!(
                    "missing STRATZ rank rows for rank_bucket={rank_bucket} ({bracket}), week={latest_week}"
                )
            })?;

        for &hero_id in hero_ids {
            let row = rank_rows.get(&hero_id).ok_or_else(|| {
                format!(
                    "missing STRATZ hero_id={hero_id} for rank_bucket={rank_bucket} ({bracket}), week={latest_week}"
                )
            })?;
            rows.push(row.clone());
        }
    }

    rows.sort_by_key(|row| (row.hero_id, row.rank_bucket));
    Ok((latest_week, rows))
}

fn replace_hero_rank_stats_rows(rows: &[HeroRankStatsRow]) -> Result<usize, String> {
    if rows.is_empty() {
        return Err("Refusing to replace hero_rank_stats with an empty result".to_string());
    }

    let mut conn = crate::service::database::open_writable_database()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM hero_rank_stats", [])
        .map_err(|e| format!("failed to clear hero_rank_stats: {e}"))?;

    {
        let mut stmt = tx
            .prepare(
                r#"
                INSERT INTO hero_rank_stats
                (hero_id, rank_bucket, pick_count, win_count)
                VALUES (?1, ?2, ?3, ?4)
                "#,
            )
            .map_err(|e| format!("failed to prepare hero_rank_stats insert: {e}"))?;

        for row in rows {
            stmt.execute(params![
                row.hero_id,
                row.rank_bucket.to_string(),
                row.pick_count,
                row.win_count,
            ])
            .map_err(|error| {
                format!(
                    "failed to insert hero_rank_stats hero_id={}, rank_bucket={}: {error}",
                    row.hero_id, row.rank_bucket
                )
            })?;
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(rows.len())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HeroMatchupRow {
    hero_a_id: i64,
    hero_b_id: i64,
    games_played: i64,
    wins_for_a: i64,
}

type MatchupRowsByWeek = HashMap<i64, Vec<HeroMatchupRow>>;

fn parse_stratz_hero_matchups(
    hero_id: i64,
    known_hero_ids: &HashSet<i64>,
    payload: &Value,
) -> Result<MatchupRowsByWeek, String> {
    let matchup_groups = payload
        .pointer("/data/heroStats/matchUp")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!("hero_id={hero_id}: data.heroStats.matchUp is missing or is not an array")
        })?;
    let mut rows_by_week = HashMap::<i64, HashMap<i64, HeroMatchupRow>>::new();

    for (group_index, group) in matchup_groups.iter().enumerate() {
        let opponents = group.get("vs").and_then(Value::as_array).ok_or_else(|| {
            format!("hero_id={hero_id}: matchUp[{group_index}].vs is missing or is not an array")
        })?;

        for (row_index, matchup) in opponents.iter().enumerate() {
            let row_label = format!("hero_id={hero_id}, matchup[{group_index}].vs[{row_index}]");
            let hero_a_id = required_stratz_i64(matchup, "heroId1", &row_label)?;
            let hero_b_id = required_stratz_i64(matchup, "heroId2", &row_label)?;
            let week = required_stratz_i64(matchup, "week", &row_label)?;
            let games_played = required_stratz_i64(matchup, "matchCount", &row_label)?;
            let wins_for_a = required_stratz_i64(matchup, "winCount", &row_label)?;

            if hero_a_id != hero_id {
                return Err(format!(
                    "{row_label}: expected heroId1={hero_id}, got {hero_a_id}"
                ));
            }
            if hero_b_id == hero_a_id {
                return Err(format!("{row_label}: self matchup is not valid"));
            }
            if !known_hero_ids.contains(&hero_b_id) {
                continue;
            }
            if games_played < 0 || wins_for_a < 0 || wins_for_a > games_played {
                return Err(format!(
                    "{row_label}: invalid counts matchCount={games_played}, winCount={wins_for_a}"
                ));
            }

            let row = HeroMatchupRow {
                hero_a_id,
                hero_b_id,
                games_played,
                wins_for_a,
            };
            if rows_by_week
                .entry(week)
                .or_default()
                .insert(hero_b_id, row)
                .is_some()
            {
                return Err(format!(
                    "{row_label}: duplicate matchup for hero_id={hero_b_id} in week {week}"
                ));
            }
        }
    }

    Ok(rows_by_week
        .into_iter()
        .map(|(week, rows_by_opponent)| (week, rows_by_opponent.into_values().collect()))
        .collect())
}

fn required_stratz_i64(row: &Value, key: &str, label: &str) -> Result<i64, String> {
    let value = required_value(row, key).map_err(|error| format!("{label}: {error}"))?;
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|value| value.parse::<i64>().ok()))
        .ok_or_else(|| format!("{label}: field {key} is not an integer"))
}

fn select_latest_common_matchup_week(
    hero_ids: &[i64],
    rows_by_hero: &HashMap<i64, MatchupRowsByWeek>,
) -> Result<(i64, Vec<HeroMatchupRow>), String> {
    let mut common_weeks: Option<BTreeSet<i64>> = None;

    for hero_id in hero_ids {
        let weeks: BTreeSet<i64> = rows_by_hero
            .get(hero_id)
            .ok_or_else(|| format!("missing STRATZ matchup response for hero_id={hero_id}"))?
            .keys()
            .copied()
            .collect();

        if weeks.is_empty() {
            return Err(format!(
                "STRATZ returned no Divine+ matchup weeks for hero_id={hero_id}"
            ));
        }

        common_weeks = Some(match common_weeks {
            None => weeks,
            Some(common) => common.intersection(&weeks).copied().collect(),
        });
    }

    let latest_week = common_weeks
        .and_then(|weeks| weeks.into_iter().next_back())
        .ok_or_else(|| "STRATZ matchup responses have no common Divine+ week".to_string())?;

    let mut rows = Vec::new();
    for hero_id in hero_ids {
        let hero_rows = rows_by_hero
            .get(hero_id)
            .and_then(|weeks| weeks.get(&latest_week))
            .ok_or_else(|| {
                format!("missing STRATZ matchup rows for hero_id={hero_id}, week={latest_week}")
            })?;
        rows.extend(hero_rows.iter().cloned());
    }
    rows.sort_by_key(|row| (row.hero_a_id, row.hero_b_id));

    Ok((latest_week, rows))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HeroSynergyRow {
    hero_a_id: i64,
    hero_b_id: i64,
    week: i64,
    games_played: i64,
    wins_for_a: i64,
}

type SynergyRowsByWeek = HashMap<i64, HashMap<i64, HeroSynergyRow>>;

fn parse_stratz_hero_synergies(
    hero_id: i64,
    known_hero_ids: &HashSet<i64>,
    payload: &Value,
) -> Result<SynergyRowsByWeek, String> {
    let matchup_groups = payload
        .pointer("/data/heroStats/matchUp")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            format!("hero_id={hero_id}: data.heroStats.matchUp is missing or is not an array")
        })?;
    let mut rows_by_week = HashMap::<i64, HashMap<i64, HeroSynergyRow>>::new();

    for (group_index, group) in matchup_groups.iter().enumerate() {
        let teammates = group.get("with").and_then(Value::as_array).ok_or_else(|| {
            format!("hero_id={hero_id}: matchUp[{group_index}].with is missing or is not an array")
        })?;

        for (row_index, synergy) in teammates.iter().enumerate() {
            let row_label = format!("hero_id={hero_id}, matchUp[{group_index}].with[{row_index}]");
            let teammate_id = required_stratz_i64(synergy, "heroId2", &row_label)?;
            let week = required_stratz_i64(synergy, "week", &row_label)?;
            let games_played = required_stratz_i64(synergy, "matchCount", &row_label)?;
            let wins_for_a = required_stratz_i64(synergy, "winCount", &row_label)?;

            if teammate_id == hero_id {
                return Err(format!("{row_label}: self synergy is not valid"));
            }
            if !known_hero_ids.contains(&teammate_id) {
                continue;
            }
            if games_played < 0 || wins_for_a < 0 || wins_for_a > games_played {
                return Err(format!(
                    "{row_label}: invalid counts matchCount={games_played}, winCount={wins_for_a}"
                ));
            }

            let row = HeroSynergyRow {
                hero_a_id: hero_id,
                hero_b_id: teammate_id,
                week,
                games_played,
                wins_for_a,
            };

            if rows_by_week
                .entry(week)
                .or_default()
                .insert(teammate_id, row)
                .is_some()
            {
                return Err(format!(
                    "{row_label}: duplicate synergy for hero_id={teammate_id} in week {week}"
                ));
            }
        }
    }

    Ok(rows_by_week)
}

fn select_latest_common_synergy_week(
    hero_ids: &[i64],
    rows_by_hero: &HashMap<i64, SynergyRowsByWeek>,
) -> Result<(i64, Vec<HeroSynergyRow>), String> {
    let mut common_weeks: Option<BTreeSet<i64>> = None;

    for hero_id in hero_ids {
        let weeks: BTreeSet<i64> = rows_by_hero
            .get(hero_id)
            .ok_or_else(|| format!("missing STRATZ synergy response for hero_id={hero_id}"))?
            .keys()
            .copied()
            .collect();

        if weeks.is_empty() {
            return Err(format!(
                "STRATZ returned no Divine+ synergy weeks for hero_id={hero_id}"
            ));
        }

        common_weeks = Some(match common_weeks {
            None => weeks,
            Some(common) => common.intersection(&weeks).copied().collect(),
        });
    }

    let latest_week = common_weeks
        .and_then(|weeks| weeks.into_iter().next_back())
        .ok_or_else(|| "STRATZ synergy responses have no common Divine+ week".to_string())?;
    let mut rows = Vec::new();

    for hero_id in hero_ids {
        let hero_rows = rows_by_hero
            .get(hero_id)
            .and_then(|weeks| weeks.get(&latest_week))
            .ok_or_else(|| {
                format!("missing STRATZ synergy rows for hero_id={hero_id}, week={latest_week}")
            })?;

        rows.extend(hero_rows.values().cloned());
    }

    rows.sort_by_key(|row| (row.hero_a_id, row.hero_b_id));

    Ok((latest_week, rows))
}

fn replace_hero_matchup_rows(rows: &[HeroMatchupRow]) -> Result<usize, String> {
    if rows.is_empty() {
        return Err("Refusing to replace hero_matchups with an empty result".to_string());
    }

    let mut conn = crate::service::database::open_writable_database()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM hero_matchups", [])
        .map_err(|e| format!("failed to clear hero_matchups: {e}"))?;

    {
        let mut stmt = tx
            .prepare(
                r#"
                INSERT INTO hero_matchups
                (hero_a_id, hero_b_id, games_played, wins_for_a, raw_winrate)
                VALUES (?1, ?2, ?3, ?4, ?5)
                "#,
            )
            .map_err(|e| format!("failed to prepare hero_matchups insert: {e}"))?;

        for row in rows {
            let raw_winrate = if row.games_played == 0 {
                None
            } else {
                Some(row.wins_for_a as f64 / row.games_played as f64)
            };
            stmt.execute(params![
                row.hero_a_id,
                row.hero_b_id,
                row.games_played,
                row.wins_for_a,
                raw_winrate,
            ])
            .map_err(|error| {
                format!(
                    "failed to insert hero_matchups hero_a_id={}, hero_b_id={}: {error}",
                    row.hero_a_id, row.hero_b_id
                )
            })?;
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(rows.len())
}

fn replace_hero_synergy_rows(rows: &[HeroSynergyRow], source_week: i64) -> Result<usize, String> {
    if rows.is_empty() {
        return Err("Refusing to replace hero_synergies with an empty result".to_string());
    }

    let mut conn = crate::service::database::open_writable_database()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM hero_synergies", [])
        .map_err(|e| format!("failed to clear hero_synergies: {e}"))?;

    {
        let mut stmt = tx
            .prepare(
                r#"
                INSERT INTO hero_synergies
                (hero_a_id, hero_b_id, games_played, wins_for_a, raw_winrate, source_week, rank_group)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                "#,
            )
            .map_err(|e| format!("failed to prepare hero_synergies insert: {e}"))?;

        for row in rows {
            if row.week != source_week {
                return Err(format!(
                    "hero_synergies row {}-{} is from week {}, expected {source_week}",
                    row.hero_a_id, row.hero_b_id, row.week
                ));
            }

            let raw_winrate = if row.games_played == 0 {
                None
            } else {
                Some(row.wins_for_a as f64 / row.games_played as f64)
            };
            stmt.execute(params![
                row.hero_a_id,
                row.hero_b_id,
                row.games_played,
                row.wins_for_a,
                raw_winrate,
                source_week,
                STRATZ_DIVINE_PLUS_BRACKET,
            ])
            .map_err(|error| {
                format!(
                    "failed to insert hero_synergies hero_a_id={}, hero_b_id={}: {error}",
                    row.hero_a_id, row.hero_b_id
                )
            })?;
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(rows.len())
}

async fn fetch_stratz_hero_position_preview(token: &str) -> Result<Value, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err("STRATZ token is empty".to_string());
    }

    let client = build_http_client()?;
    let brackets = serde_json::json!(["DIVINE", "IMMORTAL"]);
    let total = fetch_stratz_graphql(
        &client,
        token,
        STRATZ_TOTAL_MATCHES_QUERY,
        serde_json::json!({ "brackets": brackets.clone() }),
        "total hero matches",
    )
    .await?;

    let mut positions = serde_json::Map::new();

    for position in STRATZ_POSITIONS {
        let payload = fetch_stratz_graphql(
            &client,
            token,
            STRATZ_POSITION_MATCHES_QUERY,
            serde_json::json!({
                "position": [position],
                "brackets": brackets.clone(),
            }),
            position,
        )
        .await?;

        positions.insert(position.to_string(), payload);
    }

    Ok(serde_json::json!({
        "filters": {
            "period": "winWeek",
            "brackets": brackets,
        },
        "totalResponse": total,
        "positionResponses": positions,
    }))
}

fn replace_hero_position_rows(rows: &[HeroPositionRow]) -> Result<usize, String> {
    let mut conn = crate::service::database::open_writable_database()?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;

    tx.execute("DELETE FROM hero_position", [])
        .map_err(|e| format!("failed to clear hero_position: {e}"))?;

    {
        let mut stmt = tx
            .prepare(
                r#"
                INSERT INTO hero_position (hero_id, week, position, value)
                VALUES (?1, ?2, ?3, ?4)
                "#,
            )
            .map_err(|e| format!("failed to prepare hero_position insert: {e}"))?;

        for row in rows {
            stmt.execute(params![
                row.hero_id,
                row.week,
                row.position,
                row.match_count
            ])
            .map_err(|e| {
                format!(
                    "failed to insert hero_position hero_id={}, week={}, position={}: {e}",
                    row.hero_id, row.week, row.position
                )
            })?;
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(rows.len())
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

    let heroes = load_cached_array(&heroes_cache_path()?, "heroes cache")?;
    let hero_stats = load_cached_array(&hero_stats_cache_path()?, "heroStats cache")?;

    let mut con = crate::service::database::open_writable_database()?;
    let tx = con.transaction().map_err(|e| e.to_string())?;

    ingest_heroes(&tx, &heroes, &hero_stats)?;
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
    ensure_json_cache(client.get(HEROES_URL), &heroes_cache_path()?, "heroes").await?;
    progress.complete_api_file("API data cache ready: heroes.json");

    progress.emit("api_cache", "Fetching hero_stats.json...");
    ensure_json_cache(
        client.get(HERO_STATS_URL),
        &hero_stats_cache_path()?,
        "heroStats",
    )
    .await?;
    progress.complete_api_file("API data cache ready: hero_stats.json");

    let heroes = load_cached_array(&heroes_cache_path()?, "heroes cache")?;

    for (index, hero) in heroes.iter().enumerate() {
        let hero_id = required_i64(hero, "id")?;
        let hero_number = index + 1;
        let hero_total = heroes.len();

        progress.emit(
            "api_cache",
            format!("Fetching benchmark {hero_number}/{hero_total}..."),
        );
        ensure_json_cache(
            client
                .get(BENCHMARKS_URL)
                .query(&[("hero_id", hero_id.to_string())]),
            &hero_benchmarks_cache_path(hero_id)?,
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
    2 + current_database_hero_count().unwrap_or(0)
}

fn current_database_hero_count() -> Result<usize, String> {
    let db_path = crate::service::database::try_database_path()?;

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
    remove_file_if_exists(&heroes_cache_path()?)?;
    remove_file_if_exists(&hero_stats_cache_path()?)?;
    clear_directory(&hero_benchmarks_dir()?)?;
    Ok(())
}

fn heroes_cache_path() -> Result<PathBuf, String> {
    Ok(crate::service::database::api_cache_root()?.join("heroes.json"))
}

fn hero_stats_cache_path() -> Result<PathBuf, String> {
    Ok(crate::service::database::api_cache_root()?.join("hero_stats.json"))
}

fn hero_benchmarks_dir() -> Result<PathBuf, String> {
    Ok(crate::service::database::api_cache_root()?.join("hero_benchmarks"))
}

fn hero_benchmarks_cache_path(hero_id: i64) -> Result<PathBuf, String> {
    Ok(hero_benchmarks_dir()?.join(format!("{hero_id}_benchmarks.json")))
}

struct HeroPositionRow {
    hero_id: i64,
    week: i64,
    position: i64,
    match_count: i64,
}

fn parse_stratz_hero_position_preview(preview: &Value) -> Result<Vec<HeroPositionRow>, String> {
    let total_response = required_value(preview, "totalResponse")?;
    let hero_ids = stratz_preview_hero_ids(total_response)?;
    let mut result = Vec::new();

    let week_count =
        append_stratz_position_rows(&mut result, total_response, &hero_ids, 0, "totalResponse")?;

    let position_responses = required_value(preview, "positionResponses")?;

    for position in 1..=5 {
        let key = format!("POSITION_{position}");
        let response = required_value(position_responses, &key)?;
        let position_week_count =
            append_stratz_position_rows(&mut result, response, &hero_ids, position, &key)?;

        if position_week_count != week_count {
            return Err(format!(
                "{key} has {position_week_count} weeks, but totalResponse has {week_count}"
            ));
        }
    }

    Ok(result)
}

fn stratz_preview_hero_ids(total_response: &Value) -> Result<Vec<i64>, String> {
    let heroes = total_response
        .pointer("/data/constants/heroes")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "totalResponse.data.constants.heroes is missing or is not an array".to_string()
        })?;
    let mut hero_ids = Vec::with_capacity(heroes.len());
    let mut unique_ids = HashSet::with_capacity(heroes.len());

    for hero in heroes {
        let hero_id = required_i64(hero, "id")?;

        if hero_id <= 0 {
            return Err(format!("invalid STRATZ hero id: {hero_id}"));
        }
        if !unique_ids.insert(hero_id) {
            return Err(format!("duplicate STRATZ hero id in constants: {hero_id}"));
        }

        hero_ids.push(hero_id);
    }

    if hero_ids.is_empty() {
        return Err("STRATZ hero list is empty".to_string());
    }

    Ok(hero_ids)
}

fn append_stratz_position_rows(
    result: &mut Vec<HeroPositionRow>,
    response: &Value,
    hero_ids: &[i64],
    position: i64,
    label: &str,
) -> Result<usize, String> {
    let win_week = response
        .pointer("/data/heroStats/winWeek")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{label}.data.heroStats.winWeek is missing or is not an array"))?;

    if win_week.is_empty() {
        return Err(format!("{label}.data.heroStats.winWeek is empty"));
    }
    if win_week.len() % hero_ids.len() != 0 {
        return Err(format!(
            "{label} has {} rows, which cannot be divided into weeks of {} heroes",
            win_week.len(),
            hero_ids.len()
        ));
    }

    // STRATZ returns week blocks newest first, so the first block maps to week 1.
    for (week_index, week_rows) in win_week.chunks_exact(hero_ids.len()).enumerate() {
        let week = week_index as i64 + 1;

        for (hero_index, row) in week_rows.iter().enumerate() {
            let hero_id = required_i64(row, "heroId")?;
            let expected_hero_id = hero_ids[hero_index];
            let match_count = required_i64(row, "matchCount")?;

            if hero_id != expected_hero_id {
                return Err(format!(
                    "{label} week {week} hero order mismatch at row {}: expected hero_id={expected_hero_id}, got {hero_id}",
                    hero_index + 1
                ));
            }
            if match_count < 0 {
                return Err(format!(
                    "{label} week {week} hero_id={hero_id} has negative matchCount={match_count}"
                ));
            }

            result.push(HeroPositionRow {
                hero_id,
                week,
                position,
                match_count,
            });
        }
    }

    Ok(win_week.len() / hero_ids.len())
}

async fn fetch_stratz_graphql(
    client: &Client,
    token: &str,
    query: &str,
    variables: Value,
    label: &str,
) -> Result<Value, String> {
    let response = client
        .post(STRATZ_GRAPHQL_URL)
        .bearer_auth(token)
        .header(reqwest::header::USER_AGENT, "STRATZ_API")
        .header(reqwest::header::ACCEPT, "application/json")
        .json(&serde_json::json!({
            "query": query,
            "variables": variables,
        }))
        .send()
        .await
        .map_err(|e| format!("failed to fetch STRATZ {label}: {e}"))?;
    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("unknown")
        .to_string();
    let cf_ray = response
        .headers()
        .get("cf-ray")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("none")
        .to_string();
    let cf_mitigated = response
        .headers()
        .get("cf-mitigated")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("none")
        .to_string();
    let body = response
        .text()
        .await
        .map_err(|e| format!("failed to read STRATZ {label} response: {e}"))?;
    let payload = serde_json::from_str::<Value>(&body).map_err(|e| {
        let preview: String = body.chars().take(1_000).collect();

        format!(
            "failed to parse STRATZ {label} response as JSON: {e}; \
             HTTP {status}; Content-Type: {content_type}; CF-RAY: {cf_ray}; \
             cf-mitigated: {cf_mitigated}; body: {preview}"
        )
    })?;

    if !status.is_success() {
        return Err(format!("STRATZ {label} returned HTTP {status}: {payload}"));
    }

    if let Some(errors) = payload.get("errors") {
        return Err(format!("STRATZ {label} returned GraphQL errors: {errors}"));
    }

    Ok(payload)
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
                attack_type, img, icon, legs, roles, base_health, base_health_regen,
                base_mana, base_mana_regen, base_armor,
                base_mr, base_attack_min, base_attack_max,
                base_str, base_agi, base_int, str_gain, agi_gain,
                int_gain, attack_range, projectile_speed,
                attack_rate, base_attack_time, attack_point,
                move_speed, turn_rate, cm_enabled,
                day_vision, night_vision
            )
            VALUES(
                ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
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
            required_str(hero_stat, "img")?,
            required_str(hero_stat, "icon")?,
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

fn ingest_all_hero_benchmarks(tx: &Transaction<'_>, heroes: &[Value]) -> Result<(), String> {
    for hero in heroes {
        let hero_id = required_i64(hero, "id")?;
        let benchmarks = load_cached_value(
            &hero_benchmarks_cache_path(hero_id)?,
            "hero benchmark cache",
        )?;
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

#[cfg(test)]
mod matchup_tests {
    use super::*;

    #[test]
    fn uses_target_hero_wins_and_selects_latest_common_week() {
        let hero_ids = [1, 2];
        let known_hero_ids = hero_ids.into_iter().collect::<HashSet<_>>();
        let hero_one_response = serde_json::json!({
            "data": {"heroStats": {"matchUp": [{"vs": [
                {"heroId1": 1, "heroId2": 2, "week": 42, "matchCount": 100, "winCount": 55},
                {"heroId1": 1, "heroId2": 2, "week": 43, "matchCount": 120, "winCount": 66},
                {"heroId1": 1, "heroId2": 3, "week": 44, "matchCount": 90, "winCount": 40}
            ]}]}}
        });
        let hero_two_response = serde_json::json!({
            "data": {"heroStats": {"matchUp": [{"vs": [
                {"heroId1": 2, "heroId2": 1, "week": 42, "matchCount": 100, "winCount": 45},
                {"heroId1": 2, "heroId2": 1, "week": 43, "matchCount": 120, "winCount": 54},
                {"heroId1": 2, "heroId2": 1, "week": 44, "matchCount": 125, "winCount": 60}
            ]}]}}
        });

        let mut rows_by_hero = HashMap::new();
        rows_by_hero.insert(
            1,
            parse_stratz_hero_matchups(1, &known_hero_ids, &hero_one_response).unwrap(),
        );
        rows_by_hero.insert(
            2,
            parse_stratz_hero_matchups(2, &known_hero_ids, &hero_two_response).unwrap(),
        );

        let (week, rows) = select_latest_common_matchup_week(&hero_ids, &rows_by_hero).unwrap();

        assert_eq!(week, 43);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].hero_a_id, 1);
        assert_eq!(rows[0].wins_for_a, 66);
        assert_eq!(rows[1].hero_a_id, 2);
        assert_eq!(rows[1].wins_for_a, 54);
    }

    #[test]
    fn preserves_directional_synergy_rows_and_selects_latest_common_week() {
        let hero_ids = [1, 2];
        let known_hero_ids = hero_ids.into_iter().collect::<HashSet<_>>();
        let hero_one_response = serde_json::json!({
            "data": {"heroStats": {"matchUp": [{"with": [
                {"heroId2": 2, "week": 42, "matchCount": 100, "winCount": 55},
                {"heroId2": 2, "week": 43, "matchCount": 120, "winCount": 66}
            ]}]}}
        });
        let hero_two_response = serde_json::json!({
            "data": {"heroStats": {"matchUp": [{"with": [
                {"heroId2": 1, "week": 42, "matchCount": 100, "winCount": 55},
                {"heroId2": 1, "week": 43, "matchCount": 120, "winCount": 66}
            ]}]}}
        });

        let mut rows_by_hero = HashMap::new();
        rows_by_hero.insert(
            1,
            parse_stratz_hero_synergies(1, &known_hero_ids, &hero_one_response).unwrap(),
        );
        rows_by_hero.insert(
            2,
            parse_stratz_hero_synergies(2, &known_hero_ids, &hero_two_response).unwrap(),
        );

        let (week, rows) = select_latest_common_synergy_week(&hero_ids, &rows_by_hero).unwrap();

        assert_eq!(week, 43);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].hero_a_id, 1);
        assert_eq!(rows[0].hero_b_id, 2);
        assert_eq!(rows[0].games_played, 120);
        assert_eq!(rows[0].wins_for_a, 66);
        assert_eq!(rows[1].hero_a_id, 2);
        assert_eq!(rows[1].hero_b_id, 1);
        assert_eq!(rows[1].wins_for_a, 66);
    }

    #[test]
    fn retains_asymmetric_reverse_synergy_counts() {
        let hero_ids = [1, 2];
        let known_hero_ids = hero_ids.into_iter().collect::<HashSet<_>>();
        let hero_one_response = serde_json::json!({
            "data": {"heroStats": {"matchUp": [{"with": [
                {"heroId2": 2, "week": 43, "matchCount": 120, "winCount": 66}
            ]}]}}
        });
        let hero_two_response = serde_json::json!({
            "data": {"heroStats": {"matchUp": [{"with": [
                {"heroId2": 1, "week": 43, "matchCount": 120, "winCount": 54}
            ]}]}}
        });

        let mut rows_by_hero = HashMap::new();
        rows_by_hero.insert(
            1,
            parse_stratz_hero_synergies(1, &known_hero_ids, &hero_one_response).unwrap(),
        );
        rows_by_hero.insert(
            2,
            parse_stratz_hero_synergies(2, &known_hero_ids, &hero_two_response).unwrap(),
        );

        let (week, rows) = select_latest_common_synergy_week(&hero_ids, &rows_by_hero).unwrap();

        assert_eq!(week, 43);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].hero_a_id, 1);
        assert_eq!(rows[0].hero_b_id, 2);
        assert_eq!(rows[0].games_played, 120);
        assert_eq!(rows[0].wins_for_a, 66);
        assert_eq!(rows[1].hero_a_id, 2);
        assert_eq!(rows[1].hero_b_id, 1);
        assert_eq!(rows[1].games_played, 120);
        assert_eq!(rows[1].wins_for_a, 54);
    }

    #[test]
    fn keeps_eight_rank_buckets_and_uses_the_latest_common_week() {
        let hero_ids = [1, 2];
        let known_hero_ids = hero_ids.into_iter().collect::<HashSet<_>>();
        let mut rows_by_rank = HashMap::new();

        for &(rank_bucket, _) in &STRATZ_RANK_BRACKETS {
            let base_picks = rank_bucket * 100;
            let mut weekly_rows = vec![
                serde_json::json!({"heroId": 1, "week": 42, "matchCount": base_picks + 10, "winCount": base_picks / 2 + 5}),
                serde_json::json!({"heroId": 2, "week": 42, "matchCount": base_picks + 20, "winCount": base_picks / 2 + 10}),
                serde_json::json!({"heroId": 1, "week": 43, "matchCount": base_picks + 30, "winCount": base_picks / 2 + 15}),
                serde_json::json!({"heroId": 2, "week": 43, "matchCount": base_picks + 40, "winCount": base_picks / 2 + 20}),
            ];

            if rank_bucket == 1 {
                weekly_rows.extend([
                    serde_json::json!({"heroId": 1, "week": 44, "matchCount": base_picks + 50, "winCount": base_picks / 2 + 25}),
                    serde_json::json!({"heroId": 2, "week": 44, "matchCount": base_picks + 60, "winCount": base_picks / 2 + 30}),
                ]);
            }

            let payload = serde_json::json!({
                "data": {"heroStats": {"winWeek": weekly_rows}}
            });
            rows_by_rank.insert(
                rank_bucket,
                parse_stratz_hero_rank_stats(rank_bucket, &known_hero_ids, &payload).unwrap(),
            );
        }

        let (week, rows) = select_latest_common_rank_stats_week(&hero_ids, &rows_by_rank).unwrap();

        assert_eq!(week, 43);
        assert_eq!(rows.len(), 16);
        assert!(rows.iter().any(|row| {
            row.hero_id == 1 && row.rank_bucket == 1 && row.pick_count == 130 && row.win_count == 65
        }));
        assert!(rows.iter().any(|row| {
            row.hero_id == 2
                && row.rank_bucket == 8
                && row.pick_count == 840
                && row.win_count == 420
        }));
    }
}
