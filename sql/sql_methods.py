"""Build and refresh the local OpenDota hero data tables.

This module is intentionally small: it owns only the SQLite tables required for
the current hero-data foundation:

- heroes
- hero_matchups
- hero_rank_stats
- hero_benchmarks

The old lifecycle/checker model based on dataset_runs is not part of this file
anymore. Public functions return 1 for success and 0 for failure, and
run_full_ingest uses a normal SQLite transaction with rollback on the first
failed step.

Cached API payloads live under api_data and are treated as disposable. Existing
database files are not migrated, cleaned, or used to infer schema shape here;
initialize_allTABLE only creates the four retained tables when they are missing.
"""

import json
import os
from pathlib import Path
import shutil
import sqlite3
import threading
import time

import requests


PATH = Path(__file__).parent / "database.db"
API_DATA = Path(__file__).parent.parent / "api_data"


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
OPEN_DOTA_CONNECTION_POOL_SIZE = _env_int(
    "OPEN_DOTA_CONNECTION_POOL_SIZE", 8, min_value=1
)
OPEN_DOTA_USER_AGENT = os.environ.get(
    "OPEN_DOTA_USER_AGENT", "dotacoach-local-ingest/1.0"
)

_OPEN_DOTA_REQUEST_LOCK = threading.Lock()
_OPEN_DOTA_NEXT_REQUEST_AT = 0.0
_OPEN_DOTA_THREAD_LOCAL = threading.local()


TABLE_SCHEMAS = (
    """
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

        PRIMARY KEY(hero_id)
    )
    """,
    """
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
    )
    """,
    """
    CREATE TABLE IF NOT EXISTS hero_rank_stats(
        hero_id INTEGER NOT NULL,
        rank_bucket TEXT NOT NULL,
        pick_count INTEGER NOT NULL,
        win_count INTEGER NOT NULL,

        PRIMARY KEY(hero_id, rank_bucket)
    )
    """,
    """
    CREATE TABLE IF NOT EXISTS hero_benchmarks(
        hero_id INTEGER NOT NULL,
        benchmark_key TEXT NOT NULL,
        percentile REAL NOT NULL,
        benchmark_value REAL NOT NULL,

        CHECK(percentile >= 0 AND percentile <= 1),
        PRIMARY KEY(hero_id, benchmark_key, percentile)
    )
    """,
)


def _heroes_cache_path():
    return API_DATA / "heroes.json"


def _hero_stats_cache_path():
    return API_DATA / "hero_stats.json"


def _hero_matchups_dir():
    return API_DATA / "matchups"


def _hero_matchup_cache_path(hero_id):
    return _hero_matchups_dir() / f"{hero_id}.json"


def _hero_benchmarks_cache_dir():
    return API_DATA / "hero_benchmarks"


def _hero_benchmarks_cache_path(hero_id):
    return _hero_benchmarks_cache_dir() / f"{hero_id}_benchmarks.json"


def _clear_directory_contents(path):
    path.mkdir(parents=True, exist_ok=True)

    for child in path.iterdir():
        if child.is_dir() and not child.is_symlink():
            shutil.rmtree(child)
        else:
            child.unlink()

    return 1


def _read_json(path, label):
    try:
        with open(path, "r", encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError) as e:
        print(f"{label}: {e}")
        return None


def _fetch_json_to_cache(url, cache_path, *, params=None, timeout=30):
    cache_path.parent.mkdir(parents=True, exist_ok=True)

    try:
        res = _opendota_get(url, params=params, timeout=timeout)

        with open(cache_path, "w", encoding="utf-8") as f:
            json.dump(res.json(), f)

        return 1
    except (OSError, ValueError, requests.RequestException) as e:
        print(e)
        return 0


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
            response = getattr(e, "response", None)
            status_code = getattr(response, "status_code", None)

            if attempt == OPEN_DOTA_MAX_RETRIES or status_code not in (
                None,
                429,
                500,
                502,
                503,
                504,
            ):
                raise

            time.sleep(_opendota_retry_delay(response, attempt))

    raise last_error


