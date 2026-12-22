localias:
    sudo go run github.com/peterldowns/localias/cmd/localias@latest run

caddy:
    sudo caddy run

start-ui:
    cd ui && pnpm run dev


start-backend:
    cargo run --locked --manifest-path rust/Cargo.toml
