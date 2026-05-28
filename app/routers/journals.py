from fastapi import APIRouter, Depends, Query
from typing import Optional
import psycopg2
from psycopg2.extras import RealDictCursor
from ..config import settings
from ..auth import verify_token
from ..services.ledger_service import ensure_chart_of_accounts, get_profit_loss

router = APIRouter()

@router.get("/accounts")
def list_accounts(user=Depends(verify_token)):
    """List chart of accounts with current balances."""
    conn = psycopg2.connect(settings.DATABASE_URL, cursor_factory=RealDictCursor)
    try:
        ensure_chart_of_accounts(conn)
        with conn.cursor() as cur:
            cur.execute("SELECT code, name, type, balance FROM chart_of_accounts ORDER BY code")
            rows = cur.fetchall()
            return [dict(r) for r in rows]
    finally:
        conn.close()

@router.get("/profit-loss")
def profit_loss(
    start_date: Optional[str] = Query(None, description="Start date YYYY-MM-DD"),
    end_date: Optional[str] = Query(None, description="End date YYYY-MM-DD"),
    user=Depends(verify_token),
):
    """Simple Profit & Loss report."""
    conn = psycopg2.connect(settings.DATABASE_URL)
    try:
        ensure_chart_of_accounts(conn)
        result = get_profit_loss(conn, start_date, end_date)
        result["period"] = f"{start_date or 'beginning'} → {end_date or 'now'}"
        return result
    finally:
        conn.close()

@router.get("/journal-entries")
def list_journal_entries(
    limit: int = Query(50, le=200),
    user=Depends(verify_token),
):
    """List recent journal entries."""
    conn = psycopg2.connect(settings.DATABASE_URL, cursor_factory=RealDictCursor)
    try:
        with conn.cursor() as cur:
            cur.execute("""
                SELECT id, entry_number, description, total_debit, total_credit, status, created_at
                FROM journal_entries
                ORDER BY created_at DESC
                LIMIT %s
            """, (limit,))
            rows = cur.fetchall()
            return [dict(r) for r in rows]
    finally:
        conn.close()
