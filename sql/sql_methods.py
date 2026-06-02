import sqlite3

import os

import pathlib

import shutil

from concurrent import futures
import threading
import time

from datetime import datetime, timezone

import requests

import json

import math

PATH = pathlib.Path(__file__).parent / "database.db"

API_DATA = pathlib.Path(__file__).parent.parent / "api_data"

SCORE_TOLERANCE = 1e-9


def _env_float(name, default, *, min_value=None):
    raw_value = os.environ.get(name)

    if raw_value in (None, ""):
        return default

    try:
        value = float(raw_value)
    except ValueError:
        return default

    if min_value is not None:
        return max(value, min_value)

    return value


def _env_int(name, default, *, min_value=None):
    raw_value = os.environ.get(name)

    if raw_value in (None, ""):
        return default

    try:
        value = int(raw_value)
    except ValueError:
        return default

    if min_value is not None:
        return max(value, min_value)

    return value


OPEN_DOTA_MIN_INTERVAL_SECONDS = _env_float(
    "OPEN_DOTA_MIN_INTERVAL_SECONDS", 0.5, min_value=0.0
)
OPEN_DOTA_MAX_RETRIES = _env_int("OPEN_DOTA_MAX_RETRIES", 5, min_value=0)
OPEN_DOTA_MAX_CONCURRENT_TABLES = _env_int(
    "OPEN_DOTA_MAX_CONCURRENT_TABLES", 2, min_value=1
)
OPEN_DOTA_MAX_CONCURRENT_HERO_REQUESTS = _env_int(
    "OPEN_DOTA_MAX_CONCURRENT_HERO_REQUESTS", 4, min_value=1
)
OPEN_DOTA_CONNECTION_POOL_SIZE = max(
    OPEN_DOTA_MAX_CONCURRENT_TABLES * OPEN_DOTA_MAX_CONCURRENT_HERO_REQUESTS + 4,
    8,
)
OPEN_DOTA_USER_AGENT = os.environ.get(
    "OPEN_DOTA_USER_AGENT", "dotacoach-local-ingest/1.0"
)
_OPEN_DOTA_REQUEST_LOCK = threading.Lock()
_OPEN_DOTA_NEXT_REQUEST_AT = 0.0
_OPEN_DOTA_THREAD_LOCAL = threading.local()


# Core SQLite paths used by the local data foundation.


def _heroes_cache_path():
    return API_DATA / "heroes.json"


def _hero_stats_cache_path():
    return API_DATA / "hero_stats.json"


def _hero_matchups_dir():
    return API_DATA / "matchups"


def _hero_matchup_cache_path(hero_id):
    return _hero_matchups_dir() / f"{hero_id}.json"


def _players_cache_dir():
    return API_DATA / "players"


def _player_cache_path(account_id):
    return _players_cache_dir() / f"{account_id}.json"


def _player_matches_cache_path(account_id):
    return _players_cache_dir() / f"{account_id}_matches"


def _player_hero_ranking_cashe_path(account_id):
    return _players_cache_dir() / f"{account_id}_hero_ranking.json"


def _player_wardmap_cashe_path(account_id, team):
    return _players_cache_dir() / f"{account_id}_{team}_wardmap.json"


def _hero_items_cache_dir():
    return API_DATA / "hero_items"


def _hero_item_popularity_cache_path(hero_id):
    return _hero_items_cache_dir() / f"{hero_id}_item_popularity.json"


def _hero_durations_cashe_dir():
    return API_DATA / "hero_durations"


def _hero_durations_cashe_path(hero_id):
    return _hero_durations_cashe_dir() / f"{hero_id}_durations.json"


def _hero_benchmarks_cashe_dir():
    return API_DATA / "hero_benchmarks"


def _hero_benchmarks_cashe_path(hero_id):
    return _hero_benchmarks_cashe_dir() / f"{hero_id}_benchmarks.json"


def _matches_cashe_dir():
    return API_DATA / "matches"


def _matches_cashe_path(match_id):
    if match_id is None:
        return _matches_cashe_dir() / "latest.json"
    return _matches_cashe_dir() / f"{match_id}.json"


def _matches_first_match_id(matches):
    if not isinstance(matches, list) or not matches:
        return None

    first_match = matches[0]

    if not isinstance(first_match, dict):
        return None

    return first_match.get("match_id")


def _matches_cashe_path_for_matches(matches):
    first_match_id = _matches_first_match_id(matches)

    if first_match_id is None:
        return None

    return _matches_cashe_path(first_match_id)


def _clear_directory_contents(path, *, keep_names=()):
    path.mkdir(parents=True, exist_ok=True)
    keep_names = set(keep_names)

    for child in path.iterdir():
        if child.name in keep_names:
            continue

        if child.is_dir() and not child.is_symlink():
            shutil.rmtree(child)
        else:
            child.unlink()

    return 1


def clear_api_data_trash():
    """Clear cached OpenDota API payloads that can be safely regenerated.

    Keeps:
        - ``api_data/matches/latest.json``

    Removes:
        - all files under hero benchmark, duration, item, matchup, and player
          cache directories
        - ``api_data/heroes.json``
        - ``api_data/hero_stats.json``
        - archived match pages under ``api_data/matches``

    Returns:
        ``1`` on success. Otherwise prints the error and returns ``0``.
    """

    try:
        for path in (
            _hero_benchmarks_cashe_dir(),
            _hero_durations_cashe_dir(),
            _hero_items_cache_dir(),
            _hero_matchups_dir(),
            _players_cache_dir(),
        ):
            _clear_directory_contents(path)

        for path in (_hero_stats_cache_path(), _heroes_cache_path()):
            if path.exists():
                path.unlink()

        _clear_directory_contents(_matches_cashe_dir(), keep_names=("latest.json",))
        return 1
    except OSError as e:
        print(f"clear_api_data_trash: {e}")
        return 0


def _matches_cashe_paths_for_ingest():
    matches_dir = _matches_cashe_dir()

    if not matches_dir.exists():
        return []

    paths = []
    latest_path = _matches_cashe_path(None)

    if latest_path.exists():
        paths.append(latest_path)

    numeric_paths = []

    for path in matches_dir.glob("*.json"):
        if path.name == "latest.json":
            continue

        try:
            match_id = int(path.stem)
        except ValueError:
            continue

        numeric_paths.append((match_id, path))

    paths.extend(
        path
        for _, path in sorted(numeric_paths, key=lambda item: item[0], reverse=True)
    )

    return paths


def _archive_latest_matches_cache(new_matches):
    latest_path = _matches_cashe_path(None)

    if not latest_path.exists():
        return 1

    with open(latest_path, "r", encoding="utf-8") as f:
        cached_matches = json.load(f)

    if _matches_first_match_id(cached_matches) == _matches_first_match_id(new_matches):
        return 1

    archived_path = _matches_cashe_path_for_matches(cached_matches)

    if archived_path is None or archived_path == latest_path:
        return 1

    if archived_path.exists():
        return 1

    latest_path.rename(archived_path)
    return 1


def _write_matches_cache(less_than_match_id, matches):
    if not matches:
        return None

    if less_than_match_id is None:
        if not _archive_latest_matches_cache(matches):
            return None

        cache_path = _matches_cashe_path(None)
    else:
        cache_path = _matches_cashe_path_for_matches(matches)

        if cache_path is None:
            return None

    with open(cache_path, "w", encoding="utf-8") as f:
        json.dump(matches, f)

    return cache_path


