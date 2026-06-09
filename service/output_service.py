from sql import query_methods
import requests


def _json_result(value):
    return {"result": value}


def _json_wardmap(wardmap):
    return [
        {"x": location[0], "y": location[1], "count": count}
        for location, count in wardmap.items()
    ]

# get the average benchmark of a hero
#
# benchmark_key:
# "gold_per_min"
# "xp_per_min"
# "kills_per_min"
# "last_hits_per_min"
# "hero_damage_per_min"
# "hero_healing_per_min"
# "tower_damage"

# return num


def get_average_benchmark(hero_id, benchmark_key):
    return _json_result(
        query_methods.get_mean_benchmark(
            query_methods.latest_run_id(), hero_id, benchmark_key
        )
    )


# get the winrate of a hero in different duration
# return dict; key=time; value=winrate
def get_hero_winrate_duration(hero_id):
    return _json_result(
        query_methods.calculate_duration_winrate(
            query_methods.get_durations(query_methods.latest_run_id(), hero_id)
        )
    )


# get the items recommendation of a hero
# time period:
# start
# early
# mid
# late
# return list of dict
def get_items_recommend(hero_id):
    return _json_result(
        query_methods.get_all_items(query_methods.latest_run_id(), hero_id)
    )


# get the recommendation of the counter hero
def get_counter_recommend_global(hero_id):
    return _json_result(
        query_methods.get_counter_heroes(query_methods.latest_run_id(), hero_id)
    )


# rank 1-8 (8 is None)


def get_counter_recommend_rank(hero_id, rank):
    return _json_result(
        query_methods.get_counter_heroes_rank(
            query_methods.latest_run_id(), hero_id, rank
        )
    )


# get the hero pool of a player
# only count the hero with a percent_rank higher than 0.9
def get_hero_pool(account_id):
    pool = query_methods.get_heropool(account_id)
    result = []

    for hero_id in pool:
        if not query_methods.check_hero_id(hero_id):
            continue
        if query_methods.get_percent_rank(account_id, hero_id) < 0.9:
            continue
        if query_methods.get_score(account_id, hero_id) < 4800:
            continue
        result.append(hero_id)

    return _json_result(result)


# search a player using personname


def search_player(personname):
    query = str(personname).strip()

    if not query:
        return _json_result({})

    try:
        res = requests.get(
            "https://api.opendota.com/api/search",
            params={"q": query},
            timeout=30,
        )
        res.raise_for_status()
        players = res.json()
    except requests.RequestException:
        return _json_result({})

    if players is None:
        return _json_result({})

    result = {}

    for player in players:
        avatar = player.get("avatarfull") or player.get("avatar")
        account_id = player.get("account_id")

        if avatar is None or account_id is None:
            continue

        result[avatar] = account_id

    return _json_result(result)


# get the recent winrate of a player
def get_recent_winrate(account_id):
    return _json_result(query_methods.calculate_recent_winrate(account_id))


# get the average kill
def get_recent_kill(account_id):
    return _json_result(query_methods.get_average_kill(account_id))


# get the average death
def get_recent_death(account_id):
    return _json_result(query_methods.get_average_death(account_id))


# get the average assis
def get_recent_assists(account_id):
    return _json_result(query_methods.get_average_assists(account_id))


# get wardmap
def get_wardmap_obs_radiant(account_id):
    return _json_result(
        _json_wardmap(query_methods.get_wardmap_obs_radiant(account_id))
    )


def get_wardmap_sen_radiant(account_id):
    return _json_result(
        _json_wardmap(query_methods.get_wardmap_sen_radiant(account_id))
    )


def get_wardmap_obs_notradiant(account_id):
    return _json_result(
        _json_wardmap(query_methods.get_wardmap_obs_notradiant(account_id))
    )


def get_wardmap_sen_notradiant(account_id):
    return _json_result(
        _json_wardmap(query_methods.get_wardmap_sen_notradiant(account_id))
    )
