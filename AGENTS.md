# AGENTS.md — Lime (Finance Core Rumman · Rust + PostgreSQL)

Dokumen ini **sumber kebenaran** lime. Baca utuh sebelum menulis kode.
Stack lama (Python/FastAPI) diarsipkan utuh di branch `totem` — hanya
referensi, jangan jadi dasar keputusan baru.

---

## 1. Apa yang dibangun

Lime = buku besar Rumman: **ledger, jurnal otomatis dari event** (double-entry),
COA, dan laporan keuangan. Ditulis ulang di Rust di atas kit
[pomace](https://github.com/wandyirawan/pomace) supaya lahir dengan fondasi
yang sama dengan service saudara (salak, orange): axum + sqlx + tokio, auth
sanca, telemetry, health, registry fail-closed — semua wiring non-DB datang
dari pomace, bukan ditulis ulang di sini.

- **Orange menjual, lime mencatat.** Order/movement jadi event
  (`rumman.sales.*`, `rumman.inventory.*`); lime mengonsmenya dan menulis
  jurnal. Stack lama menerima invoice lewat HTTP `POST /invoices` dari
  orange — pola itu diganti konsumsi event NATS (outbox di sisi producer).
- Lime **opsional** di deployment UMKM: jalan tanpa lime boleh, tapi begitu
  aktif, semua angka yang masuk harus konsisten.

### Status saat ini (scaffold, fase 1 dari issue #1)

Yang sudah ada: crate Rust (edition 2024), wiring pomace `boot()` (telemetry
+ `/healthz` + `/readyz` + graceful shutdown), config fail-fast, pool sqlx
(eager untuk runtime, lazy untuk test), CLI clap `serve`/`migrate`
(`sqlx::migrate!` tertanam di binary), compose dev DB postgres 18 (port 5438),
Makefile, CI (postgres service), test config fail-fast + boot smoke.

Fase 2 (tiket #2): skema ledger di `migrations/0001`–`0004` — COA sebagai
seed data (14 akun UMKM), jurnal double-entry, periode akuntansi, view saldo
turunan `v_account_balances`, plus trigger DB untuk balance (deferred),
append-only posted, dan period gate. Test integrasi di `tests/db_ledger.rs`.

Fase 3 (tiket #3): domain posting di `src/domain/ledger.rs` —
`post_entry` (satu transaksi: draft → baris → posted), `void_entry`
(posted → void saja), `balances`, `accounts`, `journals`, `profit_and_loss`.
`migrations/0005` menambah `chart_of_accounts.report_group` (klasifikasi
COGS/opex sebagai data) dan sequence `journal_entry_number_seq` untuk
`jv_number` (`JV-YYYYMM-NNNNNN`, aman posting paralel). Test domain di
`tests/domain_ledger.rs`.

Dua bug stack lama **tidak** diport: (1) `net_profit = gross_profit`, dan
(2) semua expense dianggap COGS. P&L sekarang `revenue − cogs − opex −
other`; klasifikasi dari `report_group`, bukan string-matching nama/kode.

Fase 4 (tiket #7): konsumen biaya di `src/consumer.rs` +
`src/domain/costing.rs`, migrasi `0006` — `inventory_cost` (moving average
per `(sku, lokasi)`), `processed_events` (dedupe `event_id`),
`consumer_dead_letter`. Alur jurnal:
`goods_received` → Dr Persediaan / Cr GR-IR;
`stock.changed out` → Dr HPP / Cr Persediaan; `adjust` → selisih;
`return` → balik HPP; `transfer` → tanpa jurnal (nilai pindah);
`in` manual tanpa dokumen beli → dead letter.
Dedup + cost + jurnal berada di SATU transaksi (`post_entry_in_tx`).

**Belum ada:** API, auth, invoice/payment producer (fase 2 belimbing).

## 2. Invariant yang tidak boleh dilanggar

1. **Angka jurnal tidak boleh hilang.** Setiap debit harus punya kredit yang
   cocok (double-entry), dan setiap event yang di-commit producer harus
   berakhir jadi jurnal. Karena pengiriman event adalah **at-least-once**
   (outbox + JetStream), **consumer WAJIB idempotent**: dedupe lewat
   `event_id` (header `Nats-Msg-Id` producer) sebelum menulis jurnal —
   event yang sama datang dua kali = satu jurnal, bukan dua.
2. **Debit = kredit, selalu.** Jurnal yang tidak balance tidak boleh
   di-commit — dijaga validasi di domain dan (di tiket skema) constraint DB.
3. **Uang bukan float.** Kolom `NUMERIC`, di-serialize sebagai string/decimal
   — float hanya di tepi API kalau tidak bisa dihindari, tapi tidak pernah
   menyentuh penjumlahan jurnal.
4. **Ledger append-only.** Jurnal yang sudah posted tidak diedit; salah =
   jurnal koreksi (void + re-post), bukan update.
5. **Fail-closed.** Env wajib kosong = mati di boot (`config.rs` fail-fast).
   Route tak terdaftar di registry pomace = tertutup. Auth middleware tidak
   dipasang setengah-setengah.
6. **SQL ditulis tangan, dicek saat compile** lewat macro sqlx (`query!`/
   `query_as!`) — pola sanca. Tidak ada ORM. Cache `.sqlx/` di-commit supaya
   build tetap hijau tanpa DB.
7. **Migrasi hanya lewat `sqlx migrate`** (`make migrate` atau subcommand
   `lime migrate`). Tidak ada DDL manual di psql.
8. **Business logic tidak masuk pomace.** Apa pun tentang ledger/jurnal/COA/
   pajak hidup di lime, di `domain/`.

## 3. Struktur direktori + aturan dependency

Aturan arah dependency (tidak boleh ada siklus):

```
api/        transport: parse request, validasi bentuk, encode JSON
    ↓
domain/     use-case: aturan kas, transaksi, urutan langkah
    ↓
db/         primitif: SQL bertipe (query!), pool
    ↓
config.rs  state.rs  startup.rs  infrastruktur
```

- `db/` tidak boleh `use crate::api` atau `crate::domain`. Hanya SQL + tipe.
- `domain/` boleh memanggil `db/`, tidak merender HTML.
- `api/` hanya memanggil `domain/`.
- `events/` (tiket domain) = infrastruktur: konsumen NATS + idempotency.
  `domain/` memanggil `events` untuk enqueue, `events` memanggil `db/` —
  tidak ada arah balik.
- Tanpa `mod.rs` — gaya Rust 2018+: `api.rs` + `api/`, `db.rs` + `db/`.

### Resep menambah satu fitur (tiket domain ke depan)

1. `migrations/000N_*.sql` → `make migrate`
2. `src/db/<area>.rs` — query bertipe `query_as!`
3. `src/domain/<area>.rs` — use-case + validasi bisnis
4. `src/api/<area>.rs` — handler tipis + daftarkan route
5. Registry pomace: daftarkan route + permission sebelum bisa di-hit
6. `make prepare` (refresh `.sqlx`) → `make fmt clippy test` → commit

## 4. Stack

| Layer | Pilihan | Versi |
|---|---|---|
| Rust | edition 2024, rustc | 1.99.1 (pinned di rust-toolchain.toml) |
| Kit | pomace (git, rev pin) | `1515934c97ef52a500ea7a25b59a8ca99e02349f` |
| HTTP | axum | 0.8.9 |
| Async | tokio | 1.54.1 |
| DB | sqlx (postgres, macros, migrate, uuid, time, tls-rustls) | 0.9.0 |
| Migrasi | sqlx-cli | 0.9.x |
| Serialisasi | serde + serde_json | 1.0.229 |
| Event (nanti) | async-nats | 0.53.0 (versi salak) |
| Log | tracing + tracing-subscriber | 0.1.44 / 0.3.23 (via pomace) |
| CLI | clap (derive) | 4.6.7 |
| Error di lapisan bootstrap | anyhow | 1 |
| ID | uuid v7 | 1.29.0 |
| DB | PostgreSQL | 18 (dev compose port 5438) |

Versi mengikuti sanca/pomace — jangan menebak versi baru sebelum sanca
bergeser. **Dependency pomace di-pin ke rev** (bukan `branch = "main"`)
supaya build lime tidak ikut bergerak saat pomace masih pre-1.0; naikkan rev
secara sadar per commit, bukan pasif. Pin saat ini = `1515934`, HEAD
`origin/main` pomace yang hijau (diverifikasi `git rev-parse origin/main`
2026-12-02; rev yang sama dipakai salak sejak tiket #7).

## 5. Konfigurasi env

Fail-fast: env wajib kosong = proses mati di boot, bukan 500 di request
pertama. Semua bacaan lewat helper `pomace::config` (`required_env` /
`optional_env`; nilai kosong `FOO=` dianggap tidak diset).

| Env | Wajib | Default | Isi |
|---|---|---|---|
| `DATABASE_URL` | ✅ | — | `postgres://lime:lime@localhost:5438/lime_dev` |
| `LIME_BIND` | — | `127.0.0.1:4005` | alamat listen (4005 = port warisan lime) |
| `LOG_FORMAT` | — | `pretty` | `pretty` di dev, `json` di prod (dibaca pomace telemetry) |
| `RUST_LOG` | — | `info` | filter tracing, mis. `info,lime::db=debug` |
| `IAM_URL` | — | — | base URL IAM sanca; dengan `IAM_JWKS_URL` → auth dipasang |
| `IAM_JWKS_URL` | — | — | `IAM_URL + /.well-known/jwks.json`; fetch sekali di boot |
| `IAM_JWT_ISSUER` | — | — | opsional, dicek hanya kalau diset |
| `IAM_JWT_AUDIENCE` | — | — | app slug `lime`; aud tetap wajib ada di token walau tidak diset |
| `NATS_URL` | — | — | server NATS (`nats://localhost:4222` = jambu). Diset = konsumen `goods_received` + `stock.changed` menyala; tidak diset = worker mati + warning (event menunggu di stream) |

Aturan IAM_*: **keduanya kosong atau keduanya terisi** — setengah config
lebih berbahaya daripada tidak ada.

**Belum dibaca di config (dipasang saat tiket terkait):**

- `S3_*` — finance tidak menyentuh object store; kontrak media milik
  granate. Jangan tambah pembacaan env S3 sebelum ada tiket yang butuh.

## 6. Alur kerja dev

```bash
make db        # postgres 18 di 5438 (compose.yaml)
make migrate   # sqlx migrate run
make dev       # cargo watch, restart saat src/ atau migrations/ berubah
make test      # cargo test
make clippy    # cargo clippy --all-targets -- -D warnings
```

- Test config pakai **reader tiruan** (map), bukan `std::env` — mengutak-atik
  env proses racy antar test.
- `build_app()` dipisah dari `run()` supaya test smoke menyusun router yang
  sama persis dengan yang diserve (pola `startup.rs` sanca).
- `connect_lazy` untuk test wiring: pool tidak membuka koneksi sampai query
  pertama, jadi smoke test hijau tanpa DB nyata.
- Setelah migrasi/query baru: `make prepare` → commit `.sqlx/`.

## 7. Keputusan terbuka

1. **Skema ledger/jurnal** — selesai di tiket #2 (`migrations/0001`–`0004`,
   test `tests/db_ledger.rs`). **Idempotency konsumen event** masih tiket
   domain (schema `event_id`/dedupe belum ada). Invariant §2 membatasi
   bentuknya.
2. **Peta konsumsi event** — `procurement.goods_received` +
   `inventory.stock.changed` selesai (tiket #7). `rumman.sales.*` menyusul
   setelah producer orange#4 ada; invoice/payment setelah fase 2 belimbing.
3. **Auth sanca (aud `lime`) + redaction pomace** — tiket domain.
4. **Parity/laporan** (P&L dst) — tiket domain; report stack lama punya bug
   (net profit = gross profit, semua expense dihitung sebagai COGS) yang
   TIDAK ikut dipindahkan.
5. **Registry pomace** — masih skeleton; sinkron permission → sanca
   menyusul tiket sendiri.

Diperiksa: 2026-12-02 — scaffold fase 1 (totem + scaffold + investigasi
stack lama).
