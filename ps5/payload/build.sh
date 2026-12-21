#!/usr/bin/env bash
# Builds vimp-ps5-bridge as a PS5 payload (an ELF the console's payload loader runs), on Linux.
#
# Needs: ps5-payload-sdk v0.50 (https://github.com/ps5-payload-dev/sdk), LLVM 18 (clang, lld) and a Rust nightly
# with rust-src. Rust's FreeBSD std is built for the PS5 (-Z build-std) and ps5-std-rt (beside this script) fills
# the gaps between the PS5's FreeBSD 11 and what std expects.
#
#   PS5_PAYLOAD_SDK=/opt/ps5-payload-sdk ps5/payload/build.sh
#
# The ELF: target/x86_64-sie-ps5-std/release/vimp-ps5-bridge (docs/PS5.md says how to run it).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
sdk="${PS5_PAYLOAD_SDK:-/opt/ps5-payload-sdk}"
llvm="${LLVM_DIR:-/usr/lib/llvm-18}"
nightly="${PS5_NIGHTLY:-nightly-2026-12-15}"
[ -x "$sdk/bin/prospero-clang" ] || { echo "PS5_PAYLOAD_SDK: no ps5-payload-sdk at $sdk" >&2; exit 1; }
[ -x "$llvm/bin/clang" ] || { echo "LLVM_DIR: no LLVM 18 at $llvm" >&2; exit 1; }

export PS5_PAYLOAD_SDK="$sdk" PATH="$sdk/bin:$llvm/bin:$PATH"
t=x86_64_sie_ps5_std
export "CC_$t=$sdk/bin/prospero-clang" "CXX_$t=$sdk/bin/prospero-clang++" "AR_$t=$sdk/bin/prospero-ar"
export "CFLAGS_$t=-fPIC -ffile-prefix-map=$root=."
export RUSTFLAGS="--remap-path-prefix=$root=. --remap-path-prefix=$HOME=~"

cd "$root"
cargo +"$nightly" build --release -p vimp-ps5-bridge \
  -Z build-std=std,panic_abort -Z json-target-spec --target "$here/x86_64-sie-ps5-std.json"
elf="${CARGO_TARGET_DIR:-$root/target}/x86_64-sie-ps5-std/release/vimp-ps5-bridge"
if strings "$elf" | grep -q "$HOME"; then
  echo "the payload holds paths of this machine" >&2
  exit 1
fi
echo "built: $elf"