def _get_and_cache_matches(less_than_match_id):
    _matches_cashe_dir().mkdir(parents=True, exist_ok=True)

    params = {}

    if less_than_match_id is not None:
        params["less_than_match_id"] = less_than_match_id

    try:
        res = _opendota_get(
            "https://api.opendota.com/api/publicMatches",
            params=params,
            timeout=20,
        )

        res.raise_for_status()
        matches = res.json()
        cache_path = _write_matches_cache(less_than_match_id, matches)

        if matches and cache_path is None:
            print("get_matches: No match_id found in fetched matches.")
            return (0, None, None)

        return (1, matches, cache_path)
    except (OSError, ValueError, requests.RequestException) as e:
        print(e)
        return (0, None, None)


def _wait_for_open_dota_request_slot():
    global _OPEN_DOTA_NEXT_REQUEST_AT

    while True:
        with _OPEN_DOTA_REQUEST_LOCK:
            now = time.monotonic()

            if now >= _OPEN_DOTA_NEXT_REQUEST_AT:
                _OPEN_DOTA_NEXT_REQUEST_AT = now + OPEN_DOTA_MIN_INTERVAL_SECONDS
                return

            sleep_for = _OPEN_DOTA_NEXT_REQUEST_AT - now

        time.sleep(sleep_for)


def _opendota_retry_delay(response, attempt):
    retry_after = None if response is None else response.headers.get("Retry-After")

    if retry_after is not None:
        try:
            return max(float(retry_after), OPEN_DOTA_MIN_INTERVAL_SECONDS)
        except ValueError:
            pass

    return min(OPEN_DOTA_MIN_INTERVAL_SECONDS * (2**attempt), 8.0)


def _opendota_session():
    session = getattr(_OPEN_DOTA_THREAD_LOCAL, "session", None)

    if session is None:
        session = requests.Session()
        adapter = requests.adapters.HTTPAdapter(
            pool_connections=OPEN_DOTA_CONNECTION_POOL_SIZE,
            pool_maxsize=OPEN_DOTA_CONNECTION_POOL_SIZE,
        )
        session.mount("http://", adapter)
        session.mount("https://", adapter)
        session.headers.update({"User-Agent": OPEN_DOTA_USER_AGENT})
        _OPEN_DOTA_THREAD_LOCAL.session = session

    return session


def _opendota_get(url, *, params=None, timeout=30):
    last_error = None

    for attempt in range(OPEN_DOTA_MAX_RETRIES + 1):
        _wait_for_open_dota_request_slot()

        try:
            res = _opendota_session().get(url, params=params, timeout=timeout)

            if res.status_code == 429:
                last_error = requests.HTTPError(
                    f"429 Client Error: Too Many Requests for url: {res.url}"
                )

                if attempt == OPEN_DOTA_MAX_RETRIES:
                    raise last_error

                time.sleep(_opendota_retry_delay(res, attempt))
                continue

            res.raise_for_status()
            return res
        except requests.RequestException as e:
            last_error = e
            status_code = getattr(getattr(e, "response", None), "status_code", None)

            if attempt == OPEN_DOTA_MAX_RETRIES or status_code not in (
                None,
                429,
                500,
                502,
                503,
                504,
            ):
                raise

            time.sleep(_opendota_retry_delay(getattr(e, "response", None), attempt))

    raise last_error


def initialize_allTABLE(cur):
    """Create core SQLite tables if they do not exist.

    Args:
        cur: SQLite cursor used to inspect existing tables and create
            any missing core tables.

    Tables managed:
        - heroes
        - dataset_runs
        - hero_matchups
        - players
        - player_matches
        - hero_rank_stats
        - hero_item_popularity
        - hero_durations
        - hero_benchmarks
        - matches
        - match_lineups
        - hero_ranking
        - wardmap

    This function is idempotent at the table level: it checks existing table
    names and only executes CREATE TABLE for missing ones.
    """

    # Check which core tables already exist before creating missing ones.

    cur.execute("""
                SELECT name 
                FROM sqlite_master
                WHERE type='table' AND name IN (
                    'heroes',
                    'dataset_runs',
                    'players',
                    'player_matches',
                    'hero_rank_stats',
                    'hero_item_popularity',
                    'hero_durations',
                    'hero_benchmarks',
                    'matches',
                    'match_lineups',
                    'hero_ranking',
                    'wardmap',
                    'hero_matchups'
                )
                """)

    existing_table_names = {t[0] for t in cur.fetchall()}

    if "heroes" not in existing_table_names:
        cur.execute("""CREATE TABLE heroes(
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
            
            PRIMARY KEY(hero_id)
            )""")

    if "dataset_runs" not in existing_table_names:
        cur.execute("""CREATE TABLE dataset_runs(
            run_id INTEGER,
            source TEXT NOT NULL,
            started_at TEXT NOT NULL,
            finished_at TEXT,
            status TEXT NOT NULL CHECK(status IN ('running', 'success', 'failed')),
            notes TEXT DEFAULT '',
            
            
            
            PRIMARY KEY(run_id)
            )""")

    if "players" not in existing_table_names:
        cur.execute("""CREATE TABLE players(
            account_id INTEGER NOT NULL,
            steamid INTEGER,
            personaname TEXT,
            name TEXT,
            avatar TEXT,
            avatarfull TEXT,
            profileurl TEXT,
            rank_tier INTEGER,
            leaderboard_rank INTEGER,
            computed_mmr REAL,

            PRIMARY KEY(account_id)
            )""")

    if "player_matches" not in existing_table_names:
        cur.execute("""CREATE TABLE player_matches(
            account_id INTEGER NOT NULL,
            match_id INTEGER NOT NULL,
            player_slot INTEGER NOT NULL,
            radiant_win INTEGER NOT NULL,
            game_mode INTEGER,
            lobby_type INTEGER,
            duration INTEGER NOT NULL,
            hero_id INTEGER NOT NULL,
            start_time INTEGER NOT NULL,
            version INTEGER,
            kills INTEGER NOT NULL,
            deaths INTEGER NOT NULL,
            assists INTEGER NOT NULL,
            average_rank INTEGER,
            leaver_status INTEGER,
            party_size INTEGER,
            hero_variant INTEGER,

            PRIMARY KEY(account_id, match_id)
            )""")

    if "hero_rank_stats" not in existing_table_names:
        cur.execute("""CREATE TABLE hero_rank_stats(
            run_id INTEGER NOT NULL,
            hero_id INTEGER NOT NULL,
            rank_bucket TEXT NOT NULL,
            pick_count INTEGER NOT NULL,
            win_count INTEGER NOT NULL,

            PRIMARY KEY(run_id, hero_id, rank_bucket)
            )""")

    if "hero_item_popularity" not in existing_table_names:
        cur.execute("""CREATE TABLE hero_item_popularity(
            run_id INTEGER NOT NULL,
            hero_id INTEGER NOT NULL,
            game_stage TEXT NOT NULL,
            item_key TEXT NOT NULL,
            item_count INTEGER NOT NULL,

            PRIMARY KEY(run_id, hero_id, game_stage, item_key)
            )""")

    if "hero_durations" not in existing_table_names:
        cur.execute("""CREATE TABLE hero_durations(
            run_id INTEGER NOT NULL,
            hero_id INTEGER NOT NULL,
            duration_bin INTEGER NOT NULL,
            games_played INTEGER NOT NULL,
            wins INTEGER NOT NULL,

            PRIMARY KEY(run_id, hero_id, duration_bin)
            )""")

    if "hero_benchmarks" not in existing_table_names:
        cur.execute("""CREATE TABLE hero_benchmarks(
            run_id INTEGER NOT NULL,
            hero_id INTEGER NOT NULL,
            benchmark_key TEXT NOT NULL,
            percentile REAL NOT NULL,
            benchmark_value REAL NOT NULL,

            CHECK(percentile >= 0 AND percentile <= 1),
            PRIMARY KEY(run_id, hero_id, benchmark_key, percentile)
            )""")

    if "matches" not in existing_table_names:
        cur.execute("""CREATE TABLE matches(
            match_id INTEGER NOT NULL,
            match_seq_num INTEGER,
            radiant_win INTEGER NOT NULL,
            start_time INTEGER NOT NULL,
            duration INTEGER NOT NULL,
            lobby_type INTEGER,
            game_mode INTEGER,
            avg_rank_tier INTEGER,
            num_rank_tier INTEGER,
            cluster INTEGER,

            PRIMARY KEY(match_id)
            )""")

    if "match_lineups" not in existing_table_names:
        cur.execute("""CREATE TABLE match_lineups(
            match_id INTEGER NOT NULL,
            side TEXT NOT NULL CHECK(side IN ('radiant', 'dire')),
            slot_index INTEGER NOT NULL,
            hero_id INTEGER NOT NULL,

            PRIMARY KEY(match_id, side, slot_index)
            )""")

    if "hero_ranking" not in existing_table_names:
        cur.execute("""CREATE TABLE hero_ranking(
            account_id INTEGER NOT NULL,
            hero_id INTEGER NOT NULL,
            score REAL,
            percent_rank REAL,

            PRIMARY KEY(account_id, hero_id)
            )""")

    if "wardmap" not in existing_table_names:
        cur.execute("""CREATE TABLE wardmap(
            account_id INTEGER NOT NULL,
            ward_type TEXT NOT NULL,
            is_radiant INTEGER NOT NULL,
            x INTEGER NOT NULL,
            y INTEGER NOT NULL,
            count INTEGER NOT NULL,

            PRIMARY KEY(account_id, ward_type, is_radiant, x, y)
            )""")

    if "hero_matchups" not in existing_table_names:
        cur.execute("""CREATE TABLE hero_matchups(
            run_id INTEGER NOT NULL,
            hero_a_id INTEGER NOT NULL,
            hero_b_id INTEGER NOT NULL,
            games_played INTEGER NOT NULL,
            wins_for_a INTEGER NOT NULL,
            raw_winrate REAL,
            
            CHECK(hero_b_id!=hero_a_id),
            CHECK(games_played>=wins_for_a),
            CHECK(raw_winrate>=0 AND raw_winrate<=1),
            
            PRIMARY KEY(run_id, hero_a_id, hero_b_id)
            
            )""")

    return 1


