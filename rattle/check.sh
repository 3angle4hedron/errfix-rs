#!/bin/bash
# Builds the Rattle core and holds it to the same conformance tests as the pure-Rust twin:
# every vector in vectors/errfix-v1.jsonl, the malformed-request table and the randomized
# differential sweep, all through the built binary. Needs RATTLE_HOME (see build.sh).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
"$here/build.sh"
cd "$here/.."
ERRFIX_RATTLE_CORE_BIN="$here/build/errfix-rattle" cargo test --locked --test rattle_twin
