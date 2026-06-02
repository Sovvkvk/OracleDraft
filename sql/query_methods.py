import math
import sqlite3
from pathlib import Path
import requests

PATH = Path(__file__).parent / "database.db"

_BENCHMARK_KEYS = {
    "GPM": "gold_per_min",
    "XPM": "xp_per_min",
    "KPM": "kills_per_min",
    "LHPM": "last_hits_per_min",
    "HDPM": "hero_damage_per_min",
    "HHPM": "hero_healing_per_min",
    "TD": "tower_damage",
}


def _connect():
    con = sqlite3.connect(PATH)
    con.row_factory = sqlite3.Row
    return con


# TABLE dataset_runs.


def latest_run_id():
    try:
        with _connect() as con:
            row = con.execute("SELECT MAX(run_id) FROM dataset_runs").fetchone()
    except sqlite3.OperationalError:
        return 0

    if row is None or row[0] is None:
        return 0

    return row[0]


def get_dataset_run(run_id):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT run_id, source, started_at, finished_at, status, notes
                FROM dataset_runs
                WHERE run_id = ?
                """,
                (run_id,),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return dict(row)


# TABLE hero_benchmarks.


# get all benchmarks
def get_hero_benchmark(run_id, hero_id, percentile):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT benchmark_key, benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND percentile = ?
                ORDER BY benchmark_key
                """,
                (run_id, hero_id, percentile),
            ).fetchall()
    except sqlite3.OperationalError:
        return None

    if not rows:
        return None

    return {row["benchmark_key"]: row["benchmark_value"] for row in rows}


# gold per min
def get_hero_benchmark_GPM(run_id, hero_id, percentile):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND percentile = ?
                AND benchmark_key = ?
                """,
                (run_id, hero_id, percentile, "gold_per_min"),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# xp per min
def get_hero_benchmark_XPM(run_id, hero_id, percentile):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND percentile = ?
                AND benchmark_key = ?
                """,
                (run_id, hero_id, percentile, "xp_per_min"),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# kill per min
def get_hero_benchmark_KPM(run_id, hero_id, percentile):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND percentile = ?
                AND benchmark_key = ?
                """,
                (run_id, hero_id, percentile, "kills_per_min"),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# last hits per min
def get_hero_benchmark_LHPM(run_id, hero_id, percentile):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND percentile = ?
                AND benchmark_key = ?
                """,
                (run_id, hero_id, percentile, "last_hits_per_min"),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# hero damage per min
def get_hero_benchmark_HDPM(run_id, hero_id, percentile):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND percentile = ?
                AND benchmark_key = ?
                """,
                (run_id, hero_id, percentile, "hero_damage_per_min"),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# hero healing per min
def get_hero_benchmark_HHPM(run_id, hero_id, percentile):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND percentile = ?
                AND benchmark_key = ?
                """,
                (run_id, hero_id, percentile, "hero_healing_per_min"),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# tower damage
def get_hero_benchmark_TD(run_id, hero_id, percentile):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND percentile = ?
                AND benchmark_key = ?
                """,
                (run_id, hero_id, percentile, "tower_damage"),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# calculate the mean value of a benchmark
def calculate_mean_benchmark(percentile_value_dic):
    if not percentile_value_dic:
        return None

    percentile_values = sorted(
        (float(percentile), float(value))
        for percentile, value in percentile_value_dic.items()
        if percentile is not None and value is not None
    )

    if not percentile_values:
        return None

    # When the endpoints are missing, keep the nearest observed quantile flat
    # to cover the unseen tails before applying trapezoidal integration.
    if percentile_values[0][0] > 0.0:
        percentile_values.insert(0, (0.0, percentile_values[0][1]))

    if percentile_values[-1][0] < 1.0:
        percentile_values.append((1.0, percentile_values[-1][1]))

    mean_value = 0.0
    previous_percentile, previous_value = percentile_values[0]

    for percentile, value in percentile_values[1:]:
        mean_value += (
            (percentile - previous_percentile) * (previous_value + value) / 2.0
        )
        previous_percentile, previous_value = percentile, value

    return mean_value


# get the mean value of a benchmark of a hero
def get_mean_benchmark(run_id, hero_id, benchmark_key):
    

    if not run_id or benchmark_key is None:
        return None

    benchmark_key = str(benchmark_key).strip()
    benchmark_key = _BENCHMARK_KEYS.get(benchmark_key.upper(), benchmark_key.lower())

    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT percentile, benchmark_value
                FROM hero_benchmarks
                WHERE run_id = ? AND hero_id = ? AND benchmark_key = ?
                ORDER BY percentile
                """,
                (run_id, hero_id, benchmark_key),
            ).fetchall()
    except sqlite3.OperationalError:
        return None

    if not rows:
        return None

    percentile_value_dic = {row["percentile"]: row["benchmark_value"] for row in rows}

    return calculate_mean_benchmark(percentile_value_dic)


