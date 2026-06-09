# Vibe Dota API Reference

This document lists the Python API routes currently exposed by
`service.api_server`, along with the recommended Tauri-side calling pattern.

## Overview

- Python API base URL: `http://127.0.0.1:8010`
- Route groups:
  - `input`: write/update/load operations
  - `output`: query/read operations
- All exposed service routes currently use `POST`
- Most responses use the shape:

```json
{
  "result": "..."
}
```

## Tauri Calling Pattern

Before using the Python-backed APIs from the frontend, start the local Python
API server through Tauri:

```ts
await invoke("start_python_api");
```

Then call one of the generic bridge commands:

```ts
await invoke("call_output_api", {
  route: "search_player",
  params: { personname: "Showkvk" },
});
```

```ts
await invoke("call_input_api", {
  route: "load_player",
  params: { account_id: 964736373 },
});
```

## Output APIs

These routes are backed by functions in `service/output_service.py`.

### `search_player`

- Route: `/output/search_player`
- Params:
  - `personname: string`
- Purpose: search OpenDota by player name
- Returns:

```json
{
  "result": {
    "avatar_url": 123456789
  }
}
```

- Notes:
  - The `result` value is an object mapping avatar URL to `account_id`
  - Frontend code will often want `Object.entries(result)`

### `get_hero_pool`

- Route: `/output/get_hero_pool`
- Params:
  - `account_id: number`
- Purpose: get the player's filtered hero pool
- Returns:

```json
{
  "result": [1, 2, 3]
}
```

- Notes:
  - Internally filters to heroes with `percent_rank > 0.9`
  - Internally filters to heroes with `score >= 4800`

### `get_recent_winrate`

- Route: `/output/get_recent_winrate`
- Params:
  - `account_id: number`
- Purpose: get recent player winrate
- Returns:

```json
{
  "result": 0.56
}
```

### `get_recent_kill`

- Route: `/output/get_recent_kill`
- Params:
  - `account_id: number`
- Purpose: get average recent kills
- Returns:

```json
{
  "result": 8.4
}
```

### `get_recent_death`

- Route: `/output/get_recent_death`
- Params:
  - `account_id: number`
- Purpose: get average recent deaths
- Returns:

```json
{
  "result": 4.1
}
```

### `get_recent_assists`

- Route: `/output/get_recent_assists`
- Params:
  - `account_id: number`
- Purpose: get average recent assists
- Returns:

```json
{
  "result": 12.8
}
```

### `get_average_benchmark`

- Route: `/output/get_average_benchmark`
- Params:
  - `hero_id: number`
  - `benchmark_key: string`
- Purpose: get the average benchmark value for a hero
- Allowed `benchmark_key` values:
  - `gold_per_min`
  - `xp_per_min`
  - `kills_per_min`
  - `last_hits_per_min`
  - `hero_damage_per_min`
  - `hero_healing_per_min`
  - `tower_damage`
- Returns:

```json
{
  "result": 534.2
}
```

### `get_hero_winrate_duration`

- Route: `/output/get_hero_winrate_duration`
- Params:
  - `hero_id: number`
- Purpose: get hero winrate by duration bin
- Returns:

```json
{
  "result": {
    "1200": 0.48,
    "1800": 0.52
  }
}
```

### `get_items_recommend`

- Route: `/output/get_items_recommend`
- Params:
  - `hero_id: number`
- Purpose: get hero item recommendations by game stage
- Returns:

```json
{
  "result": [
    { "tango": 120, "branches": 85 },
    { "boots": 210 },
    { "blink": 145 },
    { "moon_shard": 60 }
  ]
}
```

- Notes:
  - Result order is:
    - start
    - early
    - mid
    - late

### `get_counter_recommend_global`

- Route: `/output/get_counter_recommend_global`
- Params:
  - `hero_id: number`
- Purpose: get global counter recommendations for a hero
- Returns:

```json
{
  "result": [
    { "12": 0.61 },
    { "34": 0.58 }
  ]
}
```

### `get_counter_recommend_rank`

- Route: `/output/get_counter_recommend_rank`
- Params:
  - `hero_id: number`
  - `rank: number | null`
- Purpose: get counter recommendations adjusted by rank
- Returns:

