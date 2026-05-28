from pydantic import BaseModel
from typing import Optional, List
from datetime import datetime

# --- Invoice (received from Orange) ---
class InvoiceReceived(BaseModel):
    invoice_id: int
    amount: float
    due_date: Optional[str] = None

class MarkPaid(BaseModel):
    payment_reference: str

class InvoiceResponse(BaseModel):
    id: int
    invoice_id: int
    amount: float
    status: str
    created_at: str

# --- Journal Entry ---
class JournalEntryCreate(BaseModel):
    description: str
    entries: List["JournalLineCreate"]

class JournalLineCreate(BaseModel):
    account_code: str       # e.g., "1101" (Kas), "4101" (Revenue), "5101" (COGS)
    account_name: str       # e.g., "Kas", "Pendapatan Penjualan", "HPP"
    debit: float = 0.0
    credit: float = 0.0

class JournalEntryResponse(BaseModel):
    id: int
    entry_number: str
    description: str
    status: str
    total_debit: float
    total_credit: float
    created_at: str

# --- Chart of Accounts ---
class AccountResponse(BaseModel):
    code: str
    name: str
    type: str              # asset, liability, equity, revenue, expense
    balance: float

# --- Profit & Loss ---
class ProfitLossResponse(BaseModel):
    period: str
    total_revenue: float
    total_cogs: float
    gross_profit: float
    total_expenses: float
    net_profit: float

# --- Balance at a glance ---
class BalanceResponse(BaseModel):
    total_assets: float
    total_liabilities: float
    total_equity: float

# --- System Settings ---
class SystemSettingResponse(BaseModel):
    key: str
    value: str
    label: Optional[str] = None
    updated_at: Optional[datetime] = None