FROM rust:1-bookworm AS builder
RUN apt-get update && apt-get install -y --no-install-recommends gcc-arm-linux-gnueabihf protobuf-compiler \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add armv7-unknown-linux-musleabihf
ENV CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER=arm-linux-gnueabihf-gcc
WORKDIR /work
COPY Cargo.toml Cargo.lock build.rs ./
COPY proto proto
COPY src src
RUN cargo build --locked --release --target armv7-unknown-linux-musleabihf

FROM scratch
COPY --from=builder /work/target/armv7-unknown-linux-musleabihf/release/rustdesk-glkvm /rustdesk-glkvm
