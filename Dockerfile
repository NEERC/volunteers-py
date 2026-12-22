FROM rust:1-bookworm AS build
WORKDIR /src
COPY rust/ rust/
COPY volunteers/auth.html volunteers/
COPY volunteers/static/ volunteers/static/
COPY volunteers/templates/ volunteers/templates/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/rust/target \
    cargo build --release --locked --manifest-path rust/Cargo.toml && \
    install -m 755 rust/target/release/volunteers-rs /usr/local/bin/volunteers-rs

# Compose uses this image for both the migration job and the server.
FROM python:3.13-slim-bookworm AS backend
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY requirements.txt ./
RUN pip install --no-cache-dir -r requirements.txt
COPY alembic.ini ./
COPY volunteers/__init__.py volunteers/
COPY volunteers/alembic/ volunteers/alembic/
COPY volunteers/models/ volunteers/models/
COPY --from=build /usr/local/bin/volunteers-rs /usr/local/bin/
ENV VOLUNTEERS_SERVER__HOST=0.0.0.0
EXPOSE 8000
CMD ["volunteers-rs"]
