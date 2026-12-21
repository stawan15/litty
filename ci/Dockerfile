FROM rust:latest

# Debian packages and packaging tools needed to build the Linux release artifacts.
# They are baked into the image so each pipeline only rebuilds litty itself; the runner
# keeps Docker layers cached across jobs (see .gitlab-ci.yml).
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev ncurses-bin \
    && rm -rf /var/lib/apt/lists/* \
    && cargo install --locked cargo-deb cargo-generate-rpm
