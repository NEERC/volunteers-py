# volunteers-py

## Development

add `127.0.0.1	nerc-volunteers.itmo.ru` to `/etc/hosts`
then run `caddy run` (might ask for sudo)

## UI

```bash
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui run dev
```

## Backend

The [Rust backend](rust/README.md) serves HTTP and Socket.IO and runs the
Telegram mailing worker. Python 3.13 is used for database migrations.
Install stable Rust, start PostgreSQL 16 and configure the local environment.

```bash
docker compose -f docker-compose-dev.yaml up -d db
python3.13 -m venv .venv
.venv/bin/pip install -r requirements.txt
cp -n .env.example .env
```

Set a fresh `VOLUNTEERS_JWT__SECRET` in `.env`, configure the login providers and
set `VOLUNTEERS_SERVER__HOST=127.0.0.1` for local development. Use the
[isolated browser tests](e2e/README.md) to work with mock providers.

```bash
.venv/bin/alembic upgrade head
cargo run --locked --manifest-path rust/Cargo.toml
```

## Structure

- `rust/src/` contains the server, Telegram bot and mailing worker.
- `rust/openapi.json` defines the HTTP contract. Update it alongside the
  handlers and regenerate the client with `pnpm --dir ui run openapi-ts`.
- `volunteers/models/` and `volunteers/alembic/` contain SQLAlchemy metadata and
  migration history. Run `.venv/bin/alembic check` after applying migrations.
- `volunteers/templates/`, `volunteers/static/` and `volunteers/auth.html`
  are embedded in the binary at build time.
- `ui/` contains the React application and `e2e/` contains the Playwright suite.

## TODO:

- [X] Add more fields in the registration form and gray it out if user have already filled the form, allowing to edit it with a click of a button
- [X] Telegram user migration mechanism
- [X] Day Position assignment table
- [X] Experience in the assignment table
- [X] Experiment with a sliding drawer for the users
- [X] Scores
- [X] Hall manager positions
- [X] Attendance
- [X] Copy assignments from one day to another
- [X] Year specific positions should be copied from the previous year with theirs scores saved
- [X] Diploma generation
- [X] csv export
- [X] Reactive assignments broadcasts
- [X] swap halls and positions so that positions are inside halls.
- [X] Gender in regestration form
- [ ] Notifications by selecting users
- [ ] Volunteer photos