# TABLE hero_durations


# get durations of a hero
def get_durations(run_id, hero_id):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return []

    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT duration_bin, games_played, wins
                FROM hero_durations
                WHERE run_id = ? AND hero_id = ?
                ORDER BY duration_bin
                """,
                (run_id, hero_id),
            ).fetchall()
    except sqlite3.OperationalError:
        return []

    return [dict(row) for row in rows]


# calculate the winrate of the hero in different duration_bin


def calculate_duration_winrate(duration_rows):
    if not duration_rows:
        return {}

    duration_winrate = {}

    for row in duration_rows:
        duration_bin = row["duration_bin"]
        games_played = row["games_played"]
        wins = row["wins"]

        if not games_played:
            duration_winrate[duration_bin] = 0
        else:
            duration_winrate[duration_bin] = wins / games_played

    return duration_winrate


# TABLE hero_item_popularity


# get all items of a hero during a specific time period
def get_item(run_id, hero_id, game_stage):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return {}

    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT item_key, item_count
                FROM hero_item_popularity
                WHERE run_id = ? AND hero_id = ? AND game_stage = ?
                ORDER BY item_count DESC, item_key
                """,
                (run_id, hero_id, game_stage),
            ).fetchall()
    except sqlite3.OperationalError:
        return {}

    return {row["item_key"]: row["item_count"] for row in rows}


# get all items for a hero in all stages
def get_all_items(run_id, hero_id):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return []

    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT game_stage, item_key, item_count
                FROM hero_item_popularity
                WHERE run_id = ? AND hero_id = ?
                ORDER BY
                    CASE game_stage
                        WHEN 'start' THEN 1
                        WHEN 'early' THEN 2
                        WHEN 'mid' THEN 3
                        WHEN 'late' THEN 4
                        ELSE 5
                    END,
                    item_count DESC,
                    item_key
                """,
                (run_id, hero_id),
            ).fetchall()
    except sqlite3.OperationalError:
        return []

    stage_items = {
        "start": {},
        "early": {},
        "mid": {},
        "late": {},
    }

    for row in rows:
        stage_items[row["game_stage"]][row["item_key"]] = row["item_count"]

    return [
        stage_items["start"],
        stage_items["early"],
        stage_items["mid"],
        stage_items["late"],
    ]


# get the count of a item
def get_item_count(run_id, hero_id, game_stage, item_key):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return 0

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT item_count
                FROM hero_item_popularity
                WHERE run_id = ? AND hero_id = ? AND game_stage = ? AND item_key = ?
                """,
                (run_id, hero_id, game_stage, str(item_key)),
            ).fetchone()
    except sqlite3.OperationalError:
        return 0

    if row is None or row[0] is None:
        return 0

    return row[0]


# TABLE hero_matchups


# get the games_played
def get_game_played(run_id, hero_a, hero_b):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return 0

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT games_played
                FROM hero_matchups
                WHERE run_id = ? AND hero_a_id = ? AND hero_b_id = ?
                """,
                (run_id, hero_a, hero_b),
            ).fetchone()
    except sqlite3.OperationalError:
        return 0

    if row is None or row[0] is None:
        return 0

    return row[0]


# get wins for a
def get_wins_for_a(run_id, hero_a, hero_b):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return 0

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT wins_for_a
                FROM hero_matchups
                WHERE run_id = ? AND hero_a_id = ? AND hero_b_id = ?
                """,
                (run_id, hero_a, hero_b),
            ).fetchone()
    except sqlite3.OperationalError:
        return 0

    if row is None or row[0] is None:
        return 0

    return row[0]


