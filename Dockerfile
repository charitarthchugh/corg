FROM docker.io/library/rust:1-slim-trixie AS build
# ONNX Runtime, which reads photos, is C++. The build downloads it and links
# it into the corg binary, so the image below needs only the C++ standard
# library, which Debian already includes.
RUN apt-get update && apt-get install --yes --no-install-recommends g++ && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/corg /usr/local/bin/corg

FROM docker.io/library/debian:trixie-slim
# Corg downloads the photo-reading models over HTTPS.
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 corg && install -d -o corg -g corg /data
COPY --from=build /usr/local/bin/corg /usr/local/bin/corg
USER corg
ENV CORG_DATABASE_URL=sqlite:///data/corg.db?mode=rwc CORG_DATA_DIR=/data CORG_LISTEN=0.0.0.0:3000
VOLUME /data
EXPOSE 3000
CMD ["corg"]
