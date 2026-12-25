#!/usr/bin/env bash
set -euo pipefail

NAME=nit
export PORT=41414

build() {
  local target=$1
  cargo build --release --target "$target"
}

function deploy {
  build "$NAME"
  echo "listening on $PORT"
}

deploy
