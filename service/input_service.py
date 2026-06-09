from sql import sql_methods
import pathlib
import sqlite3


def _json_result(value):
    return {"result": value}


# get cur
def get_cur():
    con = sqlite3.connect(pathlib.Path(__file__).parent / "database.db")
    cur = con.cursor()
    return cur


# ingest all static data
def load_all_static_data():
    flag = 1
    while flag:
        if sql_methods.run_full_ingest() == 1:
            flag = 0
    return _json_result(clear_cache_trash())


# update heroes
def update_herores():
    sql_methods.get_heroes()
    sql_methods.ingest_heroes(get_cur())
    return _json_result(clear_cache_trash())


# update matchups
def update_matchups():
    sql_methods.get_all_hero_matchups()
    sql_methods.ingest_all_hero_matchups(get_cur())
    return _json_result(clear_cache_trash())


# update hero_rank_stats
def update_hero_rank_stats():
    sql_methods.get_heroStats()
    sql_methods.ingest_all_hero_rank_stats(get_cur())
    return _json_result(clear_cache_trash())


# update hero_item_popularity
def update_hero_item_popularity():
    sql_methods.get_all_hero_item_popularity()
    sql_methods.ingest_all_hero_item_popularity(get_cur())
    return _json_result(clear_cache_trash())


# update hero_durations
def update_hero_durations():
    sql_methods.get_all_hero_durations()
    sql_methods.ingest_all_hero_durations(get_cur())
    return _json_result(clear_cache_trash())


# update hero_benchmarks
def update_hero_benchmarks():
    sql_methods.get_all_hero_benchmarks()
    sql_methods.ingest_all_hero_benchmarks(get_cur())
    return _json_result(clear_cache_trash())


# load the player into sql
def load_player(account_id):
    flag = 1
    while flag:
        if sql_methods.full_player_ingest(account_id) == 1:
            flag = 0
    return _json_result(clear_cache_trash())


# clear all cache trash
def clear_cache_trash():
    return sql_methods.clear_api_data_trash()


# clear all sql trash
def clear_sql_trash():
    return _json_result(sql_methods.clear_sql_trash())
