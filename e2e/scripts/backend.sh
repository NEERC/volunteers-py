#!/bin/sh
# Starts the backend of the e2e stack: creates the database if needed,
# applies migrations and starts the Rust server. Run from the repository root.
# The database is never dropped, so data of previous runs stays for manual testing.
set -e

node e2e/scripts/prepare-db.mjs
.venv/bin/alembic upgrade head
exec cargo run --locked --manifest-path rust/Cargo.toml
