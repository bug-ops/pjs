#!/usr/bin/env bash
# Checks after `lake build` that set_refines has the type setRefines, and the axioms of every L3
# declaration, used by a theorem or not: only the kernel's own, and set_refines may additionally use
# sorryAx while it is stated and not proved.
# Exit codes: 0 passed, 1 failed.
set -euo pipefail

pkg=$(cd "$(dirname "$0")/.." && pwd)
kernel="propext Classical.choice Quot.sound"
stated=(set_refines)
proved=(premises_witness model_ok_witness model_err_witness code_ok_witness code_err_witness)

die() {
  echo "::error::check-axioms: $*" >&2
  exit 1
}

work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT

{
  (cd "$pkg" && find Generated External Spec Proofs -name '*.lean' | LC_ALL=C sort) |
    sed -e 's/\.lean$//' -e 's#/#.#g' -e 's/^/import /'
  printf '#print axioms Pjs.Extracted.%s\n' "${stated[@]}" "${proved[@]}"
  cat <<'LEAN'
open Lean in
run_cmd do
  let env ← getEnv
  -- Compared as terms: an elaborated ascription would let a coercion stand in for the statement.
  unless (← getConstInfo ``Pjs.Extracted.set_refines).type == .const ``Pjs.Extracted.setRefines [] do
    throwError "the type of set_refines is not setRefines"
  for module in env.header.moduleNames, data in env.header.moduleData do
    unless [`Generated, `External, `Spec, `Proofs].contains module.getRoot do continue
    for decl in data.constNames do
      for ax in ← collectAxioms decl do
        IO.println s!"uses {privateToUserName decl} {ax}"
LEAN
} >"$work/Axioms.lean"
(cd "$pkg" && lake env lean "$work/Axioms.lean") >"$work/axioms.log" || die "$(cat "$work/axioms.log")"

allowed() {
  local theorem
  [[ " $kernel " == *" $2 "* ]] && return
  [[ $2 == sorryAx ]] || return 1
  for theorem in "${stated[@]}"; do
    [[ $1 == "Pjs.Extracted.$theorem" || $1 == "Pjs.Extracted.$theorem".* ]] && return
  done
  return 1
}

while read -r tag name axiom; do
  [[ $tag == uses ]] || continue
  allowed "$name" "$axiom" || die "$name depends on $axiom"
done <"$work/axioms.log"
for theorem in "${stated[@]}" "${proved[@]}"; do
  grep -qF "'Pjs.Extracted.$theorem' " "$work/axioms.log" || die "no axiom report for $theorem"
done
echo "check-axioms: passed"
