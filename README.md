# volunteers-py

## Development

From the project root, use [mise](https://mise.jdx.dev/) to install the tools and dependencies.
`setup` creates `.venv` and copies `.env.example` to `.env` only if `.env` is missing.

```bash
mise trust
mise install
mise run setup
```

Review the database URL in `.env` before applying migrations. For the default local database,
start PostgreSQL with Docker Compose. Skip `mise run db` if PostgreSQL is already running.

```bash
mise run db
mise run migrate
mise run dev
```

The UI runs on http://localhost:3000 and proxies API requests to http://localhost:8000.
To use HTTPS, add `127.0.0.1 nerc-volunteers.itmo.ru` to `/etc/hosts` and run
`mise exec -- caddy run` in another terminal.

Run `mise run check` for lint and type checks, `mise run test` for backend and UI tests,
or `mise tasks` to list all tasks. To enable Git hooks, run `.venv/bin/pre-commit install`.
For [e2e tests](e2e/README.md), install Chromium once with
`mise exec -- pnpm --dir e2e exec playwright install chromium`, then run `mise run e2e`.

## Structure
```
┌───────────────────────────┐
│  Presentation (FastAPI)   │  ← HTTP, GraphQL, CLI, Celery tasks …
├───────────────────────────┤
│  Application / Service    │  ← Use-cases, commands, orchestrates work
├───────────────────────────┤
│  Domain                   │  ← Entities, Value Objects, Aggregates, Domain Events
├───────────────────────────┤
│  Infrastructure / Adapters│  ← SQLAlchemy, Redis, Email, 3rd-party APIs
└───────────────────────────┘
```

```
volunteers/
├── api/
│   └── v1/ # Controllers for API v1
├── core/
│   ├── di.py # Dependency injection
│   ├── db.py # Database connection
│   ├── config.py # Configuration
│   └── logger.py # Logger
├── models/
│   └── base.py # base model for ORM models
├── schemas/
│   └── base.py # Base schema for Pydantic models - both request and response
├── services/
│   └── base.py # Base service for business logic
├── utils/
├── auth/ # Auth services
├── tests/
└── __main__.py

```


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