# get raw_winrate
def get_raw_winrate(run_id, hero_a, hero_b):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT raw_winrate
                FROM hero_matchups
                WHERE run_id = ? AND hero_a_id = ? AND hero_b_id = ?
                """,
                (run_id, hero_a, hero_b),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# get smoothed_winrate
def get_smoothed_winrate(run_id, hero_a, hero_b):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    games_played = get_game_played(run_id, hero_a, hero_b)
    wins_for_a = get_wins_for_a(run_id, hero_a, hero_b)

    prior_strength = 20.0

    def _get_prior_winrate(hero_id, excluded_opponent_id):
        try:
            with _connect() as con:
                row = con.execute(
                    """
                    SELECT
                        COALESCE(SUM(wins_for_a), 0),
                        COALESCE(SUM(games_played), 0)
                    FROM hero_matchups
                    WHERE run_id = ? AND hero_a_id = ? AND hero_b_id != ?
                    """,
                    (run_id, hero_id, excluded_opponent_id),
                ).fetchone()
        except sqlite3.OperationalError:
            return None

        if row is None or row[1] == 0:
            return None

        return row[0] / row[1]

    hero_a_prior = _get_prior_winrate(hero_a, hero_b)
    hero_b_prior = _get_prior_winrate(hero_b, hero_a)

    prior_mean = 0.5

    if hero_a_prior is not None and hero_b_prior is not None:
        prior_mean = (hero_a_prior + (1.0 - hero_b_prior)) / 2.0
    elif hero_a_prior is not None:
        prior_mean = hero_a_prior
    elif hero_b_prior is not None:
        prior_mean = 1.0 - hero_b_prior

    if games_played == 0:
        return prior_mean

    return (wins_for_a + prior_strength * prior_mean) / (games_played + prior_strength)


# get the list of dics
# the key is the hero_id of the hero againsts the target-hero(the parameter)
# the value is the smoothed winrate of the hero that againsts the target-hero
# the elements(dics) in the list are sorted in descending order of the winrate


def get_counter_heroes(run_id, hero_id):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return []

    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT hero_a_id, games_played, wins_for_a
                FROM hero_matchups
                WHERE run_id = ? AND hero_b_id = ?
                """,
                (run_id, hero_id),
            ).fetchall()
    except sqlite3.OperationalError:
        return []

    counter_heroes = []

    for row in rows:
        counter_hero_id = row["hero_a_id"]
        winrate = get_smoothed_winrate(run_id, counter_hero_id, hero_id)

        if winrate is None:
            continue

        counter_heroes.append({counter_hero_id: winrate})

    counter_heroes.sort(key=lambda row: next(iter(row.values())), reverse=True)

    return counter_heroes


# TABLE hero_rank_stats


# get pick_count
def get_pick_count(run_id, hero_id, rank):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return 0

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT pick_count
                FROM hero_rank_stats
                WHERE run_id = ? AND hero_id = ? AND rank_bucket = ?
                """,
                (run_id, hero_id, str(rank)),
            ).fetchone()
    except sqlite3.OperationalError:
        return 0

    if row is None or row[0] is None:
        return 0

    return row[0]


# get win_count
def get_win_count(run_id, hero_id, rank):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return 0

    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT win_count
                FROM hero_rank_stats
                WHERE run_id = ? AND hero_id = ? AND rank_bucket = ?
                """,
                (run_id, hero_id, str(rank)),
            ).fetchone()
    except sqlite3.OperationalError:
        return 0

    if row is None or row[0] is None:
        return 0

    return row[0]


# use the stats of a rank bucket to adjust the smoothedwinrate of a hero counter another hero


