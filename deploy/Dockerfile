FROM docker.io/library/node:24-bookworm-slim AS web
WORKDIR /app
COPY web/package*.json ./
RUN npm ci --no-fund --no-audit
COPY web/ ./
RUN npm run check && npm run build

FROM docker.io/library/rust:1-bookworm AS build
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends \
  libsqlite3-dev cmake g++ git ca-certificates && rm -rf /var/lib/apt/lists/*
# Disable host-specific instructions and optional x86 extensions for portable VPS binaries.
RUN git clone --depth 1 --branch v1.9.6 https://github.com/ggml-org/whisper.cpp.git /tmp/whisper.cpp \
  && cmake -S /tmp/whisper.cpp -B /tmp/whisper.cpp/build \
    -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
    -DGGML_NATIVE=OFF -DGGML_OPENMP=OFF \
    -DGGML_SSE42=OFF -DGGML_AVX=OFF -DGGML_AVX2=OFF \
    -DGGML_BMI2=OFF -DGGML_FMA=OFF -DGGML_F16C=OFF \
    -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_EXAMPLES=ON -DWHISPER_BUILD_SERVER=OFF \
  && cmake --build /tmp/whisper.cpp/build --target whisper-cli -j 2 \
  && install -m 0755 /tmp/whisper.cpp/build/bin/whisper-cli /usr/local/bin/whisper-cli \
  && rm -rf /tmp/whisper.cpp
COPY Cargo.* ./
COPY crates/ crates/
RUN cargo build --release --locked -j 2 -p cadence-server -p cadence

FROM docker.io/library/debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
  ca-certificates ffmpeg libsqlite3-0 sqlite3 poppler-utils unzip fonts-dejavu-core \
  && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/cadence-server /usr/local/bin/
COPY --from=build /src/target/release/cadence /usr/local/bin/
COPY --from=build /usr/local/bin/whisper-cli /usr/local/bin/
COPY --from=web /app/dist/ /srv/web/
ENV CADENCE_WEB=/srv/web CADENCE_BIND=0.0.0.0:3100 CADENCE_DATA=/var/lib/cadence \
  CADENCE_MODELS_DIR=/var/lib/cadence/models CADENCE_WHISPER_BIN=/usr/local/bin/whisper-cli
RUN mkdir /var/lib/cadence && chown 1000:1000 /var/lib/cadence
USER 1000:1000
ENTRYPOINT ["/usr/local/bin/cadence-server"]
