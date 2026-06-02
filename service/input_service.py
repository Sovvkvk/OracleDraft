from sql import sql_methods
import requests


# ingest all static data
def load_all_static_data():
    return sql_methods.run_full_ingest()


# load the player into sql
def load_player(account_id):
    return sql_methods.full_player_ingest(account_id)


# clear all cache trash
def clear_cache_trash():
    return sql_methods.clear_api_data_trash()


# clear all sql trash
def clear_cashe_trash():
    return sql_methods.clear_sql_trash()
