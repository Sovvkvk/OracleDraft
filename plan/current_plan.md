# DotaGo Database Plan

This document is the current source of truth for the database direction of the BP assistant.
It replaces the earlier fragmented notes and the earlier broad plan draft.

## Direction

- The current focus is the BP assistant only.
- The current engineering priority is the local OpenDota-backed database.
- Recommendation query logic, player-targeted analysis, API endpoints, and UI work are not the current implementation target.
- The immediate goal is to finish a clean, queryable, extensible schema before building more recommendation logic.

## Implemented Tables

### 1. `heroes`

Purpose:
- Static hero master table.
- Stores one latest version of hero base data.
- Does not use `run_id`.

Columns: api:get_heroes; hero_stat
- `hero_id`
- `name`
- `localized_name`
- `primary_attr`
- `attack_type`
- `roles`
- `base_health`
- `base_health_regen`
- `base_mana`
- `base_mana_regen`
- `base_armor`
- `base_mr`
- `base_attack_min`
- `base_attack_max`
- `base_str`
- `base_agi`
- `base_int`
- `str_gain`
- `agi_gain`
- `int_gain`
- `attack_range`
- `projectile_speed`
- `attack_rate`
- `base_attack_time`
- `attack_point`
- `move_speed`
- `turn_rate`
- `cm_enabled`
- `legs`
- `day_vision`
- `night_vision`

Implementation notes:
- Implemented in `sql/sql_methods.py`.
- `turn_rate` is nullable in the current SQLite schema because OpenDota can return `null`.

### 2. `dataset_runs`

Purpose:
- Tracks one ingestion lifecycle.
- Every run-level statistics table depends on this table.

Columns:
- `run_id`
- `source`
- `started_at`
- `finished_at`
- `status`
- `notes`

### 3. `hero_matchups`

Purpose:
- Stores hero-vs-hero matchup results for one ingestion run.
- Keeps the current counter foundation table.
- Stores uncertainty as winrate standard error, not the older `confidence` name.

Columns:
- `run_id`
- `hero_a_id`
- `hero_b_id`
- `games_played`
- `wins_for_a`
- `raw_winrate`
- `smoothed_winrate`
- `winrate_std_error`

### 4. `players`

Purpose:
- Stores the latest player identity and rank cache.
- Does not use `run_id`.
- Exists mainly for later player-targeted BP work.

Columns:
- `account_id`
- `steamid`
- `personaname`
- `name`
- `avatar`
- `avatarfull`
- `profileurl`
- `rank_tier`
- `leaderboard_rank`
- `computed_mmr`

### 5. `hero_rank_stats`

Purpose:
- Stores rank-bucket hero stats from OpenDota hero stats data.
- One row represents one hero in one rank bucket for one run.

Columns: api: hero_stat
- `run_id`
- `hero_id`
- `rank_bucket`
- `pick_count`
- `win_count`

### 6. `hero_item_popularity`

Purpose:
- Stores hero item popularity by game stage.
- Uses normalized rows instead of JSON blobs.

Columns:
- `run_id`
- `hero_id`
- `game_stage`
- `item_key`
- `item_count`

### 7. `hero_durations`

Purpose:
- Stores hero performance grouped by duration bins.
- One row represents one hero in one duration bucket for one run.

Columns:
- `run_id`
- `hero_id`
- `duration_bin`
- `games_played`
- `wins`

### 8. `hero_benchmarks`

Purpose:
- Stores benchmark-style hero performance metrics.
- One row represents one hero benchmark metric at one percentile for one run.

Columns:
- `run_id`
- `hero_id`
- `benchmark_key`
- `percentile`
- `benchmark_value`

### 9. `matches`

Purpose:
- Stores filtered public match metadata for later ranked match analysis.
- Current implementation treats this as a fact table keyed by `match_id`, not a run snapshot table.

Columns:
- `match_id`
- `match_seq_num`
- `radiant_win`
- `start_time`
- `duration`
- `lobby_type`
- `game_mode`
- `avg_rank_tier`
- `num_rank_tier`
- `cluster`

### 10. `match_lineups`

Purpose:
- Stores the radiant and dire hero lineups for each stored match.
- One row represents one hero slot on one side of one match.

Columns:
- `match_id`
- `side`
- `slot_index`
- `hero_id`

### 11. `hero_ranking`

Purpose:
- Stores player-specific hero ranking data for later player-targeted analysis.
- Does not use `run_id`.

Columns:
- `account_id`
- `hero_id`
- `score`
- `percent_rank`

Primary key:
- (`account_id`, `hero_id`)

### 12. `wardmap`

Purpose:
- Stores player ward placement map data for later player-targeted analysis.
- Does not use `run_id`.

Columns:
- `account_id`
- `ward_type`
- `is_radiant`
- `x`
- `y`
- `count`

Primary key:
- (`account_id`, `ward_type`, `is_radiant`, `x`, `y`)

### 13. `game_constants`

