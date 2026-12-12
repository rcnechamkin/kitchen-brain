# syntax=docker/dockerfile:1
FROM node:22-bookworm AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/kitchen-brain /kitchen-brain

FROM debian:bookworm-slim
COPY --from=build /kitchen-brain /usr/local/bin/kitchen-brain
COPY --from=web /web/dist /srv/web
ENV WEB_DIR=/srv/web PORT=8600
EXPOSE 8600
CMD ["kitchen-brain"]