# TABLE: dataset_runs


def start_new_lifecycle(run_id, source, notes, cur):
    """Insert a new dataset run row in the running state.

    Args:
        run_id: Integer identifier for the new dataset run.
        source: Data source label (for example, "opendota").
        notes: Free-text notes attached to the run row.
        cur: sqlite3 cursor within the active ingestion transaction.

    Returns:
        The run_id that was inserted.
    """

    cur.execute(
        """
                INSERT INTO dataset_runs (run_id, source, started_at, notes, status) 
                VALUES (?, ?, ?, ?, ?)
                
                """,
        (run_id, source, datetime.now(timezone.utc), notes, "running"),
    )

    return run_id


def get_current_run_id(cur):
    """Return the latest run identifier stored in ``dataset_runs``.

    Args:
        cur: SQLite cursor for the current database connection.

    Returns:
        The maximum ``run_id`` already stored in ``dataset_runs``.
        Returns ``0`` when the table has no rows yet.
    """
    cur.execute("""
                SELECT MAX(run_id) FROM dataset_runs
                
                """)

    row = cur.fetchone()

    if row is None or row[0] is None:
        return 0
    else:
        return row[0]


def get_status(cur):
    """Return the status of the latest dataset run.

    Args:
        cur: SQLite cursor for the current database connection.

    Returns:
        The status string for the latest run, or ``None`` when no runs exist.
    """
    cur.execute("""
                SELECT status FROM dataset_runs
                WHERE run_id = (
                    SELECT MAX(run_id)
                    FROM dataset_runs
                )
                
                """)

    row = cur.fetchone()

    if row is None:
        return None
    else:
        return row[0]


def check_lifecycle_ok(cur):
    """Return whether the latest lifecycle has not failed."""

    return get_status(cur) != "failed"


def current_life_success(cur):
    """Mark the latest dataset run as successful.

    Args:
        cur: SQLite cursor for the current database connection.
    """
    # Set status.
    cur.execute("""
                UPDATE dataset_runs
                SET status = 'success'
                WHERE run_id = (
                    SELECT MAX(run_id)
                    FROM dataset_runs
                ) 
                
                """)

    # Set finish time.
    cur.execute("""
                UPDATE dataset_runs
                SET finished_at = datetime('now')
                WHERE run_id = (
                    SELECT MAX(run_id)
                    FROM dataset_runs
                )
                """)

    return 1


def current_life_failed(cur):
    """Mark the latest dataset run as failed.

    Args:
        cur: SQLite cursor for the current database connection.
    """

    cur.execute("""
                UPDATE dataset_runs
                SET status = 'failed'
                WHERE run_id = (
                    SELECT MAX(run_id)
                    FROM dataset_runs
                )
                
                """)

    cur.execute("""
                UPDATE dataset_runs
                SET finished_at = datetime('now')
                WHERE run_id = (
                    SELECT MAX(run_id)
                    FROM dataset_runs
                )
                """)

    return 1


# TABLE: heroes


def get_heroes():
    """Fetch the OpenDota hero list and cache it locally.

    Returns:
        ``1`` on success. Otherwise returns ``0``.
    """

    API_DATA.mkdir(exist_ok=True)

    # Get hero data.
    try:
        res = _opendota_get("https://api.opendota.com/api/heroes", timeout=20)
        res.raise_for_status()
        with open(_heroes_cache_path(), "w", encoding="utf-8") as f:
            json.dump(res.json(), f)
            return 1
    except requests.RequestException as e:
        print(e)
        return 0


def get_heroStats():
    API_DATA.mkdir(exist_ok=True)
    try:
        res = _opendota_get("https://api.opendota.com/api/heroStats", timeout=20)
        res.raise_for_status()
        with open(_hero_stats_cache_path(), "w", encoding="utf-8") as f:
            json.dump(res.json(), f)
            return 1
    except requests.RequestException as e:
        print(e)
        return 0