def get_rank_adjusted_matchup_winrate(run_id, hero_a, hero_b, rank):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return None

    base_winrate = get_smoothed_winrate(run_id, hero_a, hero_b)

    if base_winrate is None or rank is None:
        return base_winrate

    rank_prior_strength = 50.0
    rank_confidence_strength = 50.0
    epsilon = 1e-6

    def _clamp_probability(probability):
        return min(max(float(probability), epsilon), 1.0 - epsilon)

    def _logit(probability):
        probability = _clamp_probability(probability)
        return math.log(probability / (1.0 - probability))

    def _sigmoid(value):
        if value >= 0:
            return 1.0 / (1.0 + math.exp(-value))

        exp_value = math.exp(value)
        return exp_value / (1.0 + exp_value)

    def _get_global_hero_winrate(hero_id):
        try:
            with _connect() as con:
                row = con.execute(
                    """
                    SELECT
                        COALESCE(SUM(pick_count), 0),
                        COALESCE(SUM(win_count), 0)
                    FROM hero_rank_stats
                    WHERE run_id = ? AND hero_id = ?
                    """,
                    (run_id, hero_id),
                ).fetchone()
        except sqlite3.OperationalError:
            return None

        if row is None or row[0] == 0:
            return None

        return row[1] / row[0]

    def _get_rank_adjustment(hero_id):
        global_winrate = _get_global_hero_winrate(hero_id)

        if global_winrate is None:
            return 0.0

        pick_count = get_pick_count(run_id, hero_id, rank)

        if pick_count <= 0:
            return 0.0

        win_count = get_win_count(run_id, hero_id, rank)
        rank_winrate = (win_count + rank_prior_strength * global_winrate) / (
            pick_count + rank_prior_strength
        )
        confidence = pick_count / (pick_count + rank_confidence_strength)

        return confidence * (_logit(rank_winrate) - _logit(global_winrate))

    adjusted_logit = (
        _logit(base_winrate)
        + _get_rank_adjustment(hero_a)
        - _get_rank_adjustment(hero_b)
    )

    return _sigmoid(adjusted_logit)


# get_counter_heroes but have a parameter of rank
def get_counter_heroes_rank(run_id, hero_id, rank):
    if run_id is None:
        run_id = latest_run_id()

    if not run_id:
        return []

    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT hero_a_id, games_played, wins_for_a
                FROM hero_matchups
                WHERE run_id = ? AND hero_b_id = ?
                """,
                (run_id, hero_id),
            ).fetchall()
    except sqlite3.OperationalError:
        return []

    counter_heroes = []

    for row in rows:
        counter_hero_id = row["hero_a_id"]
        winrate = get_rank_adjusted_matchup_winrate(
            run_id, counter_hero_id, hero_id, rank
        )

        if winrate is None:
            continue

        counter_heroes.append({counter_hero_id: winrate})

    counter_heroes.sort(key=lambda row: next(iter(row.values())), reverse=True)

    return counter_heroes


# TABLE hero_ranking


# display all heroes the player play
def get_heropool(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT hr.hero_id
                FROM hero_ranking AS hr
                INNER JOIN heroes AS h
                    ON h.hero_id = hr.hero_id
                WHERE hr.account_id = ?
                ORDER BY
                    hr.score IS NULL,
                    hr.score DESC,
                    hr.percent_rank DESC,
                    hr.hero_id
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return []

    return [row[0] for row in rows]


# get the score of a hero
def get_score(account_id, hero_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT score
                FROM hero_ranking
                WHERE account_id = ? AND hero_id = ?
                """,
                (account_id, hero_id),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# get the percent_rank of a hero
def get_percent_rank(account_id, hero_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT percent_rank
                FROM hero_ranking
                WHERE account_id = ? AND hero_id = ?
                """,
                (account_id, hero_id),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# TABLE heroes

# check whether the hero_id exist
def check_hero_id(hero_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT 1
                FROM heroes
                WHERE hero_id = ?
                """,
                (hero_id,),
            ).fetchone()
    except sqlite3.OperationalError:
        return 0

    if row is None:
        return 0

    return 1

