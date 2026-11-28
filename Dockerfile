# SaveBridge's command line in a container, for batch work on Linux, a NAS or
# a build server. The window needs a desktop browser, so it isn't included.
#
#   docker build -t savebridge .
#   docker run --rm -v "$PWD:/saves" savebridge scan /saves

FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked --bin savebridge

FROM debian:trixie-slim
COPY --from=build /src/target/release/savebridge /usr/local/bin/savebridge
# Settings and the backups of anything a conversion replaces. Mount a named
# volume here (-v savebridge-data:/data) to keep them between runs.
ENV SAVEBRIDGE_HOME=/data
VOLUME ["/data"]
WORKDIR /saves
ENTRYPOINT ["savebridge"]
CMD ["help"]