def ingest_heroes(cur):
    """Refresh cached hero data and upsert rows into ``heroes``.

    Args:
        cur: SQLite cursor within the active ingestion transaction.

    Returns:
        ``0`` when hero fetching fails or the run is no longer active.
        Returns ``1`` after writing hero rows successfully.
    """

    API_DATA.mkdir(exist_ok=True)
    heroesPath = _heroes_cache_path()
    heroStatPath = _hero_stats_cache_path()

    if not heroesPath.exists():
        if get_heroes() == 0:
            print("ingest_heroes: Fail to get_heroes.")
            current_life_failed(cur)
            return 0

    if not heroStatPath.exists():
        if get_heroStats() == 0:
            print("ingest_hero: Fail to get_heroStats.")
            current_life_failed(cur)
            return 0

    if get_status(cur) != "running":
        return 0

    with open(heroesPath, "r", encoding="utf-8") as f:
        Heroes = json.load(f)

    with open(heroStatPath, "r", encoding="utf-8") as f:
        HeroStat = json.load(f)

    for hero, heroStat in zip(Heroes, HeroStat):
        cur.execute(
            """
                    INSERT OR REPLACE INTO heroes
                    
                    (hero_id, name, localized_name, primary_attr,
                    attack_type, legs, roles, base_health, base_health_regen,
                    base_mana, base_mana_regen, base_armor,
                    base_mr, base_attack_min, base_attack_max,
                    base_str, base_agi, base_int, str_gain, agi_gain,
                    int_gain, attack_range, projectile_speed,
                    attack_rate, base_attack_time, attack_point,
                    move_speed, turn_rate, cm_enabled,
                    day_vision, night_vision)
                    
                    VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                    ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                    ?, ?)
                    """,
            (
                hero["id"],
                hero["name"],
                hero["localized_name"],
                hero["primary_attr"],
                hero["attack_type"],
                hero["legs"],
                json.dumps(hero["roles"]),
                heroStat["base_health"],
                heroStat["base_health_regen"],
                heroStat["base_mana"],
                heroStat["base_mana_regen"],
                heroStat["base_armor"],
                heroStat["base_mr"],
                heroStat["base_attack_min"],
                heroStat["base_attack_max"],
                heroStat["base_str"],
                heroStat["base_agi"],
                heroStat["base_int"],
                heroStat["str_gain"],
                heroStat["agi_gain"],
                heroStat["int_gain"],
                heroStat["attack_range"],
                heroStat["projectile_speed"],
                heroStat["attack_rate"],
                heroStat["base_attack_time"],
                heroStat["attack_point"],
                heroStat["move_speed"],
                heroStat["turn_rate"],
                heroStat["cm_enabled"],
                heroStat["day_vision"],
                heroStat["night_vision"],
            ),
        )

    return 1


# TABLE: hero_matchups


def get_hero_matchups(hero_id):
    """Fetch one hero's matchup payload and cache it to disk.

    Args:
        hero_id: Subject hero ID.

    Returns:
        ``1`` on success. Otherwise returns ``0``.
    """

    path = _hero_matchups_dir()
    path.mkdir(parents=True, exist_ok=True)

    try:
        res = _opendota_get(
            f"https://api.opendota.com/api/heroes/{hero_id}/matchups", timeout=30
        )
        res.raise_for_status()

        with open(_hero_matchup_cache_path(hero_id), "w", encoding="utf-8") as f:
            json.dump(res.json(), f)
        return 1
    except requests.RequestException as e:
        print(e)
        return 0


def get_all_hero_matchups():
    """Fetch matchup payloads for every hero in the cached hero list.

    Returns:
        ``1`` when every hero matchup payload is fetched successfully.
        Otherwise returns ``0``.
    """

    heroes_path = _heroes_cache_path()

    if not heroes_path.exists():
        if not get_heroes():
            print("get_all_hero_matchups: Fail to get heroes.")
            return 0

    with open(heroes_path, "r", encoding="utf-8") as f:
        heroes = json.load(f)

    for hero in heroes:
        hero_id = hero["id"]

        if _hero_matchup_cache_path(hero_id).exists():
            continue

        if not get_hero_matchups(hero_id):
            print(f"get_all_hero_matchups: Fail to get matchups for hero_id={hero_id}.")
            return 0

    return 1


def ingest_hero_matchups(run_id, hero_a_id, cur):
    """Load one hero's cached matchup file and write rows into SQLite.

    Args:
        run_id: Dataset run identifier for this snapshot.
        hero_a_id: Subject hero ID whose matchup rows are ingested.
        cur: sqlite3 cursor within the active ingestion transaction.

    Returns:
        Number of matchup rows written for this hero.
        Returns 0 when matchup data cannot be fetched.
    """

    path = _hero_matchup_cache_path(hero_a_id)

    if not path.exists():
        print(f"ingest_hero_matchups: Missing cached matchups for hero_id={hero_a_id}.")
        current_life_failed(cur)
        return 0
    with open(path, "r", encoding="utf-8") as f:
        hero_matchups = json.load(f)

    if hero_matchups == None:
        print("ingest_hero_matchups: Fail to get hero_matchups.")
        current_life_failed(cur)
        return 0

    count_change = 0

    for matchup in hero_matchups:

        cur.execute(
            """
                    INSERT OR REPLACE INTO hero_matchups
                    (
                        run_id, hero_a_id, hero_b_id, games_played,
                        wins_for_a, raw_winrate
                    )
                    VALUES(?, ?, ?, ?, ?, ?)
                    """,
            (
                run_id,
                hero_a_id,
                matchup["hero_id"],
                matchup["games_played"],
                matchup["wins"],
                (
                    None
                    if matchup["games_played"] == 0
                    else (matchup["wins"] / matchup["games_played"])
                ),
            ),
        )
        count_change += 1

    return count_change


def ingest_all_hero_matchups(run_id, cur):
    """Ingest matchup rows for every cached hero while the run is active.

    Args:
        run_id: Dataset run identifier for this snapshot.
        cur: SQLite cursor within the active ingestion transaction.
    """

    if get_status(cur) != "running":
        return 0

    if not get_all_hero_matchups():
        print("ingest_all_hero_matchups: Fail to get all hero matchups.")
        current_life_failed(cur)
        return 0

    with open(_heroes_cache_path(), "r", encoding="utf-8") as f:
        Heroes = json.load(f)

    for hero in Heroes:
        if get_status(cur) != "running":
            return 0

        if not ingest_hero_matchups(run_id, hero["id"], cur):
            print(
                f"ingest_all_hero_matchups: Fail to ingest matchups for hero_id={hero['id']}."
            )
            return 0

    return 1


# TABLE: players


def get_player(account_id):
    path = _players_cache_dir()
    path.mkdir(parents=True, exist_ok=True)

    try:
        res = _opendota_get(
            f"https://api.opendota.com/api/players/{account_id}", timeout=30
        )

        res.raise_for_status()

        with open(_player_cache_path(account_id), "w", encoding="utf-8") as f:
            json.dump(res.json(), f)
        return 1
    except requests.RequestException as e:
        print(e)
        return 0


def ingest_player(cur, account_id):
    path = _player_cache_path(account_id)

    if not path.exists():
        if not get_player(account_id):
            print("ingest_player: Fail to get player.")
            return 0
    with open(path, encoding="utf-8") as f:
        player = json.load(f)

    if player == None:
        print("ingest_player: Fail to get player.")
        return 0

    profile = player["profile"]

    cur.execute(
        """
        INSERT OR REPLACE INTO players
        (
            account_id, steamid, personaname, name,
            avatar, avatarfull, profileurl, rank_tier,
            leaderboard_rank, computed_mmr
        )
        VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        """,
        (
            profile["account_id"],
            profile["steamid"],
            profile["personaname"],
            profile["name"],
            profile["avatar"],
            profile["avatarfull"],
            profile["profileurl"],
            player["rank_tier"],
            player["leaderboard_rank"],
            player["computed_mmr"],
        ),
    )

    return 1


# TABLE player_matches


def get_player_matches(account_id):
    path = _players_cache_dir()
    path.mkdir(parents=True, exist_ok=True)

    try:
        res = _opendota_get(
            f"https://api.opendota.com/api/players/{account_id}/matches",
            params={
                "limit": 50,
                "game_mode": 22,
                "lobby_type": 7,
            },
            timeout=30,
        )

        res.raise_for_status()

        with open(_player_matches_cache_path(account_id), "w", encoding="utf-8") as f:
            json.dump(res.json(), f)
        return 1
    except requests.RequestException as e:
        print(e)
        return 0


