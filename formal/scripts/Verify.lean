/-
The trusted half of the L2 gate and of the L3 axiom check. It imports only modules built from a
source tree that holds no proofs, and receives the proofs as an NDJSON export: text, parsed by safe
Lean code, whose constants are replayed in the kernel on top of the trusted ones. A name that a
trusted module declares is never taken from the export.

The verdict is only as isolated as the process that runs this: it counts in a job that has never
built or elaborated a proof module. Run locally after the build, it contains nothing.

Usage: lean --run Verify.lean REQUEST, with LEAN_PATH unset. REQUEST holds one `key value` per line:
  own DIR        olean directory of the trusted build
  path LIST      `:`-separated olean directories of the dependencies
  import MODULE  trusted module to load
  export FILE    the export of the proofs
  specs PREFIX   where statements and witnesses must be declared
  statement PROP THEOREM   the type of THEOREM must be the constant PROP
  witness NAME
  scan ROOT      check the axioms of every declaration of the trusted modules under ROOT, and then
                 also of every constant of the export
  allow-sorry NAME         a scanned declaration named NAME or NAME.* may use sorryAx
Prints `{"name": …, "axioms": […]}` for each theorem and witness. Exit codes: 0 passed, 1 failed.
-/
import LeanExport.Parse
import Lean.Data.Json
import Lean.Environment
import Lean.Replay
import Lean.Util.FoldConsts
import Lean.Util.Path

open Lean

def kernelAxioms : List Name := [``propext, ``Classical.choice, ``Quot.sound]

def maxExportBytes : UInt64 := 512 * 1024 * 1024

structure Request where
  own : Array System.FilePath := #[]
  path : Array System.FilePath := #[]
  imports : Array Name := #[]
  exportFile : System.FilePath := ""
  specs : Name := .anonymous
  statements : Array (Name × Name) := #[]
  witnesses : Array Name := #[]
  scan : Array Name := #[]
  allowSorry : Array Name := #[]

def Request.add (r : Request) (line : String) : IO Request := do
  let fields := line.splitOn " "
  -- A file path is the whole rest of its line: it may hold spaces.
  let value := " ".intercalate fields.tail
  match fields with
  | [""] => return r
  | "own" :: _ => return { r with own := r.own.push value }
  | "path" :: _ => return { r with path := r.path ++ (System.SearchPath.parse value).toArray }
  | "export" :: _ => return { r with exportFile := value }
  | ["import", m] => return { r with imports := r.imports.push m.toName }
  | ["specs", p] => return { r with specs := p.toName }
  | ["statement", p, t] => return { r with statements := r.statements.push (p.toName, t.toName) }
  | ["witness", w] => return { r with witnesses := r.witnesses.push w.toName }
  | ["scan", p] => return { r with scan := r.scan.push p.toName }
  | ["allow-sorry", n] => return { r with allowSorry := r.allowSorry.push n.toName }
  | _ => throw <| .userError s!"malformed request line: {line}"

def loadTrusted (r : Request) : IO Environment := do
  let some sysroot := (← IO.appDir).parent | throw <| .userError "no toolchain directory"
  -- The toolchain comes first and own modules before dependencies, so that nothing shadows them.
  for dir in r.own do
    for root in ["Init", "Std", "Lean", "Lake"] do
      if (← (dir / root).pathExists) || (← (dir / s!"{root}.olean").pathExists) then
        throw <| .userError s!"{dir} shadows the toolchain module root {root}"
  searchPathRef.set ([sysroot / "lib" / "lean"] ++ r.own.toList ++ r.path.toList)
  importModules (r.imports.map ({ module := · })) {}

/-- Parses the export and rejects every input that the parser could silently read only in part. -/
def readExport (file : System.FilePath) : IO LeanExport.ExportedEnv := do
  let info ← file.symlinkMetadata
  unless info.type == .file do throw <| .userError "the export is not a regular file"
  unless info.byteSize ≤ maxExportBytes do throw <| .userError "the export exceeds 512 MiB"
  let some text := String.fromUTF8? (← IO.FS.readBinFile file)
    | throw <| .userError "the export is not valid UTF-8"
  unless text.endsWith "\n" do throw <| .userError "the export does not end with a newline"
  let handle ← IO.FS.Handle.mk file .read
  let exported ← LeanExport.parseStream (.ofHandle handle)
  unless (← handle.getLine).isEmpty do throw <| .userError "the export was not read to its end"
  return exported

