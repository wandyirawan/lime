import logging
import psycopg2
from typing import Optional, List, Dict
from ..config import settings

logger = logging.getLogger(__name__)

def get_setting(conn, key: str, default: str) -> str:
    """
    Read a system setting from the database.
    Falls back to default if setting not found.
    """
    try:
        with conn.cursor() as cur:
            cur.execute(
                "SELECT value FROM system_settings WHERE key = %s",
                (key,)
            )
            row = cur.fetchone()
            if row:
                return row[0]
    except Exception as e:
        logger.warning(f"Failed to read setting {key}: {e}")
    
    return default

COA = {
    "1101": {"name": "Kas",                   "type": "asset"},
    "1102": {"name": "Piutang Usaha",         "type": "asset"},
    "1201": {"name": "Persediaan",            "type": "asset"},
    "2101": {"name": "Utang Usaha",           "type": "liability"},
    "2102": {"name": "PPh Final Terutang",    "type": "liability"},
    "3101": {"name": "Modal",                 "type": "equity"},
    "4101": {"name": "Pendapatan Penjualan",  "type": "revenue"},
    "4102": {"name": "Diskon Penjualan",      "type": "revenue"},
    "5101": {"name": "Harga Pokok Penjualan", "type": "expense"},
    "5102": {"name": "Biaya Platform",        "type": "expense"},
    "5103": {"name": "Biaya Pengiriman",      "type": "expense"},
    "5104": {"name": "PPh Final (0.5%)",      "type": "expense"},
}

def ensure_chart_of_accounts(conn):
    """Ensure all COA accounts exist in the database."""
    with conn.cursor() as cur:
        for code, info in COA.items():
            cur.execute("""
                INSERT INTO chart_of_accounts (code, name, type, balance)
                VALUES (%s, %s, %s, 0)
                ON CONFLICT (code) DO NOTHING
            """, (code, info["name"], info["type"]))
        conn.commit()

def post_journal_entry(conn, description: str, lines: List[Dict]) -> int:
    """Post a balanced journal entry. Returns entry_id."""
    total_debit = sum(line["debit"] for line in lines)
    total_credit = sum(line["credit"] for line in lines)
    
    if abs(total_debit - total_credit) > 0.001:
        raise ValueError(f"Journal unbalanced: debit={total_debit}, credit={total_credit}")
    
    with conn.cursor() as cur:
        # Get next entry number
        cur.execute("SELECT COALESCE(MAX(id), 0) + 1 AS next_id FROM journal_entries")
        next_id: int = cur.fetchone()[0]
        entry_number = f"JV-{next_id:06d}"
        
        # Insert header
        cur.execute("""
            INSERT INTO journal_entries (entry_number, description, total_debit, total_credit, status)
            VALUES (%s, %s, %s, %s, 'posted')
            RETURNING id
        """, (entry_number, description, total_debit, total_credit))
        entry_id: int = cur.fetchone()[0]
        
        # Insert lines
        for line in lines:
            cur.execute("""
                INSERT INTO journal_lines (journal_entry_id, account_code, account_name, debit, credit)
                VALUES (%s, %s, %s, %s, %s)
            """, (entry_id, line["account_code"], line["account_name"], line["debit"], line["credit"]))
            
            # Update COA balance (debit increases asset/expense, credit increases liability/equity/revenue)
            account = COA.get(line["account_code"], {})
            acc_type = account.get("type", "")
            if acc_type in ("asset", "expense"):
                balance_change = line["debit"] - line["credit"]
            else:
                balance_change = line["credit"] - line["debit"]
            
            cur.execute("""
                UPDATE chart_of_accounts
                SET balance = balance + %s, updated_at = NOW()
                WHERE code = %s
            """, (balance_change, line["account_code"]))
        
        conn.commit()
    
    logger.info(f"Journal posted: {entry_number} — {description}")
    return entry_id

def record_sale(conn, invoice_id: int, amount: float):
    """
    Record a sale transaction:
      Debit:  Piutang Usaha (1102)  — amount
      Credit: Pendapatan Penjualan (4101) — amount
      Debit:  PPh Final (5104)      — PPh rate * amount
      Credit: PPh Final Terutang (2102) — PPh rate * amount
    """
    pph_rate = float(get_setting(conn, 'tax.pph_final_rate', '0.005'))
    pph = round(amount * pph_rate, 2)
    net = amount - pph
    
    logger.info(f"Recording sale: invoice={invoice_id}, amount={amount}, PPh={pph}")
    
    lines = [
        {"account_code": "1102", "account_name": "Piutang Usaha", "debit": amount, "credit": 0},
        {"account_code": "4101", "account_name": "Pendapatan Penjualan", "debit": 0, "credit": net},
        {"account_code": "5104", "account_name": "PPh Final (0.5%)", "debit": pph, "credit": 0},
        {"account_code": "2102", "account_name": "PPh Final Terutang", "debit": 0, "credit": pph},
    ]
    
    return post_journal_entry(
        conn,
        description=f"Penjualan — Invoice #{invoice_id} (Rp {amount:,.0f})",
        lines=lines,
    )

def record_payment(conn, invoice_id: int, amount: float, payment_reference: str):
    """
    Record payment received:
      Debit:  Kas (1101)              — amount
      Credit: Piutang Usaha (1102)    — amount
    """
    logger.info(f"Recording payment: invoice={invoice_id}, amount={amount}, ref={payment_reference}")
    
    lines = [
        {"account_code": "1101", "account_name": "Kas", "debit": amount, "credit": 0},
        {"account_code": "1102", "account_name": "Piutang Usaha", "debit": 0, "credit": amount},
    ]
    
    return post_journal_entry(
        conn,
        description=f"Pembayaran — Invoice #{invoice_id} via {payment_reference} (Rp {amount:,.0f})",
        lines=lines,
    )

def get_profit_loss(conn, start_date: Optional[str] = None, end_date: Optional[str] = None) -> dict:
    """Calculate simple Profit & Loss from journal entries."""
    with conn.cursor() as cur:
        revenue = _sum_by_type(cur, "revenue", start_date, end_date)
        cogs = _sum_by_type(cur, "expense", start_date, end_date)
    
    gross_profit = revenue - cogs
    net_profit = gross_profit
    
    return {
        "total_revenue": revenue,
        "total_cogs": cogs,
        "gross_profit": gross_profit,
        "total_expenses": cogs,
        "net_profit": net_profit,
    }

def _sum_by_type(cur, acc_type: str, start_date: Optional[str] = None, end_date: Optional[str] = None) -> float:
    query = """
        SELECT COALESCE(SUM(
            CASE WHEN c.type IN ('revenue') THEN jl.credit - jl.debit
                 WHEN c.type IN ('expense', 'asset') THEN jl.debit - jl.credit
                 ELSE 0
            END
        ), 0) AS total
        FROM journal_lines jl
        JOIN journal_entries je ON jl.journal_entry_id = je.id
        JOIN chart_of_accounts c ON jl.account_code = c.code
        WHERE je.status = 'posted'
    """
    params = []
    # Filter by account type
    query += " AND c.type = %s"
    params.append(acc_type)
    
    if start_date:
        query += " AND je.created_at >= %s"
        params.append(start_date)
    if end_date:
        query += " AND je.created_at <= %s"
        params.append(end_date)
    
    cur.execute(query, params)
    return float(cur.fetchone()["total"])