def ingest_player_matches(cur, account_id):
    path = _player_matches_cache_path(account_id)

    if not path.exists():
        if not get_player_matches(account_id):
            print("ingest_player_matches: Fail to get player matches.")
            return 0

    with open(path, "r", encoding="utf-8") as f:
        player_matches = json.load(f)

    if player_matches == None:
        print("ingest_player_matches: Fail to get player matches.")
        return 0

    for player_match in player_matches:
        cur.execute(
            """
            INSERT OR REPLACE INTO player_matches
            (
                account_id, match_id, player_slot, radiant_win,
                game_mode, lobby_type, duration, hero_id,
                start_time, version, kills, deaths,
                assists, average_rank, leaver_status, party_size,
                hero_variant
            )
            VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """,
            (
                account_id,
                player_match["match_id"],
                player_match["player_slot"],
                player_match["radiant_win"],
                player_match["game_mode"],
                player_match["lobby_type"],
                player_match["duration"],
                player_match["hero_id"],
                player_match["start_time"],
                player_match["version"],
                player_match["kills"],
                player_match["deaths"],
                player_match["assists"],
                player_match["average_rank"],
                player_match["leaver_status"],
                player_match["party_size"],
                player_match["hero_variant"],
            ),
        )

    return 1


# TABLE hero_rank_stats


def ingest_all_hero_rank_stats(cur, run_id):
    hero_stats = _hero_stats_cache_path()

    if not hero_stats.exists():
        if not get_heroStats():
            print("ingest_all_hero_rank_stats: Fail to get heroStats.")
            current_life_failed(cur)
            return 0
    with open(hero_stats, encoding="utf-8") as f:
        stats = json.load(f)

    if stats == None:
        print("ingest_all_hero_rank_stats: Fail to ingest hero rank stats.")
        current_life_failed(cur)
        return 0

    for stat in stats:
        for rank in range(1, 9):
            cur.execute(
                """
                    INSERT OR REPLACE INTO hero_rank_stats
                    (
                        run_id, hero_id, rank_bucket, pick_count, win_count
                    
                    )
                    VALUES(?, ?, ?, ?, ?)
                
                    """,
                (run_id, stat["id"], rank, stat[f"{rank}_pick"], stat[f"{rank}_win"]),
            )

    return 1


# TABLE hero_item_popularity


def get_hero_item_popularity(hero_id):

    path = _hero_items_cache_dir()

    path.mkdir(parents=True, exist_ok=True)

    try:
        res = _opendota_get(
            f"https://api.opendota.com/api/heroes/{hero_id}/itemPopularity"
        )

        res.raise_for_status()

        with open(
            _hero_item_popularity_cache_path(hero_id), "w", encoding="utf-8"
        ) as f:
            json.dump(res.json(), f)
        return 1
    except requests.RequestException as e:
        print(e)
        return 0


def get_all_hero_item_popularity():
    """Fetch item popularity payloads for every hero in the cached hero list.

    Returns:
        ``1`` when every hero item popularity payload is fetched successfully.
        Otherwise returns ``0``.
    """

    heroes_path = _heroes_cache_path()

    if not heroes_path.exists():
        if not get_heroes():
            print("get_all_hero_item_popularity: Fail to get heroes.")
            return 0

    with open(heroes_path, "r", encoding="utf-8") as f:
        heroes = json.load(f)

    for hero in heroes:
        hero_id = hero["id"]

        if _hero_item_popularity_cache_path(hero_id).exists():
            continue

        if not get_hero_item_popularity(hero_id):
            print(
                "get_all_hero_item_popularity: "
                f"Fail to get item popularity for hero_id={hero_id}."
            )
            return 0

    return 1


def ingest_hero_item_popularity(cur, run_id, hero_id):
    path = _hero_item_popularity_cache_path(hero_id)

    if not path.exists():
        if not get_hero_item_popularity(hero_id):
            print("ingest_hero_item_popularity: Fail to get hero item popularity.")
            current_life_failed(cur)
            return 0
    with open(path, encoding="utf-8") as f:
        hero_itemPopu = json.load(f)

    if hero_itemPopu == None:
        print("ingest_hero_item_popularity: Fail to get hero item popularity.")
        current_life_failed(cur)
        return 0

    start_game = hero_itemPopu["start_game_items"]
    early_game = hero_itemPopu["early_game_items"]
    mid_game = hero_itemPopu["mid_game_items"]
    late_game = hero_itemPopu["late_game_items"]

    for item in start_game:
        cur.execute(
            """
                    INSERT OR REPLACE INTO hero_item_popularity
                    (
                        run_id, hero_id, game_stage, item_key, item_count
                    )
                    VALUES(?, ?, ?, ?, ?)
                    """,
            (
                run_id,
                hero_id,
                "start",
                int(item),
                start_game[item],
            ),
        )

    for item in early_game:
        cur.execute(
            """
                    INSERT OR REPLACE INTO hero_item_popularity
                    (
                        run_id, hero_id, game_stage, item_key, item_count
                    )
                    VALUES(?, ?, ?, ?, ?)
                    """,
            (
                run_id,
                hero_id,
                "early",
                int(item),
                early_game[item],
            ),
        )

    for item in mid_game:
        cur.execute(
            """
                    INSERT OR REPLACE INTO hero_item_popularity
                    (
                        run_id, hero_id, game_stage, item_key, item_count
                    )
                    VALUES(?, ?, ?, ?, ?)
                    """,
            (
                run_id,
                hero_id,
                "mid",
                int(item),
                mid_game[item],
            ),
        )

    for item in late_game:
        cur.execute(
            """
                    INSERT OR REPLACE INTO hero_item_popularity
                    (
                        run_id, hero_id, game_stage, item_key, item_count
                    )
                    VALUES(?, ?, ?, ?, ?)
                    """,
            (
                run_id,
                hero_id,
                "late",
                int(item),
                late_game[item],
            ),
        )

    return 1


def ingest_all_hero_item_popularity(cur, run_id):
    cur.execute("""
                SELECT hero_id FROM heroes
                """)
    hero_ids = cur.fetchall()

    for row in hero_ids:
        if not ingest_hero_item_popularity(cur, run_id, row[0]):
            print(
                "ingest_all_hero_item_popularity: Fail to ingest hero item popularity."
            )
            return 0

    return 1


# TABLE hero_durations


def get_hero_durations(hero_id):
    path = _hero_durations_cashe_dir()

    path.mkdir(parents=True, exist_ok=True)

    try:
        res = _opendota_get(f"https://api.opendota.com/api/heroes/{hero_id}/durations")

        res.raise_for_status()

        with open(_hero_durations_cashe_path(hero_id), "w", encoding="utf-8") as f:
            json.dump(res.json(), f)

        return 1
    except requests.RequestException as e:
        print(e)
        return 0


def get_all_hero_durations():
    heroes_path = _heroes_cache_path()

    if not heroes_path.exists():
        if not get_heroes():
            print("get_all_hero_durations: Fail to get heroes.")
            return 0

    with open(heroes_path, "r", encoding="utf-8") as f:
        heroes = json.load(f)

    for hero in heroes:
        hero_id = hero["id"]

        if _hero_durations_cashe_path(hero_id).exists():
            continue

        if not get_hero_durations(hero_id):
            print(
                "get_all_hero_durations: "
                f"Fail to get hero durations for hero_id={hero_id}."
            )
            return 0

    return 1


