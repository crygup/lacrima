FROM rust:bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN cargo build --release --locked
FROM debian:bookworm-slim
COPY --from=build /src/target/release/deadlock-profile-share /usr/local/bin/profile-share
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/profile-share"]
