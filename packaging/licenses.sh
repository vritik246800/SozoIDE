#!/usr/bin/env bash
# The licence of every crate in the binary, for About (TODO 6.3.1): one line each,
# "name version licence", from `cargo metadata`. Run after changing Cargo.lock; a test fails
# while the list misses a crate of the lock file.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
# Written beside the list and moved over it only when everything worked: a failure never
# leaves it empty (TODO E.4).
TMP="$(mktemp assets/licenses.txt.XXXXXX)"
trap 'rm -f "$TMP"' EXIT
if ! cargo metadata --format-version 1 --locked --offline > "$TMP.json"; then
    rm -f "$TMP.json"
    echo "cargo metadata failed: run 'cargo fetch' first; assets/licenses.txt is unchanged." >&2
    exit 1
fi
python3 -I -c '
import json, sys
data = json.load(open(sys.argv[1]))
for package in sorted(data["packages"], key=lambda p: (p["name"], p["version"])):
    print(package["name"], package["version"], package.get("license") or "see its repository")
' "$TMP.json" > "$TMP"
rm -f "$TMP.json"
[ -s "$TMP" ] || { echo "No crates listed; assets/licenses.txt is unchanged." >&2; exit 1; }
mv "$TMP" assets/licenses.txt
echo "Wrote assets/licenses.txt ($(wc -l < assets/licenses.txt) crates)"
