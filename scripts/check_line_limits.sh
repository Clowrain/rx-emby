#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "$0")/.."

find crates -type f -name '*.rs' ! -name '*tests*.rs' -print0 |
    (
        status=0
        while IFS= read -r -d '' file; do
            if grep -Fqx -- "$file" .line-limit-allowlist; then
                continue
            fi
            lines=$(awk 'END { print NR }' "$file")
            if (( lines > 400 )); then
                printf '%s\t%s 行（上限 400）\n' "$file" "$lines" >&2
                status=1
            fi
        done
        exit "$status"
    )
