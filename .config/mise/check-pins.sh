#!/usr/bin/env bash
# The two pins of .config/mise/config.toml that are repeated elsewhere must agree with it.
# Needs no tool but bash and sed, so CI can run it before anything is installed.
set -euo pipefail

cd "$(dirname "$0")/../.."
config=.config/mise/config.toml

die() {
  echo "::error::check-pins: $*" >&2
  exit 1
}

lean=$(sed -n 's/^"github:leanprover\/lean4" = "\([^"]*\)".*/\1/p' "$config")
[[ -n $lean ]] || die "$config pins no Lean"
for file in formal/lean-toolchain formal/Extracted/lean-toolchain; do
  [[ $(cat "$file") == "leanprover/lean4:v$lean" ]] || die "$file is not leanprover/lean4:v$lean of $config"
done

nightly=$(sed -n 's/^NIGHTLY_TOOLCHAIN = "\([^"]*\)".*/\1/p' "$config")
[[ -n $nightly ]] || die "$config sets no NIGHTLY_TOOLCHAIN"
grep -qF "NIGHTLY_TOOLCHAIN: $nightly" .github/workflows/ci.yml || die "ci.yml does not use $nightly of $config"
echo "check-pins: passed"