def ingest_hero_durations(cur, run_id, hero_id):
    path = _hero_durations_cashe_path(hero_id)

    if not path.exists():
        if not get_hero_durations(hero_id):
            print("ingest_hero_durations: Fail to get hero durations.")
            current_life_failed(cur)
            return 0

    with open(path, encoding="utf-8") as f:
        hero_durations = json.load(f)

    if hero_durations == None:
        print("ingest_hero_durations: Fail to get hero durations.")
        current_life_failed(cur)
        return 0

    for duration in hero_durations:
        cur.execute(
            """
                    INSERT OR REPLACE INTO hero_durations
                    (
                        run_id, hero_id, duration_bin, games_played, wins
                    )
                    VALUES(?, ?, ?, ?, ?)
                    """,
            (
                run_id,
                hero_id,
                duration["duration_bin"],
                duration["games_played"],
                duration["wins"],
            ),
        )

    return 1


def ingest_all_hero_durations(cur, run_id):
    cur.execute("""
                SELECT hero_id FROM heroes
                """)
    hero_ids = cur.fetchall()

    for row in hero_ids:
        if not ingest_hero_durations(cur, run_id, row[0]):
            print("ingest_all_hero_durations: Fail to ingest hero durations.")
            return 0

    return 1


# TABLE hero_benchmarks


def get_all_hero_benchmarks():
    heroes_path = _heroes_cache_path()
    path = _hero_benchmarks_cashe_dir()

    path.mkdir(parents=True, exist_ok=True)

    if not heroes_path.exists():
        if not get_heroes():
            print("get_all_hero_benchmarks: Fail to get heroes.")
            return 0

    with open(heroes_path, "r", encoding="utf-8") as f:
        heroes = json.load(f)

    for hero in heroes:
        hero_id = hero["id"]

        if _hero_benchmarks_cashe_path(hero_id).exists():
            continue

        try:
            res = _opendota_get(
                "https://api.opendota.com/api/benchmarks",
                params={"hero_id": hero_id},
                timeout=30,
            )
            res.raise_for_status()

            with open(_hero_benchmarks_cashe_path(hero_id), "w", encoding="utf-8") as f:
                json.dump(res.json(), f)
        except requests.RequestException as e:
            print(
                "get_all_hero_benchmarks: "
                f"Fail to get benchmarks for hero_id={hero_id}."
            )
            print(e)
            return 0

    return 1


def ingest_hero_benchmarks(cur, run_id, hero_id):
    path = _hero_benchmarks_cashe_path(hero_id)

    if not path.exists():
        _hero_benchmarks_cashe_dir().mkdir(parents=True, exist_ok=True)

        try:
            res = _opendota_get(
                "https://api.opendota.com/api/benchmarks",
                params={"hero_id": hero_id},
                timeout=30,
            )
            res.raise_for_status()

            with open(path, "w", encoding="utf-8") as f:
                json.dump(res.json(), f)
        except requests.RequestException as e:
            print("ingest_hero_benchmarks: Fail to get hero benchmarks.")
            print(e)
            current_life_failed(cur)
            return 0

    with open(path, encoding="utf-8") as f:
        hero_benchmarks = json.load(f)

    if hero_benchmarks == None or "result" not in hero_benchmarks:
        print("ingest_hero_benchmarks: Fail to get hero benchmarks.")
        current_life_failed(cur)
        return 0

    for benchmark_key, benchmark_rows in hero_benchmarks["result"].items():
        for benchmark in benchmark_rows:
            cur.execute(
                """
                        INSERT OR REPLACE INTO hero_benchmarks
                        (
                            run_id, hero_id, benchmark_key, percentile, benchmark_value
                        )
                        VALUES(?, ?, ?, ?, ?)
                        """,
                (
                    run_id,
                    hero_id,
                    benchmark_key,
                    benchmark["percentile"],
                    benchmark["value"],
                ),
            )

    return 1


def ingest_all_hero_benchmarks(cur, run_id):
    cur.execute("""
                SELECT hero_id FROM heroes
                """)
    hero_ids = cur.fetchall()

    for row in hero_ids:
        if not ingest_hero_benchmarks(cur, run_id, row[0]):
            print("ingest_all_hero_benchmarks: Fail to ingest hero benchmarks.")
            return 0

    return 1


# TABLE matches


def get_matches(less_than_match_id):
    ok, _, _ = _get_and_cache_matches(less_than_match_id)
    return ok


def get_all_matches(earliest_date, max_pages=None):
    if max_pages is not None and max_pages < 0:
        print("get_all_matches: max_pages must be non-negative.")
        return 0

    if max_pages == 0:
        return (None, None)

    if isinstance(earliest_date, datetime):
        cutoff_timestamp = int(earliest_date.timestamp())
    else:
        cutoff_timestamp = int(
            datetime.fromisoformat(earliest_date)
            .replace(tzinfo=timezone.utc)
            .timestamp()
        )

    latest_cache_path = _matches_cashe_path(None)

    if latest_cache_path.exists():
        with open(latest_cache_path, "r", encoding="utf-8") as f:
            cached_matches = json.load(f)

        if cached_matches:
            latest_cached_start_time = cached_matches[0]["start_time"]

            if cutoff_timestamp < latest_cached_start_time:
                return (None, None)

    latest_match_id = None
    boundary_file_match_id = None
    less_than_match_id = None
    pages_fetched = 0

    while True:
        ok, matches, _ = _get_and_cache_matches(less_than_match_id)

        if not ok:
            return 0

        pages_fetched += 1

        if not matches:
            break

        if latest_match_id is None:
            latest_match_id = matches[0]["match_id"]

        should_stop = False
        current_file_match_id = matches[0]["match_id"]

        for match in matches:
            if match["start_time"] < cutoff_timestamp:
                boundary_file_match_id = current_file_match_id
                should_stop = True
                break

        if should_stop:
            break

        if max_pages is not None and pages_fetched >= max_pages:
            break

        less_than_match_id = matches[-1]["match_id"]

    return (latest_match_id, boundary_file_match_id)


def match_filter(matches):
    filtered_matches = []

    for match in matches:
        if match.get("game_mode") != 22:
            continue

        if match.get("lobby_type") != 7:
            continue

        if match.get("avg_rank_tier") is None or match.get("avg_rank_tier") < 50:
            continue

        radiant_team = match.get("radiant_team") or []
        dire_team = match.get("dire_team") or []

        if any(str(hero_id) == "0" for hero_id in radiant_team + dire_team):
            continue

        filtered_matches.append(dict(match))

    return filtered_matches


