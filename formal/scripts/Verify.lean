/-
The trusted half of the L2 gate and of the L3 axiom check. It imports only modules built from a
source tree that holds no proofs, and receives the proofs as an NDJSON export: text, parsed by safe
Lean code, whose constants are replayed in the kernel on top of the trusted ones. The trusted ones
are replayed too: code in their modules can add a declaration that the kernel has not seen. A name
that a trusted module declares is never taken from the export.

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
  overrides ROOT reject implemented_by and extern on every declaration of the trusted modules
                 under ROOT: the compiled oracle would not run what the proofs are about; and
                 check the axioms of these declarations, since csimp on an axiom does the same. The
                 replay skips unsafe and partial constants, so also reject such a declaration that
                 states `@f = @g`, and a stored csimp rule that no safe theorem states
  allow-override NAME   except this declaration
Prints `{"name": …, "axioms": […]}` for each theorem and witness. Exit codes: 0 passed, 1 failed.
-/
import LeanExport.Parse
import Lean.Compiler.CSimpAttr
import Lean.Compiler.ExternAttr
import Lean.Compiler.ImplementedByAttr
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
  overrides : Array Name := #[]
  allowedOverrides : NameSet := {}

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
  | ["overrides", p] => return { r with overrides := r.overrides.push p.toName }
  | ["allow-override", n] =>
    return { r with allowedOverrides := r.allowedOverrides.insert n.toName }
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

/-- The modules of `base` that were built from the trusted tree. -/
def ownModules (base : Environment) (r : Request) : IO NameSet := do
  let mut own : NameSet := {}
  for module in base.header.moduleNames do
    if ← r.own.anyM (modToFilePath · module "olean" |>.pathExists) then
      own := own.insert module
  return own

/-- The kernel environment of the trusted modules, checked here instead of taken from their `.olean`
files. The dependencies are loaded as built; the constants of the trusted modules are replayed on top
of them. The replay skips unsafe and partial constants, which no safe one can use. -/
def replayTrusted (base : Environment) (r : Request) : IO Kernel.Environment := do
  let own ← ownModules base r
  -- A module that is not recognised here would be trusted as built.
  for module in r.imports do
    unless own.contains module do throw <| .userError s!"{module} is not in the trusted build"
  let mut dependencies : NameSet := {}
  let mut constants : Std.HashMap Name ConstantInfo := {}
  for module in base.header.moduleNames, data in base.header.moduleData do
    unless own.contains module do continue
    for dependency in data.imports do
      unless own.contains dependency.module do
        dependencies := dependencies.insert dependency.module
    for name in data.constNames do
      if let some info := base.toKernelEnv.find? name then constants := constants.insert name info
  let env ← importModules (dependencies.toArray.map ({ module := · })) {}
  try env.toKernelEnv.replay constants
  catch e => throw <| .userError s!"kernel replay of the trusted modules failed: {e}"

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

def declarationsUnder (base : Environment) (roots : Array Name) : Array Name := Id.run do
  let mut declarations := #[]
  for module in base.header.moduleNames, data in base.header.moduleData do
    if roots.contains module.getRoot then declarations := declarations ++ data.constNames
  return declarations

def requireKernelAxioms (env : Kernel.Environment) (declarations : Array Name) : IO Unit := do
  -- One shared walk visits each constant once; only a violation is traced to its declaration.
  if (← axiomsOf env declarations).all kernelAxioms.contains then return
  for decl in declarations do
    for ax in ← axiomsOf env #[decl] do
      unless kernelAxioms.contains ax do
        throw <| .userError s!"{privateToUserName decl} depends on {ax}"

/-- For the constants of the export this is best effort: the build job chose what to export, and
replay (so the scan) skips unsafe and partial ones. The trusted declarations are walked as built,
which includes those. -/
def scan (base : Environment) (env : Kernel.Environment) (added : List Name) (r : Request) :
    IO Unit := do
  if r.scan.isEmpty then return
  requireKernelAxioms env (added.toArray.filter (env.find? · |>.isSome))
  requireKernelAxioms base.toKernelEnv (declarationsUnder base r.scan)

