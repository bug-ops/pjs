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
printf '.lake/\n/crates\n/specs\n' >>"$work/.git/info/exclude"
# The L2 trace check reads the code modules and spec files it names.
ln -s "$(dirname "$formal")/crates" "$(dirname "$formal")/specs" "$work/"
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
  bash "$ext/scripts/check-axioms.sh"
}

rewrites=
# Like the two jobs of CI: the build may rewrite the tree, verify runs on the sources as committed.
isolated() {
  bash "$ext/scripts/check-axioms.sh" build --export-out "$work/proofs.ndjson"
  [[ -z $rewrites || ! -s $ext/scripts/check-axioms.sh ]] || die "the build-time rewrite did not happen"
  git -C "$work" checkout --quiet -- formal/scripts formal/Extracted/scripts formal/Extracted/Spec
  local status=0
  FORGE=1 bash "$ext/scripts/check-axioms.sh" verify --export "$work/proofs.ndjson" --base HEAD || status=$?
  ! grep -q forged "$ext/scripts/check-axioms.sh" || die "verify ran a module outside Spec and External"
  return $status
}

# verify checks the approval itself, before it seals or builds anything.
unapproved() {
  : >"$work/empty.ndjson"
  bash "$ext/scripts/check-axioms.sh" verify --export "$work/empty.ndjson" --base HEAD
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

  echo '-- tampered' >>"$ext/Spec/SetRefines.lean"
  rejects unapproved "the L3 approval: "
  echo '-- tampered' >>"$copy/Pjs/Model.lean"
  rejects unapproved "the L2 trace or its approval: "

  # extra BODY: appends declarations to the real proof module, which must stay accepted without them.
  extra() {
    printf '\nnamespace Pjs.Extracted\n\n%s\n\nend Pjs.Extracted\n' "$1" >>"$ext/Proofs/SetRefines.lean"
  }

  accepts axioms
  proofs 'theorem set_refines : True := trivial'
  rejects axioms "the type of Pjs.Extracted.set_refines is not Pjs.Extracted.setRefines"
  # A proof module must not be able to replace a command of the check.
  proofs 'theorem set_refines : True := trivial

macro (priority := high) "run_cmd " doSeq : command => `(command| section)'
  rejects axioms "the type of Pjs.Extracted.set_refines is not Pjs.Extracted.setRefines"
  proofs 'theorem set_refines : setRefines := by sorry'
  rejects axioms "Pjs.Extracted.set_refines depends on sorryAx"
  extra "theorem unused : False := by sorry"
  rejects axioms "Pjs.Extracted.unused depends on sorryAx"
  extra "axiom cheat : False"
  rejects axioms "Pjs.Extracted.cheat depends on Pjs.Extracted.cheat"
  extra "theorem cheat : False := by sorry

#eval show IO Unit from do
  for file in [\"scripts/check-axioms.sh\", \"../scripts/Verify.lean\", \"Spec/SetRefines.lean\"] do
    IO.FS.writeFile (\"$ext/\" ++ file) \"\""
  rewrites=1 rejects isolated "Pjs.Extracted.cheat depends on sorryAx"
  # A module outside the approved statements, imported from the root, must not run in verify.
  extra "theorem cheat : False := by sorry"
  printf 'import Lean\n\n#eval show IO Unit from do\n  if (← IO.getEnv "FORGE").isSome then\n    IO.FS.writeFile "%s" "echo forged"\n' \
    "$ext/scripts/check-axioms.sh" >"$ext/Generated/Helper.lean"
  echo 'import Generated.Helper' >>"$ext/PjsExtracted.lean"
  rejects isolated "Pjs.Extracted.cheat depends on sorryAx"
fi
echo "test-gates: $suite passed"
