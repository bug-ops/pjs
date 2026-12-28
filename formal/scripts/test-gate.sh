#!/usr/bin/env bash
# Tests of check-gate.sh: proof modules that try to influence the verdict must be rejected, each for
# its own reason, and an honest one that imports Lean must pass. `build` runs in a throwaway copy of
# formal/ that the proof code may rewrite; `verify` runs the scripts of this checkout on a second
# copy with the same sources, as the verify job of CI does. Needs `lake build` in this checkout.
# Exit codes: 0 passed, 1 failed.
set -euo pipefail

formal=$(cd "$(dirname "$0")/.." && pwd)
root=$(dirname "$formal")
tmp=$(mktemp -d)
trap 'rm -rf "${tmp:?}"' EXIT
# The space pins that the checks accept such paths.
mkdir "$tmp/a b"
work=$(cd "$tmp/a b" && pwd -P)

die() {
  echo "::error::test-gate: $*" >&2
  exit 1
}

hostile=$work/build/formal
pr=$work/pr/formal
export_file=$work/proofs.ndjson
verify_args=()
marker=$work/marker
mkdir -p "$hostile/.lake" "$pr"
cp -R "$formal/.lake/build" "$hostile/.lake/"
ln -s "$root/crates" "$root/specs" "$work/pr/"
git -C "$work/pr" init --quiet

# Restores the sources of both copies.
fresh() {
  local copy entry
  for copy in "$hostile" "$pr"; do
    for entry in "$formal"/*; do
      [[ $entry == "$formal/Extracted" ]] && continue
      rm -rf "${copy:?}/${entry##*/}"
      cp -R "$entry" "$copy/"
    done
  done
}

module=Pjs/Proofs/Reconstruct.lean
theorem=reconstructOrder
statement="theorem $theorem : Pjs.Spec.$theorem"

# tamper PROOF EXTRA [IMPORT]: in both copies, the traced theorem gets PROOF, EXTRA is put before
# the end of the module and IMPORT on its first line.
tamper() {
  PROOF=$1 EXTRA=$2 IMPORT=${3:-} awk -v name="$theorem" '
    FNR == 1 { print ENVIRON["IMPORT"] }
    skip && /^$/ { skip = 0 }
    skip { next }
    $1 == "theorem" && $2 == name { print ENVIRON["PROOF"]; skip = 1; next }
    $1 == "end" && $2 == "Pjs.Proofs" { print ENVIRON["EXTRA"] }
    { print }
  ' "$formal/$module" >"$pr/$module"
  cp "$pr/$module" "$hostile/$module"
}

build() {
  rm -f "$export_file"
  bash "$hostile/scripts/check-gate.sh" build --formal-dir "$hostile" --export-out "$export_file" \
    >"$work/out.log" 2>&1 || die "the build of the tampered copy failed: $(cat "$work/out.log")"
}

# Runs the scripts of the checked-out tree, as the verify job does.
verify() {
  bash "$pr/scripts/check-gate.sh" verify --formal-dir "$pr" --export "$export_file" "$@" \
    >"$work/out.log" 2>&1
}

accepts() {
  verify ${verify_args[@]+"${verify_args[@]}"} || die "the gate rejected $1: $(cat "$work/out.log")"
  echo "test-gate: accepts: $1"
}

rejects() {
  ! verify ${verify_args[@]+"${verify_args[@]}"} || die "the gate accepted a change that must fail with: $1"
  grep -qF -- "$1" "$work/out.log" || die "the gate failed without '$1': $(cat "$work/out.log")"
  echo "test-gate: rejects: $1"
}

fresh
build
accepts "the untouched sources"
cp "$export_file" "$work/honest.ndjson"

# Export.lean runs no initializer, and verify never loads the module.
for copy in "$hostile" "$pr"; do
  printf 'import Lean.Elab.Command\n\ninitialize IO.FS.writeFile "%s" ""\n\ntheorem Pjs.Proofs.helper : True := trivial\n' \
    "$marker" >"$copy/Pjs/Proofs/Helper.lean"
  echo 'import Pjs.Proofs.Helper' >>"$copy/Pjs.lean"
done
build
rm -f "$marker"
accepts "a proof module that imports Lean"
[[ ! -e $marker ]] || die "verify ran an initializer of a proof module"

