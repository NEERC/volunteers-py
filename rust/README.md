# volunteers-rs

The Rust backend for the existing volunteers UI. Axum serves the HTTP API,
Socketioxide handles assignment updates, and SQLx talks directly to PostgreSQL.
The binary embeds the existing certificate template, SVG and login page at build time.
It does not start a Python service.

## Try it with the local test stack

Run these commands from the repository root with stable Rust, Cargo and the
[usual e2e prerequisites](../e2e/README.md) installed.

```sh
cargo build --locked --manifest-path rust/Cargo.toml
pnpm --dir e2e test
pnpm --dir e2e stack
```

The last command leaves the UI at http://localhost:3001 for manual testing.
The stack runs Alembic first and uses the repository's Keycloak and Telegram mocks.
Stop any existing e2e stack and unset `E2E_STAND_URL` first so Playwright starts
the local Rust server. The same binary runs in the local stack and the backend image.

## Run the server directly

Use a separate development database with the existing Alembic migrations applied.
Configure the variables in [the example environment](../.env.example). Set a fresh
JWT secret, use HS256 and keep the server bound to localhost for local development.
The database URL accepts either `postgresql://` or `postgresql+asyncpg://`.

```sh
.venv/bin/alembic upgrade head
cargo run --locked --manifest-path rust/Cargo.toml
```

The server reads the same Telegram and Keycloak settings as the Python app.
Point them at test services before trying notifications or test sends. Assignment
notifications and explicit test sends are independent of the queue worker.
The worker runs by default. Set `VOLUNTEERS_MAILING__WORKER_ENABLED=false` to disable it.
The separate `bot` subcommand polls Telegram for incoming updates.

## Checks

```sh
cargo fmt --manifest-path rust/Cargo.toml --check
cargo clippy --locked --manifest-path rust/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path rust/Cargo.toml
```

## Compatibility

- Alembic runs as a separate migration step. The server serves the checked-in
  contract at `/api/v1/openapi.json`. The old Swagger UI is not bundled.
- Templates and filter expressions use MiniJinja with strict undefined values and
  an execution budget. Python-specific expressions and Telegram HTML validation
  can differ. The editor variable catalog in `src/mailing/variables.json` must be
  kept in sync with the rendering context.
- Mailing events send full snapshots on change and on reconnect. Delivery errors,
  validation messages, export filenames and notification text can differ.
- The end-to-end stack exercises test providers. Real provider behavior, load
  and production deployment have not been verified.
