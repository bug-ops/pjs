#!/usr/bin/env bash
# Mechanical gate of lean-verify, in two halves. `build` runs lake build, which runs project code,
# and exports the proofs; nothing it produces is trusted. `verify` builds the model and statements
# from a tree without proofs, and Verify.lean checks the export against them in the kernel. Only
# `verify` writes proof events. Its verdict counts only in a job that never ran `build`; without a
# subcommand both run here, which checks honest proofs but contains nothing.
# Usage: check-gate.sh [build|verify] [--formal-dir DIR] [--level L0|L1|L2] [--emit-dir DIR]
#                      [--allow-unapproved] [--export-out FILE] [--export FILE]
#   --level             cap every requirement's target at this level (default: each at its target)
#   --emit-dir          write proof_checked or proof_failed there (never inside formal/events)
#   --allow-unapproved  skip the approval check, for self-checks while drafting; emits nothing
#   --export-out        build: where to write the export
#   --export            verify: the export to check
# Exit codes: 0 gate passed, 1 gate failed, 2 usage or setup error.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=seal.sh
source "$here/seal.sh"
mode=all
case ${1:-} in
  build | verify) mode=$1; shift ;;
esac
formal=formal
level=()
emit=()
approval=(--require-approval)
export_file=

usage() {
  echo "check-gate: $*" >&2
  exit 2
}

while (($#)); do
  case $1 in
    --formal-dir) formal=${2:?}; shift 2 ;;
    --level) level=(--level "${2:?}"); shift 2 ;;
    --emit-dir) emit=(--emit-dir "${2:?}"); shift 2 ;;
    --allow-unapproved) approval=(); shift ;;
    --export-out) [[ $mode == build ]] || usage "--export-out belongs to build"; export_file=${2:?}; shift 2 ;;
    --export) [[ $mode == verify ]] || usage "--export belongs to verify"; export_file=${2:?}; shift 2 ;;
    -h | --help) sed -n '2,14p' "$0"; exit 0 ;;
    *) usage "unknown argument: $1" ;;
  esac
done

# Only verify writes events: after a build in the same process the event would prove nothing.
if ((${#emit[@]})) && { ((${#approval[@]} == 0)) || [[ $mode != verify ]]; }; then
  usage "--emit-dir needs the verify subcommand and cannot be combined with --allow-unapproved"
fi
[[ $mode == all || -n $export_file ]] || usage "$mode needs its export file"
[[ -f $formal/trace.yaml ]] || usage "$formal/trace.yaml not found"
command -v lake >/dev/null || usage "lake not on PATH (install elan: https://lean-lang.org/install)"

formal=$(cd "$formal" && pwd -P)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
work=$(cd "$work" && pwd -P)
trace=(python3 "$here/trace-check.py" --formal-dir "$formal")

build_export() {
  local request package names=()
  (cd "$formal" && lake build) || return 1
  request=$("${trace[@]}" gate-file) || return 1
  package=$(sed -n 's/^specs \(.*\)\.Spec$/\1/p' <<<"$request")
  while IFS= read -r name; do names+=("$name"); done \
    < <(awk '$1 == "statement" { print $3 } $1 == "witness" { print $2 }' <<<"$request")
  (cd "$formal" && lake env lean --run "$here/Export.lean" "$package.Proofs" "$package" -- \
    ${names[@]+"${names[@]}"}) >"$1"
}

if [[ $mode == build ]]; then
  build_export "$(cd "$(dirname "$export_file")" && pwd -P)/$(basename "$export_file")" || exit 1
  exit 0
fi

build=ok
lean=skipped
if [[ $mode == all ]]; then
  export_file=$work/proofs.ndjson
  build_export "$export_file" >"$work/build.log" 2>&1 || build=failed
else
  # Not resolved through its directory: a missing export must end in proof_failed, not in set -e.
  [[ $export_file == /* ]] || export_file=$PWD/$export_file
fi

# An invalid trace or an unapproved statement fails before anything is built; audit reports why.
if [[ $build == ok ]] &&
  "${trace[@]}" check ${level[@]+"${level[@]}"} ${approval[@]+"${approval[@]}"} >/dev/null 2>&1; then
  request=$("${trace[@]}" gate-file ${level[@]+"${level[@]}"})
  modules=$(awk '$1 == "import" { print $2 }' <<<"$request")
  files=()
  for module in $modules; do files+=("$(module_file "$module")"); done
  seal "$formal" "$work/sealed" "${files[@]}"
  # shellcheck disable=SC2046,SC2086
  if (cd "$work/sealed" && lake build $(printf '+%s ' $modules)) >"$work/build.log" 2>&1; then
    lean_bin=$(cd "$work/sealed" && lean --print-prefix)/bin/lean
    {
      echo "$request"
      echo "own $work/sealed/.lake/build/lib/lean"
      echo "export $export_file"
    } >"$work/request"
    lean=ok
    env -u LEAN_PATH "$lean_bin" --run "$here/Verify.lean" "$work/request" >"$work/gate.log" 2>&1 || lean=failed
  else
    sealed_hint >>"$work/build.log"
    build=failed
  fi
fi

"${trace[@]}" audit ${level[@]+"${level[@]}"} ${approval[@]+"${approval[@]}"} ${emit[@]+"${emit[@]}"} \
  --build "$build" --build-log "$work/build.log" --lean "$lean" --lean-log "$work/gate.log"