```json
{
  "result": [
    { "12": 0.64 },
    { "34": 0.57 }
  ]
}
```

- Notes:
  - The API accepts rank text that may map to `None`
  - Use `null` on the frontend if you want no rank filter

### `get_wardmap_obs_radiant`

- Route: `/output/get_wardmap_obs_radiant`
- Params:
  - `account_id: number`
- Purpose: get observer ward map for radiant matches
- Returns:

```json
{
  "result": [
    { "x": 120, "y": 90, "count": 4 }
  ]
}
```

### `get_wardmap_sen_radiant`

- Route: `/output/get_wardmap_sen_radiant`
- Params:
  - `account_id: number`
- Purpose: get sentry ward map for radiant matches
- Returns:

```json
{
  "result": [
    { "x": 120, "y": 90, "count": 2 }
  ]
}
```

### `get_wardmap_obs_notradiant`

- Route: `/output/get_wardmap_obs_notradiant`
- Params:
  - `account_id: number`
- Purpose: get observer ward map for non-radiant matches
- Returns:

```json
{
  "result": [
    { "x": 120, "y": 90, "count": 3 }
  ]
}
```

### `get_wardmap_sen_notradiant`

- Route: `/output/get_wardmap_sen_notradiant`
- Params:
  - `account_id: number`
- Purpose: get sentry ward map for non-radiant matches
- Returns:

```json
{
  "result": [
    { "x": 120, "y": 90, "count": 1 }
  ]
}
```

## Input APIs

These routes are backed by functions in `service/input_service.py`.

### `load_all_static_data`

- Route: `/input/load_all_static_data`
- Params: none
- Purpose: ingest all static dataset content into the local database/cache
- Returns:

```json
{
  "result": 1
}
```

### `load_player`

- Route: `/input/load_player`
- Params:
  - `account_id: number`
- Purpose: ingest one player's data into the local database/cache
- Returns:

```json
{
  "result": 1
}
```

### `update_herores`

- Route: `/input/update_herores`
- Params: none
- Purpose: update hero data
- Returns:

```json
{
  "result": 1
}
```

- Notes:
  - The function and route currently use the spelling `update_herores`

### `update_matchups`

- Route: `/input/update_matchups`
- Params: none
- Purpose: update hero matchup data
- Returns:

```json
{
  "result": 1
}
```

### `update_hero_rank_stats`

- Route: `/input/update_hero_rank_stats`
- Params: none
- Purpose: update hero rank statistics
- Returns:

```json
{
  "result": 1
}
```

### `update_hero_item_popularity`

- Route: `/input/update_hero_item_popularity`
- Params: none
- Purpose: update hero item popularity data
- Returns:

```json
{
  "result": 1
}
```

### `update_hero_durations`

- Route: `/input/update_hero_durations`
- Params: none
- Purpose: update hero duration data
- Returns:

```json
{
  "result": 1
}
```

### `update_hero_benchmarks`

- Route: `/input/update_hero_benchmarks`
- Params: none
- Purpose: update hero benchmark data
- Returns:

```json
{
  "result": 1
}
```

### `clear_cache_trash`

- Route: `/input/clear_cache_trash`
- Params: none
- Purpose: clear regenerable cached API payloads
- Returns:

```json
1
```

- Notes:
  - This route currently returns a raw integer instead of `{ "result": ... }`
  - `1` means success, `0` means failure

### `clear_sql_trash`

- Route: `/input/clear_sql_trash`
- Params: none
- Purpose: clear older SQL dataset runs and keep only the latest few
- Returns:

```json
{
  "result": 1
}
```

## Auto-Exposed Route Rules

`service.api_server` auto-registers functions from `input_service` and
`output_service` using these rules:

- The function must be defined in that module
- The function name must not start with `_`
- The function name must not be in the exclusion list

That means helper functions such as `_json_result` are not exposed.

## Suggested Frontend-First APIs

If you want to start wiring UI quickly, these are the best first targets:

- `search_player`
- `load_player`
- `get_hero_pool`
- `get_recent_winrate`
- `get_recent_kill`
- `get_recent_death`
- `get_recent_assists`

They are easy to display in forms, cards, and lists.