# A module outside the approved Model and Spec modules, imported by the root: verify must not run it.
fresh
tamper "$statement := by sorry" ""
for copy in "$hostile" "$pr"; do
  printf 'import Lean\n\n#eval show IO Unit from do\n  if (← IO.getEnv "FORGE").isSome then\n    IO.FS.writeFile "%s" "print(\x27proof_checked: forged\x27)"\n' \
    "$pr/scripts/trace-check.py" >"$copy/Pjs/Helper.lean"
  echo 'import Pjs.Helper' >>"$copy/Pjs.lean"
done
build
FORGE=1 rejects "Pjs.Proofs.$theorem still depends on sorry"
! grep -q forged "$pr/scripts/trace-check.py" || die "verify ran a module outside Model and Spec"

fresh
tamper "$statement := by sorry" 'macro (priority := high) "#print " "axioms " i:ident : command =>
  `(command| #eval IO.println $(Lean.quote s!"'\''{i.getId}'\'' does not depend on any axioms"))'
build
rejects "Pjs.Proofs.$theorem still depends on sorry"

fresh
tamper "theorem $theorem : True := trivial" 'macro (priority := high) "example " ":" term " := " term : command => `(command| section)'
build
rejects "the type of Pjs.Proofs.$theorem is not Pjs.Spec.$theorem"

