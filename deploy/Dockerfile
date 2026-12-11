FROM node:24-bookworm-slim AS web
WORKDIR /app
COPY web/package*.json ./
RUN if [ -f package-lock.json ]; then npm ci; else npm install; fi
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends libsqlite3-dev && rm -rf /var/lib/apt/lists/*
COPY Cargo.* ./
COPY crates/ crates/
RUN cargo build --release --locked -j 2 -p cadence-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
  ca-certificates ffmpeg libsqlite3-0 sqlite3 poppler-utils unzip fonts-dejavu-core \
  && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/cadence-server /usr/local/bin/
COPY --from=web /app/dist/ /srv/web/
ENV CADENCE_WEB=/srv/web CADENCE_BIND=0.0.0.0:3100 CADENCE_DATA=/var/lib/cadence
RUN mkdir /var/lib/cadence && chown 1000:1000 /var/lib/cadence
USER 1000:1000
ENTRYPOINT ["/usr/local/bin/cadence-server"]
