import sql_methods
import sqlite3
import pathlib

con = sqlite3.connect(pathlib.Path(__file__).parent / "database.db")
cur = con.cursor()


# print(sql_methods.run_full_ingest())

print(sql_methods.initialize_allTABLE(cur))

# print(sql_methods.clear_api_data_trash())
