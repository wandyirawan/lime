from fastapi import APIRouter, Depends, HTTPException, Path
from pydantic import BaseModel
from typing import List
import psycopg2
from psycopg2.extras import RealDictCursor
from ..config import settings as app_settings
from ..auth import verify_token
from ..schemas.accounting import SystemSettingResponse

router = APIRouter(prefix="/settings", tags=["settings"])

class SettingUpdate(BaseModel):
    value: str

@router.get("", response_model=List[SystemSettingResponse])
def list_settings(user=Depends(verify_token)):
    """Get all system settings (key, value, label, updated_at). Auth required."""
    conn = psycopg2.connect(app_settings.DATABASE_URL, cursor_factory=RealDictCursor)
    try:
        with conn.cursor() as cur:
            cur.execute("""
                SELECT key, value, label, updated_at
                FROM system_settings
                ORDER BY key
            """)
            rows = cur.fetchall()
            return [dict(r) for r in rows]
    finally:
        conn.close()

@router.put("/{key}", response_model=SystemSettingResponse)
def update_setting(
    key: str = Path(..., description="Setting key (e.g., 'tax.pph_final_rate')"),
    update_data: SettingUpdate = None,
    user=Depends(verify_token),
):
    """Update a system setting value. Auth required."""
    if not update_data:
        raise HTTPException(status_code=400, detail="Missing update data")

    conn = psycopg2.connect(app_settings.DATABASE_URL, cursor_factory=RealDictCursor)
    try:
        with conn.cursor() as cur:
            # Check if setting exists
            cur.execute("SELECT value FROM system_settings WHERE key = %s", (key,))
            if not cur.fetchone():
                raise HTTPException(status_code=404, detail=f"Setting '{key}' not found")
            
            # Update the setting
            cur.execute("""
                UPDATE system_settings
                SET value = %s, updated_at = NOW()
                WHERE key = %s
                RETURNING key, value, label, updated_at
            """, (update_data.value, key))
            
            row = cur.fetchone()
            conn.commit()
            return dict(row)
    except psycopg2.Error as e:
        conn.rollback()
        raise HTTPException(status_code=500, detail=f"Database error: {e}")
    finally:
        conn.close()
