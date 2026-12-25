#!/bin/sh
# rustc for the Linux release build (scripts/compile.ts sets it as RUSTC_WRAPPER). Cargo names
# the target for what goes into nit and names none for what runs on the builder: build scripts
# and what they use. Those are linked to musl's shared libc, so bindgen can load libclang; a
# static program cannot load a library. What goes into nit is left as it is: static.
rustc="$1"
shift
case " $* " in
  *" --target "*) exec "$rustc" "$@" ;;
  *) exec "$rustc" "$@" -C target-feature=-crt-static ;;
esac