# get the localized_name of the hero
def get_localized_name(hero_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT localized_name
                FROM heroes
                WHERE hero_id = ?
                """,
                (hero_id,),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# TABLE match_llineups

# TABLE matches

# TABLE players




# get the steamid
def get_steamid(account_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT steamid
                FROM players
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# get personname
def get_personname(account_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT personaname
                FROM players
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# get avatar
def get_avatar(account_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT avatar
                FROM players
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# get rank_tier
def get_rank_tier(account_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT rank_tier
                FROM players
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# get computed_mmr
def get_computed_mmr(account_id):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT computed_mmr
                FROM players
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchone()
    except sqlite3.OperationalError:
        return None

    if row is None:
        return None

    return row[0]


# TABLE player_matches


# get all the matches id
def get_matches_id(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT match_id
                FROM player_matches
                WHERE account_id = ?
                ORDER BY start_time DESC, match_id DESC
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return []

    return [row[0] for row in rows]


# calculate the winrate of recent 50 matches
def calculate_recent_winrate(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT player_slot, radiant_win
                FROM player_matches
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return None

    if not rows:
        return None

    wins = 0

    for row in rows:
        player_slot = row["player_slot"]
        radiant_win = row["radiant_win"]

        if player_slot < 128 and radiant_win == 1:
            wins += 1
        elif player_slot >= 128 and radiant_win == 0:
            wins += 1

    return round(wins / len(rows), 2)


# calculate the average kill of the player
def get_average_kill(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT kills
                FROM player_matches
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return None

    if not rows:
        return None

    total_kills = 0

    for row in rows:
        total_kills += row["kills"]

    return total_kills / len(rows)


# calculate the average death of the player
def get_average_death(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT deaths
                FROM player_matches
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return None

    if not rows:
        return None

    total_deaths = 0

    for row in rows:
        total_deaths += row["deaths"]

    return total_deaths / len(rows)


# calculate the average assists of the player
def get_average_assists(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT assists
                FROM player_matches
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return None

    if not rows:
        return None

    total_assists = 0

    for row in rows:
        total_assists += row["assists"]

    return total_assists / len(rows)


# calculate the average rank of the player
def get_average_rank(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT average_rank
                FROM player_matches
                WHERE account_id = ?
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return None

    total_rank = 0
    valid_count = 0

    for row in rows:
        if row["average_rank"] is None:
            continue

        total_rank += row["average_rank"]
        valid_count += 1

    if valid_count == 0:
        return None

    return total_rank / valid_count




# TABLE wardmap


# get the count of the wards
def get_wardmap_count(account_id, ward_type, x, y):
    try:
        with _connect() as con:
            row = con.execute(
                """
                SELECT COALESCE(SUM(count), 0)
                FROM wardmap
                WHERE account_id = ? AND ward_type = ? AND x = ? AND y = ?
                """,
                (account_id, ward_type, int(x), int(y)),
            ).fetchone()
    except sqlite3.OperationalError:
        return 0

    if row is None or row[0] is None:
        return 0

    return row[0]

# the obs wardmap of the player when isRadiant
def get_wardmap_obs_radiant(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT x, y, count
                FROM wardmap
                WHERE account_id = ? AND ward_type = 'obs' AND is_radiant = 1
                ORDER BY x, y
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return {}

    wardmap = {}

    for row in rows:
        location_key = (row["x"], row["y"])
        wardmap[location_key] = row["count"]

    return wardmap

# the sen wardmap of the player when isRadiant
def get_wardmap_sen_radiant(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT x, y, count
                FROM wardmap
                WHERE account_id = ? AND ward_type = 'sen' AND is_radiant = 1
                ORDER BY x, y
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return {}

    wardmap = {}

    for row in rows:
        location_key = (row["x"], row["y"])
        wardmap[location_key] = row["count"]

    return wardmap

def get_wardmap_obs_notradiant(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT x, y, count
                FROM wardmap
                WHERE account_id = ? AND ward_type = 'obs' AND is_radiant = 0
                ORDER BY x, y
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return {}

    wardmap = {}

    for row in rows:
        location_key = (row["x"], row["y"])
        wardmap[location_key] = row["count"]

    return wardmap

def get_wardmap_sen_notradiant(account_id):
    try:
        with _connect() as con:
            rows = con.execute(
                """
                SELECT x, y, count
                FROM wardmap
                WHERE account_id = ? AND ward_type = 'sen' AND is_radiant = 0
                ORDER BY x, y
                """,
                (account_id,),
            ).fetchall()
    except sqlite3.OperationalError:
        return {}

    wardmap = {}

    for row in rows:
        location_key = (row["x"], row["y"])
        wardmap[location_key] = row["count"]

    return wardmap
