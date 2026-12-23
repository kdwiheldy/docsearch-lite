# ---- Build stage: compile a release binary (SQLite is compiled in via rusqlite "bundled") ----
FROM rust:1.100-slim-trixie AS builder
WORKDIR /app

# Build dependencies first with placeholder sources, so this slow layer stays cached
# until Cargo.toml / Cargo.lock change, not on every source edit.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main() {}" > src/main.rs && touch src/lib.rs \
    && cargo build --release \
    && rm -rf src

COPY src ./src
# touch makes cargo notice the real sources are newer than the placeholder build.
RUN touch src/main.rs src/lib.rs && cargo build --release

# ---- Runtime stage: small image with only the binary, running as a non-root user ----
FROM debian:trixie-slim
RUN useradd --system --uid 10001 docsearch \
    && mkdir -p /data /app/sample_docs \
    && chown docsearch /data
COPY --from=builder /app/target/release/docsearch-lite /usr/local/bin/docsearch-lite

WORKDIR /app
ENV HOST=0.0.0.0 \
    PORT=8080 \
    DATABASE_PATH=/data/docsearch.db \
    INGEST_ROOT=/app/sample_docs \
    RUST_LOG=info
USER docsearch
EXPOSE 8080
CMD ["docsearch-lite"]