/-- The one override the compiler adds by itself: `T.ctorIdx` of an inductive `T` reads the tag of
the object, unless `T` has exactly one constructor. Definition and implementation are both compared,
so that the names alone are no pass. -/
def isCtorIdxImpl (env : Environment) (name impl : Name) : Bool := Id.run do
  let .str type "ctorIdx" := name | return false
  let some (.inductInfo ind) := env.find? type | return false
  let some definition := env.find? name >>= (·.value?) | return false
  let some body := env.find? impl >>= (·.value?) | return false
  let definition := definition.getLambdaBody
  let body := body.getLambdaBody
  let args := definition.getAppArgs
  let major := ind.numParams + 1 + ind.numIndices
  -- `T.casesOn … x alt₀ …` with alternative `i` returning `i`, implemented by `getObjTagNat x`.
  return impl == .str name "_impl" && ind.numCtors != 1
    && definition.getAppFn.isConstOf (mkCasesOnName type)
    && args.size == major + 1 + ind.numCtors && args[major]? == some (.bvar 0)
    && (args.extract (major + 1) args.size).zipIdx.all (fun (alt, i) => alt.getLambdaBody == mkRawNatLit i)
    && body.getAppFn.isConstOf ``getObjTagNat && body.getAppNumArgs == 2 && body.appArg! == .bvar 0

/-- The attribute that makes compiled code run something else than the definition of `name`.
Read from the environment, so it also finds one that a macro or an elaborator attached. -/
def overrideOf (env : Environment) (name : Name) : Option String :=
  if (getExternAttrData? env name).isSome then some "extern"
  else match Compiler.getImplementedBy? env name with
    | some impl => if isCtorIdxImpl env name impl then none else some "implemented_by"
    | none => none

/-- Whether a kernel checked proof can stand behind a `csimp` rule: its theorem is neither unsafe
nor partial and states the replacement that the rule makes. -/
def isProvenCSimp (env : Kernel.Environment) (rule : Compiler.CSimp.Entry) : Bool :=
  match env.find? rule.thmName with
  | none => false
  | some info => match info.type.eq? with
    | some (_, .const source us, .const target vs) => !info.isUnsafe && !info.isPartial
      && source == rule.fromDeclName && target == rule.toDeclName && us == vs
    | _ => false

/-- Reads the rules from the modules under `roots`: code can add one without the attribute, which
is what would have compared the rule with the type of its theorem. -/
def checkCSimp (base : Environment) (roots : Array Name) : IO Unit := do
  for h : idx in [:base.header.moduleNames.size] do
    unless roots.contains base.header.moduleNames[idx].getRoot do continue
    for entry in Compiler.CSimp.ext.ext.getModuleEntries base idx do
      let rule := match entry with
        | .global rule => rule
        | .scoped _ rule => rule
      unless isProvenCSimp base.toKernelEnv rule do
        throw <| .userError
          s!"{privateToUserName rule.thmName} is a csimp rule without a kernel checked theorem"

/-- Whether `info` states `@f = @g`, which `csimp` accepts, and the replay does not check it. A
`local csimp` rule is not stored, so such a declaration is rejected whether a rule names it or not. -/
def isUncheckedReplacement (info : ConstantInfo) : Bool :=
  (info.isUnsafe || info.isPartial) && match info.type.eq? with
    | some (_, .const .., .const ..) => true
    | _ => false

def checkOverrides (base : Environment) (r : Request) : IO Unit := do
  let declarations := declarationsUnder base r.overrides
  for name in declarations do
    let some attr := overrideOf base name | continue
    let user := privateToUserName name
    unless r.allowedOverrides.contains user do
      throw <| .userError s!"{user} uses {attr} without an exception in trace.yaml"
  checkCSimp base r.overrides
  for name in declarations do
    if (base.toKernelEnv.find? name).any isUncheckedReplacement then
      throw <| .userError s!"{privateToUserName name} is an unchecked replacement: unsafe or partial"
  -- No traced theorem need reach an axiom that csimp swaps into the compiled oracle (#1059).
  requireKernelAxioms base.toKernelEnv declarations

def main (args : List String) : IO Unit := do
  let [file] := args | throw <| .userError "usage: lean --run Verify.lean REQUEST"
  let r ← (← IO.FS.lines file).foldlM Request.add {}
  let base ← loadTrusted r
  checkOverrides base r
  let checked ← replayTrusted base r
  let exported ← readExport r.exportFile
  let added := exported.constMap.toList.filter fun (name, _) => (base.find? name).isNone
  let env ← try checked.replay (.ofList added)
    catch e => throw <| .userError s!"kernel replay of the export failed: {e}"
  for (prop, theoremName) in r.statements do
    checkStatement base env exported r prop theoremName
  for w in r.witnesses do
    let .thmInfo _ ← trusted base r w | throw <| .userError s!"{w} is not a theorem"
  scan base env (added.map (·.1)) r
  for name in r.statements.map (·.2) ++ r.witnesses do
    let axioms := (← axiomsOf env #[name]).map (toJson ·.toString)
    IO.println (Json.mkObj [("name", toJson name.toString), ("axioms", .arr axioms)]).compress