/-- The axioms reachable from `roots` through the types and bodies of constants. -/
def axiomsOf (env : Kernel.Environment) (roots : Array Name) : IO (Array Name) := do
  let mut seen : NameSet := roots.foldl (·.insert ·) {}
  let mut todo := roots
  let mut axioms : NameSet := {}
  while h : todo.size > 0 do
    let name := todo[todo.size - 1]
    todo := todo.pop
    let some info := env.find? name | throw <| .userError s!"unknown constant {name}"
    if info matches .axiomInfo _ then axioms := axioms.insert name
    for used in info.getUsedConstantsAsSet do
      unless seen.contains used do
        seen := seen.insert used
        todo := todo.push used
  return axioms.toArray

/-- The trusted declaration of `name`, which must come from a module under `specs`. -/
def trusted (base : Environment) (r : Request) (name : Name) : IO ConstantInfo := do
  let some info := base.find? name | throw <| .userError s!"{name} is in no trusted module"
  let some module := base.getModuleIdxFor? name >>= (base.header.moduleNames[·.toNat]?)
    | throw <| .userError s!"{name} has no module"
  unless r.specs.isPrefixOf module do
    throw <| .userError s!"{name} is declared in {module}, expected under {r.specs}"
  return info

def checkStatement (base : Environment) (env : Kernel.Environment) (exported : LeanExport.ExportedEnv)
    (r : Request) (prop theoremName : Name) : IO Unit := do
  let .defnInfo statement ← trusted base r prop
    | throw <| .userError s!"{prop} is not a definition"
  if (base.find? theoremName).isSome then
    throw <| .userError s!"{theoremName} is declared in a trusted module"
  unless exported.constMap.contains theoremName do
    throw <| .userError s!"{theoremName} is not in the export"
  -- Read from the replayed environment: only that is what the kernel saw.
  let some (.thmInfo proof) := env.find? theoremName
    | throw <| .userError s!"{theoremName} is not a theorem"
  unless statement.levelParams.isEmpty && proof.levelParams.isEmpty && proof.type == .const prop [] do
    throw <| .userError s!"the type of {theoremName} is not {prop}"

/-- For the constants of the export this is best effort: the build job chose what to export, and
replay (so the scan) skips unsafe and partial ones. -/
def scan (base : Environment) (env : Kernel.Environment) (added : List Name) (r : Request) :
    IO Unit := do
  if r.scan.isEmpty then return
  let mut declarations := added.toArray.filter (env.find? · |>.isSome)
  for module in base.header.moduleNames, data in base.header.moduleData do
    if r.scan.contains module.getRoot then declarations := declarations ++ data.constNames
  let (excused, strict) := declarations.partition fun decl =>
    r.allowSorry.any (·.isPrefixOf (privateToUserName decl))
  for (group, allowed) in [(strict, kernelAxioms), (excused, ``sorryAx :: kernelAxioms)] do
    -- One shared walk visits each constant once; only a violation is traced to its declaration.
    if (← axiomsOf env group).all allowed.contains then continue
    for decl in group do
      for ax in ← axiomsOf env #[decl] do
        unless allowed.contains ax do
          throw <| .userError s!"{privateToUserName decl} depends on {ax}"

def main (args : List String) : IO Unit := do
  let [file] := args | throw <| .userError "usage: lean --run Verify.lean REQUEST"
  let r ← (← IO.FS.lines file).foldlM Request.add {}
  let base ← loadTrusted r
  let exported ← readExport r.exportFile
  let added := exported.constMap.toList.filter fun (name, _) => (base.find? name).isNone
  let env ← try base.toKernelEnv.replay (.ofList added)
    catch e => throw <| .userError s!"kernel replay of the export failed: {e}"
  for (prop, theoremName) in r.statements do
    checkStatement base env exported r prop theoremName
  for w in r.witnesses do
    let .thmInfo _ ← trusted base r w | throw <| .userError s!"{w} is not a theorem"
  scan base env (added.map (·.1)) r
  for name in r.statements.map (·.2) ++ r.witnesses do
    let axioms := (← axiomsOf env #[name]).map (toJson ·.toString)
    IO.println (Json.mkObj [("name", toJson name.toString), ("axioms", .arr axioms)]).compress
