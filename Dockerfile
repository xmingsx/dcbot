# Stage 1: Build binary
FROM rust:1-bookworm AS builder

WORKDIR /app

# Cache dependencies first
COPY Cargo.toml ./
RUN mkdir -p discordbot && echo "fn main() {}" > discordbot/bot.rs \
    && cargo build --release -j 2

# Copy full source and rebuild
COPY discordbot ./discordbot
RUN touch discordbot/bot.rs && cargo build --release -j 2

# Stage 2: Minimal runtime image
FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app

COPY --from=builder /app/target/release/bot /app/bot
COPY discordbot/assets ./discordbot/assets
COPY discordbot/*.ogg ./discordbot/

ENV PORT=8080
EXPOSE 8080

CMD ["/app/bot"]
