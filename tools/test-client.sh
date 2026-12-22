#!/usr/bin/env bash
# The client's tests that need neither the game nor Windows: every client/*_test.cpp but the ones listed below.
# A new test runs here by itself; one that cannot build on Linux goes in the list with what it needs.
#
#   tools/test-client.sh                          every test
#   tools/test-client.sh gait_test follow_test    only these
#   tools/test-client.sh --server target/release/vimp-server
#                                                 also wire_test: the client's C++ protocol against that server
#
# Set CXX for another compiler, JOBS for how many build at once.
set -u
cd "$(dirname "$0")/.."

windows_only=(
  crashwatch_test frame_capture_test mouseblock_test nui_surface_test pads_test roster_test script_guard_test
  shot_test signtext_test syscursor_test trace_test   # windows.h
  game_view_calls_test game_view_test scripts_test    # windows.h and the scripts' Lua
  voice_local_test voice_test                         # libopus and Windows audio
  map_catalog_test                                    # C++20 (std::erase_if); run by the Windows job
)
server=
only=()
while [ $# -gt 0 ]; do
  case "$1" in
    --server) server=$(realpath "${2:?--server needs a path}") || exit 2; shift 2 ;;
    -*) sed -n '2,11p' "$0"; exit 2 ;;
    *) only+=("$1"); shift ;;
  esac
done

out=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$out"' EXIT
export out CXX="${CXX:-g++}"
export VERSION=$(sed -n 's/^version *= *"\(.*\)"/\1/p' cli/Cargo.toml | head -1)

build() {
  "$CXX" -std=c++17 -Wall -Wextra -Werror -DVIMP_VERSION_STR="\"$VERSION\"" -o "$out/$1" "client/$1.cpp" > "$out/$1.log" 2>&1
}
run_one() {
  if ! build "$1"; then echo "FAIL $1 (does not build)"; cat "$out/$1.log"; return 1; fi
  if ! timeout 120 "$out/$1" > "$out/$1.log" 2>&1; then echo "FAIL $1"; tail -60 "$out/$1.log"; return 1; fi
  echo "ok   $1"
}
export -f build run_one

tests=()
if [ ${#only[@]} -gt 0 ]; then
  for t in "${only[@]}"; do
    [ -f "client/$t.cpp" ] || { echo "no test client/$t.cpp"; exit 2; }
  done
  tests=("${only[@]}")
else
  for f in client/*_test.cpp; do
    t=$(basename "$f" .cpp)
    [ "$t" = wire_test ] && continue   # with --server, below
    case " ${windows_only[*]} " in *" $t "*) continue ;; esac
    tests+=("$t")
  done
fi

fail=0
printf '%s\n' "${tests[@]}" | xargs -P "${JOBS:-$(nproc)}" -I{} bash -c 'run_one {}' || fail=1

# The C++ client against the Rust server, 30 % of the datagrams lost each way: as an older game talks, and with
# batches, quantized snapshots and session tokens (--phase0). Each on its own server, at the same time.
if [ -n "$server" ]; then
  if build wire_test; then
    wire() {   # name, port, options...
      local name=$1 port=$2 pid rc; shift 2
      mkdir -p "$out/$name.d"
      (cd "$out/$name.d" && exec "$server" --bind "127.0.0.1:$port") > "$out/$name.server" 2>&1 < /dev/null &
      pid=$!
      sleep 1
      timeout 60 "$out/wire_test" "127.0.0.1:$port" "$@" > "$out/$name.log" 2>&1; rc=$?
      kill $pid 2>/dev/null
      if [ $rc -ne 0 ]; then
        echo "FAIL wire_test $*"; grep -v '^  ok' "$out/$name.log"; tail -20 "$out/$name.server"; return 1
      fi
      echo "ok   wire_test $*"
    }
    wire plain 27799 0.3 & p1=$!
    wire phase0 27800 0.3 --phase0 & p2=$!
    wait $p1 || fail=1
    wait $p2 || fail=1
  else
    echo "FAIL wire_test (does not build)"; cat "$out/wire_test.log"; fail=1
  fi
fi
[ $fail = 0 ] && echo "client tests: all ok (${#tests[@]}${server:+ and wire_test})" || echo "client tests: FAILED"
exit $fail
