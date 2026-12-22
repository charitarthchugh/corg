FROM docker.io/library/rust:1-slim-trixie AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/corg /usr/local/bin/corg

FROM docker.io/library/debian:trixie-slim
RUN useradd --uid 10001 corg && install -d -o corg -g corg /data
COPY --from=build /usr/local/bin/corg /usr/local/bin/corg
USER corg
ENV CORG_DATABASE_URL=sqlite:///data/corg.db?mode=rwc CORG_DOCUMENTS_DIR=/data/documents CORG_LISTEN=0.0.0.0:3000
VOLUME /data
EXPOSE 3000
CMD ["corg"]
