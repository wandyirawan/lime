# ⚠️ Arsip — stack lama sebelum rewrite Rust. Aktif: main.

# Lime — Accounting Microservice

Accounting microservice (Python/FastAPI + Granian) for Pomegranate ecosystem.
Double-entry bookkeeping, journal entries, chart of accounts, and Profit & Loss reporting.

## Overview

Lime is the financial brain of the Pomegranate ecosystem. It receives invoices from Orange (Sales), records them as double-entry journal entries, and provides financial reports.

**Lime is optional** — UMKM can run Mangosteen + Salak (inventory only), add Orange (sales tracking), and only deploy Lime when they need proper bookkeeping.

### Integration

```
[Orange Sales] → POST /invoices → [Lime Accounting]
[Orange Sales] → POST /invoices/{id}/mark-paid → [Lime Accounting]
[Pome Dashboard] → GET /profit-loss → [Lime Accounting]
```

### Key Features

- **Double-entry bookkeeping** — every transaction is balanced debit = credit
- **Chart of Accounts** — pre-configured COA for UMKM (Kas, Piutang, Pendapatan, HPP, PPh)
- **Auto journaling** — receives invoice from Orange, automatically creates revenue + PPh entries
- **Payment tracking** — marks invoices as paid, creates cash receipt journal
- **Profit & Loss** — simple P&L report with revenue, COGS, gross/net profit
- **Idempotent** — won't double-book the same invoice

## Architecture

Mirrors Salak/Orange pattern:

```
lime/
├── app/
│   ├── main.py              # FastAPI app, startup migrations
│   ├── config.py            # Settings (dotenv) — port 4005
│   ├── db.py                # Raw psycopg2 helper
│   ├── auth.py              # JWT verification (Mangosteen)
│   ├── schemas/             # Pydantic models
│   │   └── accounting.py    # Invoice, Journal, P&L schemas
│   ├── services/            # Business logic
│   │   └── ledger_service.py  # Journal posting, P&L calculation
│   └── routers/             # Route handlers
│       ├── health.py        # GET /health
│       ├── auth.py          # POST /auth/login (proxy to Mangosteen)
│       ├── invoices.py      # POST /invoices, mark-paid
│       └── journals.py      # GET /accounts, /profit-loss, /journal-entries
├── migrations/
│   └── 001_init.sql         # COA, journal_entries, journal_lines, invoices
├── migrate.py               # Migration runner
├── Makefile                 # Dev commands
├── pyproject.toml
└── README.md
```

**Tech Stack (identical to Salak/Orange):**

| Component | Technology |
|-----------|------------|
| Framework | FastAPI (sync routes) |
| Server | Granian (ASGI) |
| Database | PostgreSQL (raw psycopg2) |
| Auth | JWT via Mangosteen (JWKS/RSA) |
| Configuration | `python-dotenv` |

## API Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/health` | Health check (no auth) |
| POST | `/auth/login` | Proxy login to Mangosteen |
| POST | `/invoices` | Receive invoice from Orange (idempotent) |
| POST | `/invoices/{id}/mark-paid` | Mark invoice as paid → creates payment journal |
| GET | `/invoices` | List invoices |
| GET | `/accounts` | Chart of accounts with balances |
| GET | `/profit-loss` | Profit & Loss report |
| GET | `/journal-entries` | Recent journal entries |

## Chart of Accounts (Pre-configured)

| Code | Name | Type |
|------|------|------|
| 1101 | Kas | Asset |
| 1102 | Piutang Usaha | Asset |
| 1201 | Persediaan | Asset |
| 2101 | Utang Usaha | Liability |
| 2102 | PPh Final Terutang | Liability |
| 3101 | Modal | Equity |
| 4101 | Pendapatan Penjualan | Revenue |
| 4102 | Diskon Penjualan | Revenue |
| 5101 | Harga Pokok Penjualan | Expense |
| 5102 | Biaya Platform | Expense |
| 5103 | Biaya Pengiriman | Expense |
| 5104 | PPh Final (0.5%) | Expense |

## Journal Entry Flow

When Orange sends an invoice (Rp 100,000):

```
Debit:  Piutang Usaha (1102)     100,000
Credit: Pendapatan Penjualan      99,500   (net after PPh)
Debit:  PPh Final (5104)             500   (0.5% UMKM)
Credit: PPh Final Terutang (2102)    500
```

When Orange marks invoice as paid:

```
Debit:  Kas (1101)               100,000
Credit: Piutang Usaha (1102)     100,000
```

## Prerequisites

- Python >= 3.12
- [uv](https://github.com/astral-sh/uv)
- Docker & Docker Compose
- [Mangosteen](https://github.com/wandyirawan/mangosteen) (auth)
- [Orange](https://github.com/wandyirawan/orange) (sends invoices)

## Quick Start

### 1. Clone & Install

```bash
git clone https://github.com/wandyirawan/lime.git
cd lime
uv sync
```

### 2. Start

```bash
make dev
```

### 3. Verify

```bash
curl http://localhost:4005/health
# {"status": "ok", "service": "lime"}
```

## Environment Variables

| Variable | Default | Description |
|----------|---------|-------------|
| `PORT` | `4005` | Listen port |
| `DATABASE_URL` | `postgresql://postgres:***@localhost:5433/lime` | PostgreSQL |
| `ORANGE_URL` | `http://localhost:4003` | Orange Sales URL |
| `MANGOSTEEN_URL` | `http://localhost:4001` | Auth URL |
| `MANGOSTEEN_JWKS_URL` | `http://localhost:4001/api/.well-known/jwks.json` | JWKS |

## Makefile Commands

| Command | Description |
|---------|-------------|
| `make dev` | Start infra + migrate + Granian (port 4005) |
| `make migrate` | Run migrations |
| `make db-reset` | Restart Postgres (no data loss) |
| `make db-nuke` | Destroy all data |
| `make clean` | Remove build artifacts |

## Project Status

- [x] Project skeleton
- [x] Config, DB, auth
- [x] Chart of Accounts (COA)
- [x] Journal entry posting (balanced debit/credit)
- [x] Invoice receive endpoint (idempotent)
- [x] Payment recording
- [x] Profit & Loss report
- [ ] Integration tests
- [ ] COGS tracking from Salak
- [ ] Balance Sheet report

## License

MIT

---

Part of **Pomegranate ecosystem** — Modular ERP. Pick the fruits you need. Skip the rest.
