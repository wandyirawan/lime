# Lime — Finance Core Rumman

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

## Tiket

- Parent epic: [#1](../../issues/1) — rewrite finance ke Rust (jurnal otomatis dari event)

## Lisensi

Apache-2.0. Lihat [LICENSE](LICENSE).
