import os
import glob
import psycopg2
from dotenv import load_dotenv

load_dotenv()

def run_migrations():
    conn = psycopg2.connect(os.getenv("DATABASE_URL"))
    cur = conn.cursor()
    migration_files = sorted(glob.glob("migrations/*.sql"))
    for f in migration_files:
        with open(f, "r") as file:
            sql = file.read()
            cur.execute(sql)
            print(f"Applied {f}")
    conn.commit()
    cur.close()
    conn.close()

if __name__ == "__main__":
    run_migrations()
