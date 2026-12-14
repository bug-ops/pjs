#!/usr/bin/env bash
# Negative tests of check-approval.sh and check-axioms.sh: each tampering must be rejected for its
# own reason, on a throwaway copy of formal/.
# Usage: test-gates.sh approval | axioms
#   approval  needs git and python3 with a YAML parser, and no Lean
#   axioms    needs `lake build` in this checkout, whose Lake dependencies the copy borrows
# Exit codes: 0 passed, 1 failed, 2 usage.
set -euo pipefail

pkg=$(cd "$(dirname "$0")/.." && pwd)
formal=$(dirname "$pkg")
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT
suite=${1:-}
[[ $suite == approval || $suite == axioms ]] || { echo "usage: test-gates.sh approval | axioms" >&2; exit 2; }

# die may run under a redirection into the work directory, which the trap deletes.
exec 3>&2
die() {
  echo "::error::test-gates: $*" >&3
  exit 1
}

copy=$work/formal
ext=$copy/Extracted
mkdir -p "$ext"
for entry in "$formal"/*; do
  [[ $entry == "$pkg" ]] || cp -R "$entry" "$copy/"
done
for entry in "$pkg"/* "$pkg/.gitignore"; do
  cp -R "$entry" "$ext/"
done
git -C "$work" init --quiet
echo '.lake/' >>"$work/.git/info/exclude"
commit() {
  git -C "$work" -c user.name=test -c user.email=test@invalid -c commit.gpgsign=false \
    commit --quiet --no-verify --allow-empty -m "$1"
}
git -C "$work" add -A
commit base
commit head

approval() {
  bash "$ext/scripts/check-approval.sh" --base HEAD
}

axioms() {
  (cd "$ext" && lake build Proofs.SetRefines) >"$work/build.log" 2>&1 || die "$(cat "$work/build.log")"
  bash "$ext/scripts/check-axioms.sh"
}

accepts() {
  "$1" >"$work/out.log" 2>&1 || die "$1 rejected the untouched copy: $(cat "$work/out.log")"
}

# rejects GATE REASON: then restores the copy.
rejects() {
  ! "$1" >"$work/out.log" 2>&1 || die "$1 accepted a change that must fail with: $2"
  grep -qF -- "$2" "$work/out.log" || die "$1 failed without '$2': $(cat "$work/out.log")"
  git -C "$work" checkout --quiet -- .
  git -C "$work" clean --quiet -fd
  echo "test-gates: $1 rejects: $2"
}

if [[ $suite == approval ]]; then
  records=("$ext"/approvals/*.yaml)
  record=${records[0]}

  accepts approval
  echo '-- tampered' >>"$ext/Spec/SetRefines.lean"
  rejects approval "the L3 statements changed"
  ln -s SetRefines.lean "$ext/Spec/Link.lean"
  rejects approval "not a regular file"
  echo '# tampered' >>"$record"
  rejects approval "approval records are immutable"
  rm "$record"
  rejects approval "approval records are immutable"
  forged=evt-9999-01-01T00-00-00Z-l3_statements_approved
  sed -e "s/^id: .*/id: $forged/" -e 's/^created: .*/created: "9999-01-01T00:00:00Z"/' \
    -e 's/^previous_approval: .*/previous_approval: does-not-exist/' "$record" >"$ext/approvals/$forged.yaml"
  rejects approval "previous_approval must be"
else
  mkdir "$ext/.lake"
  cp -R "$formal/.lake" "$copy/"
  cp -R "$pkg/.lake/build" "$pkg/.lake/config" "$ext/.lake/"
  ln -s "$pkg/.lake/aeneas" "$pkg/.lake/packages" "$ext/.lake/"

  # proofs BODY: replaces the proof module inside the namespace of the statement.
  proofs() {
    printf 'import Spec.SetRefines\n\nnamespace Pjs.Extracted\n\n%s\n\nend Pjs.Extracted\n' "$1" \
      >"$ext/Proofs/SetRefines.lean"
  }

  stated='theorem set_refines : setRefines := by sorry'

  accepts axioms
  proofs 'theorem set_refines : True := trivial'
  rejects axioms "the type of set_refines is not setRefines"
  proofs "$stated
theorem unused : False := by sorry"
  rejects axioms "Pjs.Extracted.unused depends on sorryAx"
  proofs "$stated
axiom cheat : False"
  rejects axioms "Pjs.Extracted.cheat depends on Pjs.Extracted.cheat"
fi
echo "test-gates: $suite passed"
