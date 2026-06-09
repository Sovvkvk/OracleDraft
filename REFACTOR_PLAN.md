# Vibe Dota Refactor Plan

## Goal

Reduce the current runtime complexity while keeping the parts of local storage
that actually provide value.

Current runtime chain is too long for the product's real needs:

```text
React -> Tauri invoke -> Rust -> local HTTP -> Python API -> service layer -> sql layer -> OpenDota / SQLite
```

Target direction:

```text
React -> Tauri invoke -> Rust -> SQLite and/or OpenDota
```

The main idea is:

- keep local storage where it avoids expensive repeated API work
- remove Python from the runtime request path
- move runtime logic into Rust for a cleaner Tauri integration
- use direct OpenDota calls for highly dynamic player-side data

## Core Decisions

### 1. Keep a local database, but only for high-value cached data

The database is not the main problem.

The real problem is the number of runtime layers wrapped around it.

Local DB should remain for data that is:

- expensive to fetch repeatedly
- reused frequently
- relatively stable
- useful for local sorting, filtering, or derived calculations

### 2. Remove Python HTTP from the runtime chain

Python should no longer sit in the live app request path.

Planned runtime model:

- frontend talks to Tauri/Rust
- Rust reads from SQLite when local cached data makes sense
- Rust calls OpenDota directly when live remote data makes sense

Python may remain temporarily for migration or offline data ingestion, but it
should not remain a required runtime API server for the app.

### 3. Move runtime query logic to Rust

Functions currently living in Python service/query code should gradually be
rewritten in Rust, especially the ones used directly by the app UI.

Priority:

- runtime-facing query methods first
- data ingestion scripts second, only if still needed

## Data Source Strategy

### Use SQLite for stable, high-value hero/meta data

Keep local storage for data such as:

- `hero_matchups`
- `hero_benchmarks`
- `hero_rank_stats`
- `heroes`

Possible keepers depending on actual UI usage:

- `hero_item_popularity`
- `hero_durations`

These are good DB candidates because they:

- are reused often
- do not need constant real-time refresh
- are expensive or annoying to rebuild repeatedly
- support ranking/recommendation logic

### Use direct OpenDota calls for live player-side data

Prefer direct OpenDota requests for highly dynamic and frequently changing data
such as:

- player search
- player profile data
- recent player matches
- player match-derived live details
- wardmap if it is mainly tied to live player lookups rather than long-term local reuse

These do not need to go through a local DB unless repeated usage proves it is
worth caching.

## Table-Level Plan

### Keep

#### `hero_matchups`

Keep.

Reason:

- large and reused often
- useful for recommendation/counter calculations
- expensive to rebuild repeatedly from API calls

#### `hero_benchmarks`

Keep.

Reason:

- useful for repeated hero benchmark lookups
- stable enough to cache locally
- supports derived calculations

#### `hero_rank_stats`

Keep.

Reason:

- supports rank-adjusted matchup logic
- reusable and not highly volatile in app runtime terms

#### `heroes`

Keep, but simplify heavily.

New purpose:

- dictionary table only
- store just the minimal mapping needed by the app

Recommended schema:

```sql
CREATE TABLE heroes (
    hero_id INTEGER PRIMARY KEY,
    localized_name TEXT NOT NULL
);
```

Reason:

- app needs `hero_id -> localized_name`
- other hero fields are currently not providing enough value
- table should be slim and explicit

### Maybe Keep

#### `hero_item_popularity`

Do not delete automatically.

Decision depends on whether the frontend will frequently show build
recommendations.

If item recommendations remain a core feature, this table is worth keeping.

#### `hero_durations`

Do not delete automatically.

Decision depends on whether duration-based hero performance remains part of the
core app.

### Remove from long-term local storage

Likely candidates to remove from the long-term DB design:

- `players`
- `player_matches`
- `wardmap`

Reason:

- these are more dynamic and player-session specific
- better suited for direct API access unless repeated use proves caching value

### Remove or drastically simplify

#### `dataset_runs`

Current structure is likely too heavy for the real product needs.

Replace with something lighter if needed:

- one small metadata table
- or a simple manifest/config record
- or last-updated timestamps

The app likely does not need a full multi-run history model in its current
shape.

## Language / Runtime Refactor

### Remove from primary runtime path

These Python runtime layers should eventually stop being required for the live
desktop app flow:

- `service/api_server.py`
- `service/input_service.py`
- `service/output_service.py`

They may remain temporarily during migration, but the goal is for them to stop
being a required runtime bridge.

### Replace with Rust runtime modules

Rust should become the runtime integration layer for:

- local DB reads
- OpenDota HTTP calls
- query transformation used directly by the UI
- Tauri commands exposed to the frontend

## Frontend Implications

After refactor, frontend should ideally talk only to Tauri commands and not
care whether data came from:

- SQLite
- OpenDota

That source decision should stay inside Rust.

## Migration Order

Recommended order:

1. Freeze architecture expansion on the Python HTTP path.
2. Decide the final reduced table set.
3. Simplify DB schema, especially `heroes`.
4. Rebuild runtime queries in Rust for the app's real UI flows.
5. Move player/live data calls to direct OpenDota access from Rust.
6. Remove Python HTTP from required runtime usage.
7. Reclassify old Python code as migration tools, ingestion helpers, or legacy code.

## Practical First Refactor Targets

Best early candidates:

1. `search_player`
   Move toward direct OpenDota access from Rust or frontend-facing Rust commands.

2. player summary queries
   Use direct OpenDota instead of local DB tables.

3. hero recommendation logic
   Keep local DB-backed, but rewrite query logic in Rust.

4. hero dictionary usage
   Keep `heroes`, but reduce it to `hero_id + localized_name`.

## Summary

The new intended architecture is:

- SQLite stays, but only for data with clear caching and reuse value
- Python leaves the live runtime request path
- Rust becomes the main runtime backend for Tauri
- OpenDota remains the direct source for live player-centric data
- the DB is slimmed down instead of deleted entirely

This is a reduction refactor, not a total rewrite for its own sake.
