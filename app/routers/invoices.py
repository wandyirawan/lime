from fastapi import APIRouter, HTTPException, Depends
from pydantic import BaseModel
from typing import Optional
import psycopg2
from ..config import settings
from ..auth import verify_token
from ..schemas.accounting import InvoiceReceived, MarkPaid, InvoiceResponse
from ..services.ledger_service import ensure_chart_of_accounts, record_sale, record_payment

router = APIRouter()

@router.post("/invoices", status_code=201)
def receive_invoice(invoice: InvoiceReceived, user=Depends(verify_token)):
    """Receive invoice from Orange/Sales service. Creates journal entries for revenue."""
    conn = psycopg2.connect(settings.DATABASE_URL)
    try:
        ensure_chart_of_accounts(conn)
        
        # Check idempotency — don't double-book
        with conn.cursor() as cur:
            cur.execute(
                "SELECT id FROM invoices WHERE invoice_id = %s",
                (invoice.invoice_id,)
            )
            existing = cur.fetchone()
            if existing:
                return {"status": "ok", "message": "Invoice already recorded", "id": existing[0]}
            
            # Insert invoice record
            cur.execute("""
                INSERT INTO invoices (invoice_id, amount, due_date, status)
                VALUES (%s, %s, %s, 'pending')
                RETURNING id
            """, (invoice.invoice_id, invoice.amount, invoice.due_date))
            inv_id = cur.fetchone()[0]
            conn.commit()
        
        # Create journal entry for the sale
        record_sale(conn, invoice.invoice_id, invoice.amount)
        
        return InvoiceResponse(
            id=inv_id,
            invoice_id=invoice.invoice_id,
            amount=invoice.amount,
            status="pending",
            created_at=str(invoice.due_date or ""),
        )
    except psycopg2.Error as e:
        conn.rollback()
        raise HTTPException(status_code=500, detail=f"Database error: {e}")
    finally:
        conn.close()

@router.post("/invoices/{invoice_id}/mark-paid")
def mark_invoice_paid(invoice_id: int, payment: MarkPaid, user=Depends(verify_token)):
    """Mark invoice as paid. Creates journal entries for cash receipt."""
    conn = psycopg2.connect(settings.DATABASE_URL)
    try:
        ensure_chart_of_accounts(conn)
        
        with conn.cursor() as cur:
            cur.execute(
                "SELECT id, amount, status FROM invoices WHERE invoice_id = %s",
                (invoice_id,)
            )
            inv = cur.fetchone()
            if not inv:
                raise HTTPException(status_code=404, detail="Invoice not found")
            if inv[2] == "paid":
                return {"status": "ok", "message": "Invoice already paid"}
            
            cur.execute("""
                UPDATE invoices
                SET status = 'paid', payment_reference = %s, updated_at = NOW()
                WHERE invoice_id = %s
            """, (payment.payment_reference, invoice_id))
            conn.commit()
        
        # Create journal entry for payment
        record_payment(conn, invoice_id, float(inv[1]), payment.payment_reference)
        
        return {"status": "ok", "message": "Invoice marked as paid"}
    except psycopg2.Error as e:
        conn.rollback()
        raise HTTPException(status_code=500, detail=f"Database error: {e}")
    finally:
        conn.close()

@router.get("/invoices")
def list_invoices(status: Optional[str] = None, user=Depends(verify_token)):
    """List all invoices, optionally filtered by status."""
    conn = psycopg2.connect(settings.DATABASE_URL)
    try:
        with conn.cursor() as cur:
            if status:
                cur.execute(
                    "SELECT id, invoice_id, amount, status, created_at FROM invoices WHERE status = %s ORDER BY created_at DESC",
                    (status,)
                )
            else:
                cur.execute(
                    "SELECT id, invoice_id, amount, status, created_at FROM invoices ORDER BY created_at DESC LIMIT 100"
                )
            rows = cur.fetchall()
            return [dict(r) for r in rows]
    finally:
        conn.close()