def ingest_all_matches(cur, earliest_date):
    if isinstance(earliest_date, datetime):
        cutoff_timestamp = int(earliest_date.timestamp())
    else:
        cutoff_timestamp = int(
            datetime.fromisoformat(earliest_date)
            .replace(tzinfo=timezone.utc)
            .timestamp()
        )

    for path in _matches_cashe_paths_for_ingest():
        with open(path, "r", encoding="utf-8") as f:
            matches = json.load(f)

        if matches is None:
            continue

        if not matches:
            continue

        filtered_matches = match_filter(matches)

        for match in filtered_matches:
            if match["start_time"] < cutoff_timestamp:
                continue

            cur.execute(
                """
                    INSERT OR REPLACE INTO matches
                    (
                        match_id, match_seq_num, radiant_win, start_time,
                        duration, lobby_type, game_mode, avg_rank_tier,
                        num_rank_tier, cluster
                    )
                    VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                (
                    match["match_id"],
                    match["match_seq_num"],
                    match["radiant_win"],
                    match["start_time"],
                    match["duration"],
                    match["lobby_type"],
                    match["game_mode"],
                    match["avg_rank_tier"],
                    match["num_rank_tier"],
                    match["cluster"],
                ),
            )

            for slot_index, hero_id in enumerate(match["radiant_team"]):
                cur.execute(
                    """
                        INSERT OR REPLACE INTO match_lineups
                        (
                            match_id, side, slot_index, hero_id
                        )
                        VALUES(?, ?, ?, ?)
                        """,
                    (
                        match["match_id"],
                        "radiant",
                        slot_index,
                        hero_id,
                    ),
                )

            for slot_index, hero_id in enumerate(match["dire_team"]):
                cur.execute(
                    """
                        INSERT OR REPLACE INTO match_lineups
                        (
                            match_id, side, slot_index, hero_id
                        )
                        VALUES(?, ?, ?, ?)
                        """,
                    (
                        match["match_id"],
                        "dire",
                        slot_index,
                        hero_id,
                    ),
                )

        if any(match["start_time"] < cutoff_timestamp for match in matches):
            return 1

    return 1


# TABLE hero_ranking


def get_player_hero_ranking(account_id):
    path = _players_cache_dir()
    path.mkdir(parents=True, exist_ok=True)

    try:
        res = _opendota_get(
            f"https://api.opendota.com/api/players/{account_id}/rankings", timeout=30
        )

        res.raise_for_status()

        with open(
            _player_hero_ranking_cashe_path(account_id), "w", encoding="utf-8"
        ) as f:
            json.dump(res.json(), f)
        return 1
    except requests.RequestException as e:
        print(e)
        return 0


def ingest_player_hero_ranking(cur, account_id):
    path = _player_hero_ranking_cashe_path(account_id)

    if not path.exists():
        if not get_player_hero_ranking(account_id):
            print("ingest_player_hero_ranking: Fail to get player hero ranking.")
            return 0

    with open(path, "r", encoding="utf-8") as f:
        hero_rankings = json.load(f)

    if hero_rankings == None:
        print("ingest_player_hero_ranking: Fail to get player hero ranking.")
        return 0

    for hero_ranking in hero_rankings:
        cur.execute(
            """
            INSERT OR REPLACE INTO hero_ranking
            (
                account_id, hero_id, score, percent_rank
            )
            VALUES(?, ?, ?, ?)
            """,
            (
                account_id,
                hero_ranking["hero_id"],
                hero_ranking["score"],
                hero_ranking["percent_rank"],
            ),
        )

    return 1


# TABLE wardmap


def get_player_wardmap(account_id):
    path = _players_cache_dir()
    path.mkdir(parents=True, exist_ok=True)

    teams = (
        ("radiant", 1),
        ("dire", 0),
    )

    try:
        for team, is_radiant in teams:
            res = _opendota_get(
                f"https://api.opendota.com/api/players/{account_id}/wardmap",
                params={
                    "game_mode": 22,
                    "lobby_type": 7,
                    "is_radiant": is_radiant,
                },
                timeout=30,
            )

            res.raise_for_status()

            with open(
                _player_wardmap_cashe_path(account_id, team), "w", encoding="utf-8"
            ) as f:
                json.dump(res.json(), f)

        return 1
    except requests.RequestException as e:
        print(e)
        return 0


def ingest_player_wardmap(cur, account_id):
    teams = (
        ("radiant", 1),
        ("dire", 0),
    )

    if any(
        not _player_wardmap_cashe_path(account_id, team).exists() for team, _ in teams
    ):
        if not get_player_wardmap(account_id):
            print("ingest_player_wardmap: Fail to get player wardmap.")
            return 0

    for team, is_radiant in teams:
        path = _player_wardmap_cashe_path(account_id, team)

        with open(path, "r", encoding="utf-8") as f:
            wardmap = json.load(f)

        if wardmap == None:
            print("ingest_player_wardmap: Fail to get player wardmap.")
            return 0

        for ward_type, x_map in wardmap.items():
            for x, y_map in x_map.items():
                for y, count in y_map.items():
                    cur.execute(
                        """
                        INSERT OR REPLACE INTO wardmap
                        (
                            account_id, ward_type, is_radiant, x, y, count
                        )
                        VALUES(?, ?, ?, ?, ?, ?)
                        """,
                        (
                            account_id,
                            ward_type,
                            is_radiant,
                            int(x),
                            int(y),
                            int(count),
                        ),
                    )

    return 1


def _get_api_tables_concurrently(tables):
    tables = tuple(tables)

    if not tables:
        return 1

    all_ok = 1
    max_workers = min(len(tables), OPEN_DOTA_MAX_CONCURRENT_TABLES)

    with futures.ThreadPoolExecutor(max_workers=max_workers) as executor:
        future_to_table = {
            executor.submit(get_all_from_api, table): table for table in tables
        }

        for future in futures.as_completed(future_to_table):
            table = future_to_table[future]

            try:
                result = future.result()
            except Exception as e:
                print(f"get_all_from_api: Fail to get {table}: {e}")
                all_ok = 0
                continue

            if not result:
                print(f"get_all_from_api: Fail to get {table}.")
                all_ok = 0

    return all_ok


def get_all_from_api(table):
    table_key = str(table).strip().lower()

    match table_key:
        case "heroes":
            return get_heroes()
        case "herostats" | "hero_stats":
            return get_heroStats()
        case "hero_matchups" | "matchups":
            return get_all_hero_matchups()
        case "hero_item_popularity" | "hero_items" | "item_popularity":
            return get_all_hero_item_popularity()
        case "hero_durations" | "durations":
            return get_all_hero_durations()
        case "hero_benchmarks" | "benchmarks":
            return get_all_hero_benchmarks()
        case "all":
            if not _get_api_tables_concurrently(("heroes", "hero_stats")):
                return 0

            return _get_api_tables_concurrently(
                (
                    "hero_matchups",
                    "hero_item_popularity",
                    "hero_durations",
                    "hero_benchmarks",
                )
            )
        case _:
            print(f"get_all_from_api: Unknown table '{table}'.")
            return 0


# full player ingest


def full_player_ingest(account_id):
    """Fetch and ingest all currently supported player-specific data.

    Args:
        account_id: OpenDota account ID to ingest.

    Returns:
        ``1`` when player profile, player matches, hero rankings, and wardmap
        data are written successfully. Otherwise rolls back this operation and
        returns ``0``.
    """

    con = sqlite3.connect(PATH)
    cur = con.cursor()

    def finish(result):
        if result:
            con.commit()
        else:
            con.rollback()
        cur.close()
        con.close()
        return result

    try:
        initialize_allTABLE(cur)

        if not get_player(account_id):
            print(
                f"full_player_ingest: Fail to get player for account_id={account_id}."
            )
            return finish(0)

        if not get_player_hero_ranking(account_id):
            print(
                "full_player_ingest: "
                f"Fail to get player hero ranking for account_id={account_id}."
            )
            return finish(0)

        if not get_player_matches(account_id):
            print(
                f"full_player_ingest: Fail to get player matches for account_id={account_id}."
            )
            return finish(0)

        if not get_player_wardmap(account_id):
            print(
                f"full_player_ingest: Fail to get wardmap for account_id={account_id}."
            )
            return finish(0)

        if not ingest_player(cur, account_id):
            print(
                f"full_player_ingest: Fail to ingest player for account_id={account_id}."
            )
            return finish(0)

        if not ingest_player_hero_ranking(cur, account_id):
            print(
                "full_player_ingest: "
                f"Fail to ingest player hero ranking for account_id={account_id}."
            )
            return finish(0)

        if not ingest_player_matches(cur, account_id):
            print(
                f"full_player_ingest: Fail to ingest player matches for account_id={account_id}."
            )
            return finish(0)

        if not ingest_player_wardmap(cur, account_id):
            print(
                "full_player_ingest: "
                f"Fail to ingest wardmap for account_id={account_id}."
            )
            return finish(0)

        return finish(1)
    except Exception as e:
        print(f"full_player_ingest: {e}")
        return finish(0)


def clear_all_players():
    """Delete all player-specific rows from SQLite and clear player caches.

    Clears:
        - players
        - player_matches
        - hero_ranking
        - wardmap
        - files under ``api_data/players``

    Returns:
        ``1`` on success. Otherwise rolls back this operation and returns ``0``.
    """

    con = sqlite3.connect(PATH)
    cur = con.cursor()

    def finish(result):
        if result:
            con.commit()
        else:
            con.rollback()
        cur.close()
        con.close()
        return result

    try:
        initialize_allTABLE(cur)
        cur.execute("DELETE FROM player_matches")
        cur.execute("DELETE FROM hero_ranking")
        cur.execute("DELETE FROM wardmap")
        cur.execute("DELETE FROM players")
        _clear_directory_contents(_players_cache_dir())
        return finish(1)
    except Exception as e:
        print(f"clear_all_players: {e}")
        return finish(0)



# full matches ingest


def full_matches_ingest(earliest_date, max_pages=None):
    """Fetch and ingest public match data from OpenDota.

    Args:
        earliest_date: Oldest match start date to include. Accepts either a
            ``datetime`` object or an ISO date/datetime string.
        max_pages: Optional maximum number of OpenDota public match pages to
            fetch before ingesting cached matches. Use ``0`` to skip fetching
            and ingest only existing cache files.

    Returns:
        ``1`` when match cache files are fetched and matching rows are written
        successfully. Otherwise rolls back this operation and returns ``0``.
    """

    con = sqlite3.connect(PATH)
    cur = con.cursor()

    def finish(result):
        if result:
            con.commit()
        else:
            con.rollback()
        cur.close()
        con.close()
        return result

    try:
        initialize_allTABLE(cur)

        if not get_all_matches(earliest_date, max_pages=max_pages):
            print(f"full_matches_ingest: Fail to get matches since {earliest_date}.")
            return finish(0)

        if not ingest_all_matches(cur, earliest_date):
            print(f"full_matches_ingest: Fail to ingest matches since {earliest_date}.")
            return finish(0)

        return finish(1)
    except Exception as e:
        print(f"full_matches_ingest: {e}")
        return finish(0)


# clear matches


def clear_all_matches():
    """Delete all match-related rows from SQLite.

    Clears:
        - match_lineups
        - matches

    Returns:
        ``1`` on success. Otherwise rolls back this operation and returns ``0``.
    """

    con = sqlite3.connect(PATH)
    cur = con.cursor()

    def finish(result):
        if result:
            con.commit()
        else:
            con.rollback()
        cur.close()
        con.close()
        return result

    try:
        initialize_allTABLE(cur)
        cur.execute("DELETE FROM match_lineups")
        cur.execute("DELETE FROM matches")
        return finish(1)
    except Exception as e:
        print(f"clear_all_matches: {e}")
        return finish(0)


# full cycle


def run_full_ingest():
    """Run one complete local ingestion lifecycle.

    Flow:
        - ensure tables exist
        - create one ``dataset_runs`` row in ``running``
        - fetch required OpenDota API data with concurrent workers
        - ingest heroes
        - ingest all hero matchups
        - ingest all hero rank stats
        - ingest all hero item popularity
        - ingest all hero durations
        - ingest all hero benchmarks
        - commit written data

    Returns:
        ``1`` when the run finishes. Otherwise returns ``0`` when API fetching
        fails.
    """

    con = sqlite3.connect(PATH)

    cur = con.cursor()

    initialize_allTABLE(cur)

    run_id = get_current_run_id(cur) + 1

    source = "opendota"
    note = "showkvk"

    start_new_lifecycle(run_id, source, note, cur)

    if not get_all_from_api("all"):
        current_life_failed(cur)

    if not check_lifecycle_ok(cur):
        con.commit()
        con.close()
        return 0

    ingest_heroes(cur)

    if not check_lifecycle_ok(cur):
        con.commit()
        con.close()
        return 0

    ingest_all_hero_matchups(run_id, cur)

    if not check_lifecycle_ok(cur):
        con.commit()
        con.close()
        return 0

    ingest_all_hero_rank_stats(cur, run_id)

    if not check_lifecycle_ok(cur):
        con.commit()
        con.close()
        return 0

    ingest_all_hero_item_popularity(cur, run_id)

    if not check_lifecycle_ok(cur):
        con.commit()
        con.close()
        return 0

    ingest_all_hero_durations(cur, run_id)

    if not check_lifecycle_ok(cur):
        con.commit()
        con.close()
        return 0

    ingest_all_hero_benchmarks(cur, run_id)

    if not check_lifecycle_ok(cur):
        con.commit()
        con.close()
        return 0

    current_life_success(cur)
    con.commit()
    con.close()
    return 1

# clear all the old data in sql
def clear_sql_trash():
    con = sqlite3.connect(PATH)
    cur = con.cursor()

    run_tables = (
        "hero_matchups",
        "hero_rank_stats",
        "hero_item_popularity",
        "hero_durations",
        "hero_benchmarks",
    )

    try:
        cur.execute("""
                    SELECT run_id
                    FROM dataset_runs
                    ORDER BY run_id DESC
                    LIMIT 3
                    """)
        kept_run_ids_desc = [row[0] for row in cur.fetchall()]

        if not kept_run_ids_desc:
            con.commit()
            con.close()
            return 1

        kept_run_ids = sorted(kept_run_ids_desc)
        placeholders = ", ".join("?" for _ in kept_run_ids)

        cur.execute(
            f"""
            DELETE FROM dataset_runs
            WHERE run_id NOT IN ({placeholders})
            """,
            kept_run_ids,
        )

        for table in run_tables:
            cur.execute(
                f"""
                DELETE FROM {table}
                WHERE run_id NOT IN ({placeholders})
                """,
                kept_run_ids,
            )

        run_id_mapping = {old_run_id: new_run_id for new_run_id, old_run_id in enumerate(kept_run_ids, start=1)}

        for old_run_id, new_run_id in run_id_mapping.items():
            if old_run_id == new_run_id:
                continue

            cur.execute(
                """
                UPDATE dataset_runs
                SET run_id = ?
                WHERE run_id = ?
                """,
                (-new_run_id, old_run_id),
            )

            for table in run_tables:
                cur.execute(
                    f"""
                    UPDATE {table}
                    SET run_id = ?
                    WHERE run_id = ?
                    """,
                    (-new_run_id, old_run_id),
                )

        cur.execute("""
                    UPDATE dataset_runs
                    SET run_id = -run_id
                    WHERE run_id < 0
                    """)

        for table in run_tables:
            cur.execute(
                f"""
                UPDATE {table}
                SET run_id = -run_id
                WHERE run_id < 0
                """
            )

        con.commit()
        con.close()
        return 1
    except Exception as e:
        print(f"clear_sql_trash: {e}")
        con.rollback()
        con.close()
        return 0
    pass
