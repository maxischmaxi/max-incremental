#!/bin/sh
# Builds the game for Linux inside the Steam Runtime, so it starts on systems
# older than this one. Written by the editor, change it as you need.
# MAX_STEAM_APP_ID=<id> builds it for the game's own app on Steam.
set -e
cd "$(dirname "$0")/.."
tool=$(command -v podman || command -v docker)
# rust is installed here on the first run
home="$PWD/target/steamrt/home"
mkdir -p "$home"
user=""
# docker would leave files that belong to root
[ "$(basename "$tool")" = docker ] && user="--user $(id -u):$(id -g)"
exec "$tool" run --rm $user \
  -v "$PWD:$PWD" \
  -v "/stuff/programming/max-game-editor:/stuff/programming/max-game-editor" \
  -e HOME="$home" -e CARGO_HOME="$home/.cargo" -e RUSTUP_HOME="$home/.rustup" \
  -e CARGO_TARGET_DIR="$PWD/target/steamrt" \
  -e MAX_STEAM_APP_ID \
  -w "$PWD" registry.gitlab.steamos.cloud/steamrt/sniper/sdk \
  sh -c '[ -x "$CARGO_HOME/bin/cargo" ] || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal; \
    . "$CARGO_HOME/env"; cargo build --release --no-default-features --features steam'