def _load_cached_heroes():
    if not _heroes_cache_path().exists() and not get_heroes():
        print("load_cached_heroes: Fail to get heroes.")
        return None

    heroes = _read_json(_heroes_cache_path(), "load_cached_heroes")

    if not isinstance(heroes, list):
        print("load_cached_heroes: Unexpected heroes payload.")
        return None

    return heroes


def _get_all_per_hero(cache_path_for, fetch_one, label):
    heroes = _load_cached_heroes()

    if heroes is None:
        return 0

    for hero in heroes:
        hero_id = hero.get("id")

        if hero_id is None:
            print(f"{label}: Missing hero id in heroes cache.")
            return 0

        if cache_path_for(hero_id).exists():
            continue

        if not fetch_one(hero_id):
            print(f"{label}: Fail to get data for hero_id={hero_id}.")
            return 0

    return 1


def initialize_allTABLE(cur):
    """Create the retained SQLite tables if they do not already exist.

    Args:
        cur: SQLite cursor for the target database connection.

    Tables created:
        heroes, hero_matchups, hero_rank_stats, hero_benchmarks.

    Returns:
        1 after all CREATE TABLE IF NOT EXISTS statements have been executed.

    Notes:
        This function does not drop old tables, migrate an existing database, or
        create lifecycle/checker tables such as dataset_runs.
    """

    for schema in TABLE_SCHEMAS:
        cur.execute(schema)

    return 1


def clear_api_data_trash():
    """Remove disposable cache files used by this module.

    Clears:
        - api_data/heroes.json
        - api_data/hero_stats.json
        - all files under api_data/matchups
        - all files under api_data/hero_benchmarks

    Returns:
        1 on success, or 0 if a filesystem error is raised.
    """

    try:
        _clear_directory_contents(_hero_matchups_dir())
        _clear_directory_contents(_hero_benchmarks_cache_dir())

        for path in (_heroes_cache_path(), _hero_stats_cache_path()):
            if path.exists():
                path.unlink()

        return 1
    except OSError as e:
        print(f"clear_api_data_trash: {e}")
        return 0


# TABLE: heroes


def get_heroes():
    """Fetch and cache the OpenDota hero list.

    Writes:
        api_data/heroes.json

    Returns:
        1 when the payload is fetched and written, otherwise 0.
    """

    return _fetch_json_to_cache(
        "https://api.opendota.com/api/heroes",
        _heroes_cache_path(),
        timeout=20,
    )


def get_heroStats():
    """Fetch and cache the OpenDota heroStats payload.

    The payload provides hero attributes used by heroes and rank bucket counts
    used by hero_rank_stats.

    Writes:
        api_data/hero_stats.json

    Returns:
        1 when the payload is fetched and written, otherwise 0.
    """

    return _fetch_json_to_cache(
        "https://api.opendota.com/api/heroStats",
        _hero_stats_cache_path(),
        timeout=20,
    )


