# Serve with Axum

The server is written in Rust with Axum, running on Tokio. Actix Web is a mature alternative, but Axum is much more widely used and shares its middleware with the wider Tower ecosystem.

## Consequences

- Axum is still before 1.0, so upgrades between minor versions can require code changes.
