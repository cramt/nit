#!/bin/sh
# Installs nit, the single binary, from its latest GitHub release:
#
#   curl -fsSL https://raw.githubusercontent.com/sidwebworks/nit/main/install.sh | sh
#
# Arguments go after `sh -s --`:
#
#   curl -fsSL …/install.sh | sh -s -- --beta             the newest release, betas included
#   curl -fsSL …/install.sh | sh -s -- --version v1.3.0   that release
#   curl -fsSL …/install.sh | sh -s -- --dir ~/bin        where it goes (default ~/.local/bin)
#
# NIT_VERSION and NIT_INSTALL_DIR say the same from the environment; an argument wins.
# The asset names and URLs here match scripts/compile.ts and crates/nit/src/app/selfcmd.rs
# (nit update): keep them in step.
set -eu

repo="sidwebworks/nit"
dir="${NIT_INSTALL_DIR:-$HOME/.local/bin}"
version="${NIT_VERSION:-}"
beta=0

say() { printf '%s\n' "$*"; }
die() { printf 'nit: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --beta) beta=1 ;;
    --version) [ $# -gt 1 ] || die "--version needs a release, like v1.3.0"; version="$2"; shift ;;
    --version=*) version="${1#--version=}" ;;
    --dir) [ $# -gt 1 ] || die "--dir needs a folder"; dir="$2"; shift ;;
    --dir=*) dir="${1#--dir=}" ;;
    -h | --help) say "usage: install.sh [--beta] [--version v1.3.0] [--dir <folder>]"; exit 0 ;;
    *) die "unknown argument $1 (try --help)" ;;
  esac
  shift
done
# A release is named with its v: 1.3.0 means v1.3.0.
case "$version" in "" | v*) ;; *) version="v$version" ;; esac

case "$(uname -s)" in
  Darwin) os=darwin ;;
  Linux) os=linux ;;
  *) die "no build for $(uname -s) yet" ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) arch=arm64 ;;
  x86_64 | amd64) arch=x64 ;;
  *) die "no build for $(uname -m) yet" ;;
esac
# An x64 shell under Rosetta still gets the native build.
if [ "$os" = darwin ] && [ "$arch" = x64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
  arch=arm64
fi

# The x64 build uses AVX2 everywhere (.cargo/config.toml): a CPU without it can't run nit.
if [ "$arch" = x64 ]; then
  if [ "$os" = darwin ]; then
    cpu="$(sysctl -n machdep.cpu.leaf7_features 2>/dev/null || true)"
  else
    cpu="$(grep -m 1 '^flags' /proc/cpuinfo 2>/dev/null || true)"
  fi
  # A system that won't say is let through: nit itself checks when it starts.
  case "$cpu" in
    "" | *AVX2* | *avx2*) ;;
    *) die "needs a CPU with AVX2 (Intel from 2013, AMD from 2015); this one has none" ;;
  esac
fi

command -v curl >/dev/null || die "needs curl"
# --beta: GitHub's "latest" never names a beta, so the newest release of any kind is read from
# the list of releases, newest first.
if [ -z "$version" ] && [ "$beta" = 1 ]; then
  version="$(curl -fsSL "https://api.github.com/repos/$repo/releases?per_page=1" |
    sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -n 1)"
  [ -n "$version" ] || die "couldn't read the newest release from GitHub"
fi

asset="nit-$os-$arch.tar.gz"
if [ -n "$version" ]; then
  url="https://github.com/$repo/releases/download/$version/$asset"
else
  url="https://github.com/$repo/releases/latest/download/$asset"
fi
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

say "Downloading $asset"
# A progress bar when someone's watching (curl draws it on stderr); quiet in CI and logs.
if [ -t 2 ]; then progress=--progress-bar; else progress=-s; fi
curl -fSL "$progress" "$url" -o "$tmp/$asset" || die "couldn't download $url"
curl -fsSL "$url.sha256" -o "$tmp/$asset.sha256" || die "couldn't download the checksum"

# The .sha256 file is "<hash>  <name>", made by shasum -a 256.
want="$(cut -d ' ' -f 1 <"$tmp/$asset.sha256")"
if command -v shasum >/dev/null; then
  got="$(shasum -a 256 "$tmp/$asset" | cut -d ' ' -f 1)"
else
  got="$(sha256sum "$tmp/$asset" | cut -d ' ' -f 1)"
fi
[ "$want" = "$got" ] || die "checksum mismatch: expected $want, got $got"

tar -xzf "$tmp/$asset" -C "$tmp"
mkdir -p "$dir"
mv "$tmp/nit" "$dir/nit"
chmod +x "$dir/nit"
say "Installed nit $("$dir/nit" --version) to $dir/nit"

case ":$PATH:" in
  *":$dir:"*) ;;
  *) say "" && say "$dir isn't on your PATH. Add this to your shell's profile:" && say "  export PATH=\"$dir:\$PATH\"" ;;
esac
if ! command -v claude >/dev/null && ! command -v codex >/dev/null; then
  say "" && say "AI features need Claude Code (https://claude.com/claude-code) or Codex."
fi
say "" && say "Run nit inside a git repository."