def ingest_heroes(cur):
    """Upsert hero identity and attribute rows into heroes.

    Args:
        cur: SQLite cursor inside the caller's transaction.

    Reads:
        api_data/heroes.json and api_data/hero_stats.json. Missing cache files
        are fetched automatically.

    Returns:
        1 after every hero row is written, otherwise 0.
    """

    heroes = _load_cached_heroes()

    if heroes is None:
        return 0

    if not _hero_stats_cache_path().exists() and not get_heroStats():
        print("ingest_heroes: Fail to get heroStats.")
        return 0

    hero_stats = _read_json(_hero_stats_cache_path(), "ingest_heroes")

    if not isinstance(hero_stats, list):
        print("ingest_heroes: Unexpected heroStats payload.")
        return 0

    stats_by_id = {hero_stat["id"]: hero_stat for hero_stat in hero_stats}

    try:
        for hero in heroes:
            hero_stat = stats_by_id[hero["id"]]

            cur.execute(
                """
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
                """,
                (
                    hero["id"],
                    hero["name"],
                    hero["localized_name"],
                    hero["primary_attr"],
                    hero["attack_type"],
                    hero["legs"],
                    json.dumps(hero["roles"]),
                    hero_stat["base_health"],
                    hero_stat["base_health_regen"],
                    hero_stat["base_mana"],
                    hero_stat["base_mana_regen"],
                    hero_stat["base_armor"],
                    hero_stat["base_mr"],
                    hero_stat["base_attack_min"],
                    hero_stat["base_attack_max"],
                    hero_stat["base_str"],
                    hero_stat["base_agi"],
                    hero_stat["base_int"],
                    hero_stat["str_gain"],
                    hero_stat["agi_gain"],
                    hero_stat["int_gain"],
                    hero_stat["attack_range"],
                    hero_stat["projectile_speed"],
                    hero_stat["attack_rate"],
                    hero_stat["base_attack_time"],
                    hero_stat["attack_point"],
                    hero_stat["move_speed"],
                    hero_stat.get("turn_rate"),
                    hero_stat["cm_enabled"],
                    hero_stat["day_vision"],
                    hero_stat["night_vision"],
                ),
            )
    except (KeyError, TypeError) as e:
        print(f"ingest_heroes: Unexpected hero payload: {e}")
        return 0

    return 1


# TABLE: hero_matchups


def get_hero_matchups(hero_id):
    """Fetch and cache matchup data for one hero.

    Args:
        hero_id: OpenDota hero id for the subject hero.

    Writes:
        api_data/matchups/{hero_id}.json

    Returns:
        1 when the payload is fetched and written, otherwise 0.
    """

    return _fetch_json_to_cache(
        f"https://api.opendota.com/api/heroes/{hero_id}/matchups",
        _hero_matchup_cache_path(hero_id),
        timeout=30,
    )


def get_all_hero_matchups():
    """Fetch matchup cache files for every hero in heroes.json.

    Missing heroes.json is fetched automatically. Existing matchup cache files
    are reused.

    Returns:
        1 when every hero has a matchup cache file, otherwise 0.
    """

    return _get_all_per_hero(
        _hero_matchup_cache_path,
        get_hero_matchups,
        "get_all_hero_matchups",
    )


def ingest_hero_matchups(hero_a_id, cur):
    """Upsert matchup rows for one subject hero into hero_matchups.

    Args:
        hero_a_id: Subject hero id.
        cur: SQLite cursor inside the caller's transaction.

    Reads:
        api_data/matchups/{hero_a_id}.json. The file is fetched automatically
        when missing.

    Writes:
        One row per opponent hero, including games_played, wins_for_a, and
        raw_winrate.

    Returns:
        1 after all matchup rows are written, otherwise 0.
    """

    path = _hero_matchup_cache_path(hero_a_id)

    if not path.exists() and not get_hero_matchups(hero_a_id):
        print(f"ingest_hero_matchups: Fail to get matchups for hero_id={hero_a_id}.")
        return 0

    hero_matchups = _read_json(path, "ingest_hero_matchups")

    if not isinstance(hero_matchups, list):
        print("ingest_hero_matchups: Unexpected matchup payload.")
        return 0

    try:
        for matchup in hero_matchups:
            games_played = matchup["games_played"]
            wins_for_a = matchup["wins"]
            raw_winrate = None if games_played == 0 else wins_for_a / games_played

            cur.execute(
                """
                INSERT OR REPLACE INTO hero_matchups
                (
                    hero_a_id, hero_b_id, games_played,
                    wins_for_a, raw_winrate
                )
                VALUES(?, ?, ?, ?, ?)
                """,
                (
                    hero_a_id,
                    matchup["hero_id"],
                    games_played,
                    wins_for_a,
                    raw_winrate,
                ),
            )
    except (KeyError, TypeError) as e:
        print(f"ingest_hero_matchups: Unexpected matchup row: {e}")
        return 0

    return 1


