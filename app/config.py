from dotenv import load_dotenv
import os
load_dotenv()

class Settings:
    PORT = int(os.getenv("PORT", 8003))
    DATABASE_URL = os.getenv("DATABASE_URL", "postgresql://postgres:***@localhost:5433/lime")
    SALAK_URL = os.getenv("SALAK_URL", "http://localhost:8000")
    ORANGE_URL = os.getenv("ORANGE_URL", "http://localhost:8001")
    MANGOSTEEN_URL = os.getenv("MANGOSTEEN_URL", "http://localhost:4000")
    MANGOSTEEN_JWKS_URL = os.getenv("MANGOSTEEN_JWKS_URL", "http://localhost:4000/api/.well-known/jwks.json")
    ENV = os.getenv("ENV", "development")

settings = Settings()