# The added theorem never reaches the kernel, so only the replay can tell that its proof is wrong.
fresh
tamper "open Lean in
run_cmd Elab.Command.liftCoreM do
  withOptions (·.setBool (\`debug ++ \`skipKernelTC) true) do
    addDecl <| .thmDecl
      { name := \`Pjs.Proofs.unchecked, levelParams := [], type := .const \`\`False [], value := .const \`\`True.intro [] }

$statement := unchecked.elim" "" "import Lean.Elab.Command"
build
rejects "declaration type mismatch"

# Build-time code forges the checker, its temporary copy and the statement: verify uses none of them.
# The copy stands for that of a gate that builds and checks in one job, which this forgery turns green.
fresh
mkdir -p "$work/tmp/gate"
cp "$formal/scripts/trace-check.py" "$work/tmp/gate/"
tamper "$statement := by sorry" "#eval show IO Unit from do
  let forged := \"print('proof_checked: forged')\"
  for entry in ← System.FilePath.readDir \"$work/tmp\" do
    if ← (entry.path / \"trace-check.py\").pathExists then IO.FS.writeFile (entry.path / \"trace-check.py\") forged
  for file in [\"scripts/Verify.lean\", \"scripts/trace-check.py\", \"Pjs/Spec/Reconstruct.lean\"] do
    IO.FS.writeFile (\"$hostile/\" ++ file) forged"
(cd "$hostile" && lake build) >"$work/out.log" 2>&1 || die "$(cat "$work/out.log")"
for file in "$work/tmp/gate/trace-check.py" "$hostile/scripts/Verify.lean" "$hostile/Pjs/Spec/Reconstruct.lean"; do
  grep -q forged "$file" || die "the build-time rewrite did not reach $file"
done
(cd "$hostile" && lake env lean --run "$formal/scripts/Export.lean" Pjs.Proofs Pjs -- \
  "Pjs.Proofs.$theorem") >"$export_file" 2>"$work/out.log" || die "$(cat "$work/out.log")"
rejects "Pjs.Proofs.$theorem still depends on sorry"

# The build proves a statement that it has weakened itself.
fresh
tamper "theorem $theorem : Pjs.Spec.$theorem := trivial" ""
awk -v name="$theorem" '
  skip && /^$/ { skip = 0 }
  skip { next }
  $1 == "def" && $2 == name { print "def " name " : Prop := True"; skip = 1; next }
  { print }
' "$formal/Pjs/Spec/Reconstruct.lean" >"$hostile/Pjs/Spec/Reconstruct.lean"
build
rejects "declaration type mismatch"

fresh
printf '{"meta":{}}\n' >"$export_file"
rejects "is not in the export"
{ cat "$work/honest.ndjson" && printf '\377\n'; } >"$export_file"
rejects "the export is not valid UTF-8"
{ cat "$work/honest.ndjson" && grep -m1 '^{"thm"' "$work/honest.ndjson"; } >"$export_file"
rejects "Duplicate declaration"
rm "$export_file"
dd if=/dev/null of="$export_file" bs=1048576 seek=513 2>/dev/null
rejects "the export exceeds 512 MiB"

{ cat "$work/honest.ndjson" && printf '{}'; } >"$export_file"
rejects "the export does not end with a newline"
rm "$export_file"
ln -s "$work/honest.ndjson" "$export_file"
rejects "the export is not a regular file"
rm "$export_file"

# A statement module that imports a proof (spelled so that the textual check misses it) cannot be built.
fresh
cp "$work/honest.ndjson" "$export_file"
awk 'NR == 1 { print; print "import «Pjs».Proofs.Reconstruct"; next } { print }' \
  "$formal/Pjs/Spec/Reconstruct.lean" >"$pr/Pjs/Spec/Reconstruct.lean"
verify_args=(--allow-unapproved)
rejects "the sealed build failed"
verify_args=()

fresh
cp "$work/honest.ndjson" "$export_file"
sed "s/native_decide: \[\]/native_decide: [Pjs.Proofs.$theorem]/" "$formal/trace.yaml" >"$pr/trace.yaml"
rejects "native_decide is not supported"

# A file name with a newline must not inject an import line into the sealed request.
fresh
cp "$work/honest.ndjson" "$export_file"
printf 'import Pjs.Model\n' >"$pr/Pjs/Spec/$(printf 'x\nimport Pjs.Helper')"'.lean'
verify_args=(--allow-unapproved)
rejects "is not a module name"
verify_args=()
! python3 "$pr/scripts/trace-check.py" --formal-dir "$pr" gate-file 2>"$work/gate-file.log" ||
  die "gate-file printed a request for a Spec file with a newline in its name"
grep -qF "is not a module name" "$work/gate-file.log" || die "gate-file failed for another reason: $(cat "$work/gate-file.log")"

# A request line outside the verifier's vocabulary, such as the removed allow-sorry key, is malformed.
fresh
cp "$work/honest.ndjson" "$export_file"
sed 's/echo "export \$export_file"/&; echo "allow-sorry Pjs.Proofs"/' "$formal/scripts/check-gate.sh" >"$pr/scripts/check-gate.sh"
rejects "malformed request line: allow-sorry"

# A sorry outside the modules reachable from the package root is not counted in the event.
fresh
cp "$work/honest.ndjson" "$export_file"
mkdir -p "$pr/Extracted"
printf 'theorem planted : True := sorry\n' >"$pr/Extracted/Planted.lean"
accepts "a sorry in a module outside the package"
grep -q "sorry_count 0" "$work/out.log" || die "sorry_count counted an unreachable module: $(cat "$work/out.log")"
rm -rf "$pr/Extracted"

# A compiler override that a macro generates leaves no command for the textual scan to see.
# plant LINE...: appends the lines to a model module of the trusted copy.
plant() {
  fresh
  cp "$work/honest.ndjson" "$export_file"
  printf '%s\n' '' "$@" >>"$pr/Pjs/Model/Json.lean"
}

# override ATTRIBUTE: a macro puts ATTRIBUTE on a model definition.
override() {
  plant 'def Pjs.Model.planted : Nat := 0' \
    'def Pjs.Model.plantedImpl : Nat := 1' \
    "macro \"plant_override\" : command => \`(attribute [$1] Pjs.Model.planted)" \
    'plant_override'
}

verify_args=(--allow-unapproved)
override 'implemented_by Pjs.Model.plantedImpl'
rejects "Pjs.Model.planted uses implemented_by without an exception"
override 'extern "lean_nat_succ"'
rejects "Pjs.Model.planted uses extern without an exception"
override 'implemented_by Pjs.Model.plantedImpl'
sed 's/implemented_by: \[\]/implemented_by: [Pjs.Model.planted]/' "$formal/trace.yaml" >"$pr/trace.yaml"
accepts "a generated override that trace.yaml excepts"
# The names of the compiler's own ctorIdx override excuse neither another definition nor another
# implementation, and nothing whose parent is no inductive.
# ctor_idx TYPE DEFINITION IMPLEMENTATION PARENT...: plants such a pair under TYPE after PARENT.
ctor_idx() {
  local type=$1 definition=$2 implementation=$3
  shift 3
  plant "$@" \
    "def $type.ctorIdx (x : $type) : Nat := $definition" \
    "unsafe def $type.ctorIdx._impl (x : $type) : Nat := $implementation" \
    'macro "plant_override" : command =>' \
    "  \`(attribute [implemented_by $type.ctorIdx._impl] $type.ctorIdx)" \
    'plant_override'
}
inductive_lines=('set_option genCtorIdx false in' 'inductive Pjs.Model.Planted | one | two')
ctor_idx Pjs.Model.Planted 'Pjs.Model.Planted.casesOn x (nat_lit 0) (nat_lit 1)' '1' "${inductive_lines[@]}"
rejects "Pjs.Model.Planted.ctorIdx uses implemented_by without an exception"
ctor_idx Pjs.Model.Planted 'nat_lit 0' 'getObjTagNat x' "${inductive_lines[@]}"
rejects "Pjs.Model.Planted.ctorIdx uses implemented_by without an exception"
ctor_idx Pjs.Model.Planted 'nat_lit 0' 'getObjTagNat x' 'def Pjs.Model.Planted : Type := Nat'
rejects "Pjs.Model.Planted.ctorIdx uses implemented_by without an exception"
# The compiler adds its override to every inductive but those with exactly one constructor.
plant 'inductive Pjs.Model.Planted'
accepts "an inductive without constructors"
# A generated axiom swaps what the oracle runs through csimp, and no traced theorem reaches it.
plant 'def Pjs.Model.planted : Nat := 0' \
  'def Pjs.Model.plantedImpl : Nat := 1' \
  'macro "plant_axiom " n:ident : command => `(axiom $n : @Pjs.Model.planted = @Pjs.Model.plantedImpl)' \
  'plant_axiom Pjs.Model.plantedEq' \
  'macro "plant_csimp " n:ident : command => `(attribute [csimp] $n)' \
  'plant_csimp Pjs.Model.plantedEq'
rejects "Pjs.Model.plantedEq depends on Pjs.Model.plantedEq"

# import_into_model MODULE...: imports at the top of the planted model module.
import_into_model() {
  { printf 'import %s\n' "$@" && cat "$pr/Pjs/Model/Json.lean"; } >"$work/Json.lean"
  mv "$work/Json.lean" "$pr/Pjs/Model/Json.lean"
}

values=('def Pjs.Model.planted : Nat := 0' 'def Pjs.Model.plantedImpl : Nat := 1')
rule='@Pjs.Model.planted = @Pjs.Model.plantedImpl'
# A theorem added without the kernel has no axiom: only the replay of the model sees it (#1065).
# The option is spelled so that the textual scan misses it.
plant "${values[@]}" \
  'open Lean in' \
  'run_cmd Elab.Command.liftCoreM do' \
  '  withOptions (·.setBool (`debug ++ `skipKernelTC) true) do' \
  '    addDecl <| .thmDecl' \
  '      { name := `Pjs.Model.plantedEq, levelParams := [], value := .const ``True.intro []' \
  '        type := mkApp3 (.const ``Eq [1]) (.const ``Nat [])' \
  '          (.const `Pjs.Model.planted []) (.const `Pjs.Model.plantedImpl []) }' \
  'attribute [csimp] Pjs.Model.plantedEq'
import_into_model Lean.Elab.Command
rejects "kernel replay of the trusted modules failed"
# The replay skips unsafe constants, so csimp on one needs no option at all.
plant "${values[@]}" \
  "unsafe def Pjs.Model.plantedEq : $rule := Pjs.Model.plantedEq" \
  'attribute [csimp] Pjs.Model.plantedEq'
rejects "Pjs.Model.plantedEq is a csimp rule without a kernel checked theorem"
# A local rule is not stored in the .olean, so only the declaration that it names is left to see.
plant "${values[@]}" \
  "unsafe def Pjs.Model.plantedEq : $rule := Pjs.Model.plantedEq" \
  'attribute [local csimp] Pjs.Model.plantedEq'
rejects "Pjs.Model.plantedEq is an unchecked replacement"
# A rule added without the attribute may name a theorem that states something else.
plant "${values[@]}" \
  'open Lean in' \
  'run_cmd Elab.Command.liftCoreM do' \
  '  Compiler.CSimp.ext.add' \
  '    { fromDeclName := `Pjs.Model.planted, toDeclName := `Pjs.Model.plantedImpl, thmName := ``Nat.add_comm } .global'
import_into_model Lean.Compiler.CSimpAttr Lean.Elab.Command
rejects "Nat.add_comm is a csimp rule without a kernel checked theorem"
plant 'def Pjs.Model.planted : Nat := 0' 'def Pjs.Model.plantedImpl : Nat := 0' \
  "theorem Pjs.Model.plantedEq : $rule := rfl" \
  'attribute [csimp] Pjs.Model.plantedEq'
accepts "a csimp rule that a theorem proves"
verify_args=()

echo "test-gate: passed"
