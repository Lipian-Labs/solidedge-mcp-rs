#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Fails when a tracked source or config file has no SPDX header in its first three lines.
# Every file is MIT OR Apache-2.0 (CONTRIBUTING.md, "Licence headers").
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

missing=0
while IFS= read -r -d '' file; do
  if ! head -n 3 "$file" | grep -Eq 'SPDX-License-Identifier: MIT OR Apache-2\.0'; then
    echo "missing or unknown SPDX header: $file"
    missing=1
  fi
done < <(git ls-files -z -- '*.rs' '*.toml' '*.yml' '*.yaml' '*.sh' '*.py' '*.cs' '*.ps1' '*.wxs' \
  ':!:Cargo.lock')

if [ "$missing" -ne 0 ]; then
  echo "Add the header described in CONTRIBUTING.md."
  exit 1
fi
echo "every source file has an SPDX header"