def ingest_all_hero_matchups(cur):
    """Fetch and ingest matchup rows for every hero.

    Args:
        cur: SQLite cursor inside the caller's transaction.

    Returns:
        1 when all hero matchup files are available and ingested, otherwise 0.
    """

    if not get_all_hero_matchups():
        print("ingest_all_hero_matchups: Fail to get all hero matchups.")
        return 0

    heroes = _load_cached_heroes()

    if heroes is None:
        return 0

    for hero in heroes:
        hero_id = hero.get("id")

        if hero_id is None:
            print("ingest_all_hero_matchups: Missing hero id in heroes cache.")
            return 0

        if not ingest_hero_matchups(hero_id, cur):
            print(
                f"ingest_all_hero_matchups: Fail to ingest matchups for hero_id={hero_id}."
            )
            return 0

    return 1


# TABLE: hero_rank_stats


def ingest_all_hero_rank_stats(cur):
    """Upsert rank bucket pick/win counts into hero_rank_stats.

    Args:
        cur: SQLite cursor inside the caller's transaction.

    Reads:
        api_data/hero_stats.json. The file is fetched automatically when
        missing.

    Writes:
        Eight rank buckets per hero, using OpenDota keys 1_pick through 8_pick
        and 1_win through 8_win.

    Returns:
        1 after all rank bucket rows are written, otherwise 0.
    """

    if not _hero_stats_cache_path().exists() and not get_heroStats():
        print("ingest_all_hero_rank_stats: Fail to get heroStats.")
        return 0

    stats = _read_json(_hero_stats_cache_path(), "ingest_all_hero_rank_stats")

    if not isinstance(stats, list):
        print("ingest_all_hero_rank_stats: Unexpected heroStats payload.")
        return 0

    try:
        for stat in stats:
            for rank in range(1, 9):
                cur.execute(
                    """
                    INSERT OR REPLACE INTO hero_rank_stats
                    (
                        hero_id, rank_bucket, pick_count, win_count
                    )
                    VALUES(?, ?, ?, ?)
                    """,
                    (
                        stat["id"],
                        str(rank),
                        stat[f"{rank}_pick"],
                        stat[f"{rank}_win"],
                    ),
                )
    except (KeyError, TypeError) as e:
        print(f"ingest_all_hero_rank_stats: Unexpected heroStats row: {e}")
        return 0

    return 1


# TABLE: hero_benchmarks


def get_hero_benchmarks(hero_id):
    """Fetch and cache benchmark percentile data for one hero.

    Args:
        hero_id: OpenDota hero id.

    Writes:
        api_data/hero_benchmarks/{hero_id}_benchmarks.json

    Returns:
        1 when the payload is fetched and written, otherwise 0.
    """

    return _fetch_json_to_cache(
        "https://api.opendota.com/api/benchmarks",
        _hero_benchmarks_cache_path(hero_id),
        params={"hero_id": hero_id},
        timeout=30,
    )


def get_all_hero_benchmarks():
    """Fetch benchmark cache files for every hero in heroes.json.

    Missing heroes.json is fetched automatically. Existing benchmark cache files
    are reused.

    Returns:
        1 when every hero has a benchmark cache file, otherwise 0.
    """

    return _get_all_per_hero(
        _hero_benchmarks_cache_path,
        get_hero_benchmarks,
        "get_all_hero_benchmarks",
    )


def ingest_hero_benchmarks(cur, hero_id):
    """Upsert benchmark percentile rows for one hero.

    Args:
        cur: SQLite cursor inside the caller's transaction.
        hero_id: OpenDota hero id.

    Reads:
        api_data/hero_benchmarks/{hero_id}_benchmarks.json. The file is fetched
        automatically when missing.

    Writes:
        One row per benchmark key and percentile.

    Returns:
        1 after all benchmark rows are written, otherwise 0.
    """

    path = _hero_benchmarks_cache_path(hero_id)

    if not path.exists() and not get_hero_benchmarks(hero_id):
        print(f"ingest_hero_benchmarks: Fail to get benchmarks for hero_id={hero_id}.")
        return 0

    hero_benchmarks = _read_json(path, "ingest_hero_benchmarks")

    if not isinstance(hero_benchmarks, dict) or not isinstance(
        hero_benchmarks.get("result"), dict
    ):
        print("ingest_hero_benchmarks: Unexpected benchmark payload.")
        return 0

    try:
        for benchmark_key, benchmark_rows in hero_benchmarks["result"].items():
            for benchmark in benchmark_rows:
                cur.execute(
                    """
                    INSERT OR REPLACE INTO hero_benchmarks
                    (
                        hero_id, benchmark_key, percentile, benchmark_value
                    )
                    VALUES(?, ?, ?, ?)
                    """,
                    (
                        hero_id,
                        benchmark_key,
                        benchmark["percentile"],
                        benchmark["value"],
                    ),
                )
    except (KeyError, TypeError) as e:
        print(f"ingest_hero_benchmarks: Unexpected benchmark row: {e}")
        return 0

    return 1