Purpose:
- Static dictionary table for OpenDota or dotaconstants resources.
- Stores reference data used to interpret IDs and fixed keys.
- Does not store run-level business statistics.
- Does not duplicate the `heroes` master table.

Columns:
- `resource_name`
- `entry_key`
- `payload_json`
- `source`
- `synced_at`

## Current Implementation Notes

- Core ingestion lives in `sql/sql_methods.py`.
- The local SQLite database path is `sql/dotacoach.db`.
- Runtime OpenDota cache files are stored under repository-root `api_data/`.
- Current cache helper paths are:
  - `api_data/heroes.json`
  - `api_data/hero_stats.json`
  - `api_data/matchups/{hero_id}.json`
  - `api_data/players/{account_id}.json`
  - `api_data/hero_items/{hero_id}_item_popularity.json`
- `api_data/hero_durations/{hero_id}_durations.json`
- `api_data/hero_benchmarks/{hero_id}_benchmarks.json`
- `api_data/matches/latest.json` and `api_data/matches/{less_than_match_id}.json`
- `api_data/players/{account_id}_hero_ranking.json`
- `api_data/players/{account_id}_{team}_wardmap.json`
- `run_full_ingest()` currently fetches the current core hero payloads, ingests `heroes`, `hero_matchups`, `hero_rank_stats`, and `hero_item_popularity`, marks the lifecycle `failed` when a step fails, and marks it `success` after that current core flow completes.
- `hero_durations`, `hero_benchmarks`, `matches`, `match_lineups`, `hero_ranking`, and `wardmap` already have table definitions and ingestion helpers in `sql/sql_methods.py`, but are not yet part of the current `run_full_ingest()` flow.
- `sql/tmp.py` is scratch API probing code, not the main ingestion path.

## Checker Direction

Recommended workflow:
- Use a lightweight checker during editing.
- Run a full check manually after a meaningful change set.
- Add a pre-commit or CI gate later when the core schema stabilizes.

Current lightweight commands:

```powershell
$env:PYTHONDONTWRITEBYTECODE='1'
python -c "from pathlib import Path; files=['sql/sql_methods.py','sql/tmp.py']; [compile(Path(f).read_text(encoding='utf-8'), f, 'exec') for f in files]; print('syntax ok')"
```

```powershell
$env:PYTHONDONTWRITEBYTECODE='1'
python -c "import sqlite3; import sql.sql_methods as sm; con=sqlite3.connect(':memory:'); cur=con.cursor(); sm.initialize_allTABLE(cur); print(sorted(r[0] for r in cur.execute('select name from sqlite_master where type=?', ('table',))))"
```

Full manual check:

```powershell
python -c "import sql.sql_methods as sm; raise SystemExit(0 if sm.run_full_ingest() else 1)"
```

Watcher rule for later:
- Debounce file saves.
- Run one checker at a time.
- Prefer latest-only output.
- Keep full OpenDota-backed ingestion as a deliberate manual checkpoint.

## Implemented But Not Yet In `run_full_ingest()`

- `hero_durations`
- `hero_benchmarks`
- `matches`
- `match_lineups`
- `hero_ranking`
- `wardmap`

These tables already have SQLite schema and at least one fetch/ingest helper in `sql/sql_methods.py`, but they are still outside the current default full-ingest path.

## Planned But Not Yet Implemented

- `game_constants`

## Removed Tables

These tables are no longer part of the current design:

- `hero_stat`
- `hero_pro_stats`
- `team_matches`
- `match_players`
- `match_picks_bans`

## Current Design Rules

- `heroes` is the static hero master table and does not use `run_id`.
- `players` stores only the latest player identity and rank cache and does not use `run_id`.
- Run-level hero statistics must be split by actual data shape instead of forced into one catch-all table.
- `hero_matchups`, `hero_rank_stats`, `hero_item_popularity`, `hero_durations`, and `hero_benchmarks` are run-level tables.
- `game_constants` is a static dictionary layer, not a run snapshot table and not a recommendation score table.
- Non-rank or non-targeted broad match data is not the current priority.
- `matches` is currently keyed by `match_id`, and `match_lineups` is keyed by (`match_id`, `side`, `slot_index`).
- `hero_ranking` is a player-hero profile table keyed by (`account_id`, `hero_id`), not a run snapshot table.
- `wardmap` is a player ward map table keyed by (`account_id`, `ward_type`, `is_radiant`, `x`, `y`).

## Immediate Next Design Order

1. Finalize `heroes` keys, constraints, and exact column meanings.
2. Finalize `players` keys and uniqueness behavior.
3. Finalize `hero_rank_stats` key design.
4. Finalize `hero_item_popularity` key design.
5. Decide which already-implemented tables should join `run_full_ingest()` next.
6. Finalize `game_constants` sync scope.
7. Finalize player-targeted ingest scope for `hero_ranking` and `wardmap`.
8. Revisit any remaining not-yet-implemented tables only after the current core schema is stable.

## Out of Scope For Now

- Local recommendation query logic
- Player-targeted recommendation logic
- Match ingestion implementation
- API endpoints
- UI work
- Minimap or in-game prediction
