SHELL := /bin/bash
DB_URL ?= postgres://lime:lime@localhost:5438/lime_dev
export DATABASE_URL := $(DB_URL)

.PHONY: help db db-down dev run build test fmt clippy migrate prepare clean

help:            ## daftar target
	@grep -E '^[a-z-]+:.*##' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  %-12s %s\n", $$1, $$2}'

db:              ## postgres 18 saja (dev, port 5438)
	docker compose up -d db
	@until docker compose exec -T db pg_isready -U lime -d lime_dev >/dev/null 2>&1; do sleep 0.5; done

db-down:         ## hentikan database dev
	docker compose down

dev:             ## auto-reload: src/ + migrations/
	cargo watch -w src -w migrations -x "run --bin lime"

run:             ## jalankan server
	cargo run --bin lime

build:           ## build release
	cargo build --release

test:            ## jalankan test
	cargo test

fmt:             ## format kode
	cargo fmt --all

clippy:          ## lint ketat
	cargo clippy --all-targets -- -D warnings

migrate:         ## terapkan migrasi database (sqlx-cli)
	sqlx migrate run

prepare:         ## refresh cache .sqlx (wajib setelah migrasi/query baru)
	cargo sqlx prepare -- --all-targets

clean:
	cargo clean