def ingest_all_hero_benchmarks(cur):
    """Fetch and ingest benchmark rows for every hero.

    Args:
        cur: SQLite cursor inside the caller's transaction.

    Returns:
        1 when all benchmark files are available and ingested, otherwise 0.
    """

    if not get_all_hero_benchmarks():
        print("ingest_all_hero_benchmarks: Fail to get all hero benchmarks.")
        return 0

    heroes = _load_cached_heroes()

    if heroes is None:
        return 0

    for hero in heroes:
        hero_id = hero.get("id")

        if hero_id is None:
            print("ingest_all_hero_benchmarks: Missing hero id in heroes cache.")
            return 0

        if not ingest_hero_benchmarks(cur, hero_id):
            print(
                f"ingest_all_hero_benchmarks: Fail to ingest benchmarks for hero_id={hero_id}."
            )
            return 0

    return 1


def get_all_from_api(table):
    """Fetch cache files for one retained data area.

    Args:
        table: Data area selector. Supported values are heroes, hero_stats or
            hero_rank_stats, hero_matchups or matchups, hero_benchmarks or
            benchmarks, and all.

    Returns:
        1 when the selected cache files are available, otherwise 0.
    """

    table_key = str(table).strip().lower()

    match table_key:
        case "heroes":
            return get_heroes()
        case "herostats" | "hero_stats" | "hero_rank_stats":
            return get_heroStats()
        case "hero_matchups" | "matchups":
            return get_all_hero_matchups()
        case "hero_benchmarks" | "benchmarks":
            return get_all_hero_benchmarks()
        case "all":
            return (
                get_heroes()
                and get_heroStats()
                and get_all_hero_matchups()
                and get_all_hero_benchmarks()
            )
        case _:
            print(f"get_all_from_api: Unknown table '{table}'.")
            return 0


def run_full_ingest():
    """Refresh all four retained tables in one SQLite transaction.

    Flow:
        1. Create missing retained tables.
        2. Fetch cache files for heroes, hero_stats, hero_matchups, and
           hero_benchmarks.
        3. Ingest heroes, hero_matchups, hero_rank_stats, and hero_benchmarks.
        4. Commit on success or rollback on the first failed step.

    Returns:
        1 when all tables are refreshed successfully, otherwise 0.

    Notes:
        There is no dataset_runs status row or standalone checker step in this
        flow. Errors are handled by each step's 1/0 return value and the
        surrounding transaction.
    """

    con = sqlite3.connect(PATH)
    cur = con.cursor()

    try:
        initialize_allTABLE(cur)

        steps = (
            ("fetch API cache", lambda: get_all_from_api("all")),
            ("ingest heroes", lambda: ingest_heroes(cur)),
            ("ingest hero matchups", lambda: ingest_all_hero_matchups(cur)),
            ("ingest hero rank stats", lambda: ingest_all_hero_rank_stats(cur)),
            ("ingest hero benchmarks", lambda: ingest_all_hero_benchmarks(cur)),
        )

        for label, step in steps:
            if not step():
                print(f"run_full_ingest: Failed to {label}.")
                con.rollback()
                return 0

        con.commit()
        return 1
    except Exception as e:
        print(f"run_full_ingest: {e}")
        con.rollback()
        return 0
    finally:
        cur.close()
        con.close()
