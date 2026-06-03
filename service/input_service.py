from sql import sql_methods
import requests


# ingest all static data
def load_all_static_data():
    flag = 1
    while flag:
        if sql_methods.run_full_ingest() == 1:
            flag = 0
    return 1


# load the player into sql
def load_player(account_id):
    return sql_methods.full_player_ingest(account_id)


# clear all cache trash
def clear_cache_trash():
    return sql_methods.clear_api_data_trash()


# clear all sql trash
def clear_cashe_trash():
    return sql_methods.clear_sql_trash()
