#!/usr/bin/env bash
# Extracts pjson_rs::json_tree::set with Charon and Aeneas, normalizes the output, and compares it
# with Generated/. Run scripts/fetch-tools.sh first.
# Usage: extract.sh [--update] [--emit-dir DIR]
#   --update    overwrite Generated/ instead of comparing
#   --emit-dir  on drift, write a formal_drift_detected event there
# Exit codes: 0 no drift, 1 drift or failed precondition, 2 usage error.
set -euo pipefail

pkg=$(cd "$(dirname "$0")/.." && pwd)
root=$(cd "$pkg/../.." && pwd)
tools=$pkg/.lake/aeneas

die() {
  echo "::error::extract: $*" >&2
  exit 1
}

update=false
emit=
while (($#)); do
  case $1 in
    --update) update=true; shift ;;
    --emit-dir) emit=${2:?}; shift 2 ;;
    *) echo "extract: unknown argument: $1" >&2; exit 2 ;;
  esac
done

[[ -x $tools/charon && -x $tools/aeneas ]] || die "run scripts/fetch-tools.sh first"
cmp -s "$pkg/lean-toolchain" "$pkg/../lean-toolchain" ||
  die "lean-toolchain differs from formal/lean-toolchain"

# The TRUSTED Map model is a BTreeMap; preserve_order would turn serde_json::Map into an IndexMap.
features=$(cd "$root" && cargo tree --locked -e features -i serde_json --workspace --all-features --target all)
if grep -q preserve_order <<<"$features"; then
  die "serde_json/preserve_order is enabled: the Map model in External/ does not hold"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Caller flags, wrappers and warning levels must not change what Charon sees.
(
  cd "$root"
  unset RUSTC_WRAPPER CARGO_ENCODED_RUSTFLAGS
  RUSTFLAGS='' CARGO_BUILD_WARNINGS=allow CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$pkg/.lake/target}" \
    "$tools/charon" cargo --preset=aeneas --start-from pjson_rs::json_tree::set \
    --dest-file "$work/pjson_rs.llbc" -- -p pjson-rs --locked
)
[[ -s $work/pjson_rs.llbc ]] || die "charon wrote no LLBC"

"$tools/aeneas" -backend lean -split-files -abort-on-error -no-progress-bar \
  -dest "$work/out" -subdir Generated "$work/pjson_rs.llbc"

mkdir "$work/generated"
for file in Types.lean Funs.lean; do
  # Source line numbers would report drift on unrelated edits of the same file.
  sed -E \
    -e "s#Source: '[^']*', lines [0-9:-]+#Source: <normalized>#" \
    -e 's#^public import Generated\.(TypesExternal|FunsExternal)$#public import External.\1#' \
    "$work/out/Generated/$file" >"$work/generated/$file"
done

if $update; then
  cp "$work/generated/Types.lean" "$work/generated/Funs.lean" "$pkg/Generated/"
  echo "extract: Generated/ updated"
  exit 0
fi

if diff -ru "$pkg/Generated" "$work/generated"; then
  echo "extract: Generated/ matches the code"
  exit 0
fi

if [[ -n $emit ]]; then
  mkdir -p "$emit"
  stamp=$(date -u +%Y-%m-%dT%H-%M-%SZ)
  dirty=false
  [[ -z $(git -C "$root" status --porcelain --untracked-files=no) ]] || dirty=true
  cat >"$emit/evt-$stamp-formal_drift_detected.yaml" <<EVENT
event: formal_drift_detected
id: evt-$stamp-formal_drift_detected
created: "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
package: PjsExtracted
commit: $(git -C "$root" rev-parse HEAD)
dirty: $dirty
produced_by: extract.sh
requirements: [FR-082-004]
statements_sha256: "$("$pkg/scripts/check-approval.sh" --digest)"
EVENT
fi
die "the code and formal/Extracted/Generated differ; run extract.sh --update and review the diff"
