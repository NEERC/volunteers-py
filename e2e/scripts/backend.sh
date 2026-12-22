#!/bin/sh
# Starts the backend of the e2e stack: creates the database if needed,
# applies migrations and starts the selected server. Run from the repository root.
# The database is never dropped, so data of previous runs stays for manual testing.
set -e

node e2e/scripts/prepare-db.mjs
.venv/bin/alembic upgrade head
if [ "${E2E_BACKEND:-python}" = rust ]; then
    export VOLUNTEERS_MAILING__WORKER_ENABLED=true
    exec cargo run --locked --manifest-path rust/Cargo.toml
fi
exec .venv/bin/uvicorn volunteers.app:app --host 127.0.0.1 --port "$VOLUNTEERS_SERVER__PORT"
