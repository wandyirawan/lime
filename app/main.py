from fastapi import FastAPI
from fastapi.middleware.cors import CORSMiddleware
import logging
from dotenv import load_dotenv
from ..config import settings
from ..auth import security  # noqa: F401
from .routers import health, auth, invoices, journals
from .routers import settings as settings_router

load_dotenv()
logging.basicConfig(level=logging.INFO)
logger = logging.getLogger(__name__)

app = FastAPI(title="Lime Accounting")

# CORS — allow all Pomegranate frontends
app.add_middleware(
    CORSMiddleware,
    allow_origins=["http://localhost:4021", "http://127.0.0.1:4021"],
    allow_credentials=True,
    allow_methods=["*"],
    allow_headers=["*"],
)

# Include routers
app.include_router(health.router, tags=["health"])
app.include_router(auth.router, tags=["auth"])
app.include_router(invoices.router, tags=["invoices"])
app.include_router(journals.router, tags=["journals"])
app.include_router(settings_router.router)

# Startup: run migrations
@app.on_event("startup")
def startup():
    logger.info("Running migrations...")
    try:
        from migrate import run_migrations
        run_migrations()
        logger.info("Migrations done.")
    except Exception as e:
        logger.error(f"Migration failed: {e}")
