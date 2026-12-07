# Lime — Finance Core Rumman

[![Powered by Rust](https://img.shields.io/badge/powered%20by-Rust-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)

Lime itu buku besar Rumman: **ledger, jurnal otomatis dari event** (double-entry),
COA, dan laporan keuangan (P&L, dst). Lagi di-rewrite total ke **Rust** di atas
kit [pomace](https://github.com/wandyirawan/pomace) — Python/FastAPI + Granian
yang lama sudah dipensiunkan.

> 🗄️ Stack lama (Python/FastAPI + Granian) diarsipkan utuh di branch [`totem`](../../tree/totem)
> (tag `totem-v0`). Riwayat commit utuh — no rewrite, no orphan. Aktif: `main`.

## Kenapa rewrite

Finance itu bagian yang paling tidak boleh salah: angka jurnal tidak boleh
hilang, tidak boleh dobel, dan debit harus selalu = kredit. Stack lama masih
HTTP-call dari orange (tanpa event bus), money pakai float, dan nomor jurnal
dirakit dari `MAX(id)+1` — rentan race. Rewrite Rust di atas pomace memberi
fondasi yang sama dengan service saudara (axum + sqlx + tokio, auth sanca,
outbox NATS) dan tipe uang yang benar (`NUMERIC`, bukan float).

## Status

Fase 1 (scaffold) selesai: crate Rust di atas pomace `boot()`, config
fail-fast, pool sqlx, CLI `serve`/`migrate`, compose dev DB (postgres 18,
port 5438), CI. Skema ledger + domain + konsumen event menyusul di
sub-tiket — lihat issue [#1](../../issues/1).

```bash
make db        # postgres 18 di 5438
make dev       # cargo run (serve), default 127.0.0.1:4005
make test && make clippy
```

## Tiket

- Parent epic: [#1](../../issues/1) — rewrite finance ke Rust (jurnal otomatis dari event)

## Lisensi

Apache-2.0. Lihat [LICENSE](LICENSE).
