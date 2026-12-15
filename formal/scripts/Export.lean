/-
Writes the NDJSON export that Verify.lean judges: every constant of the modules under PREFIX and
every NAME, closed under dependencies. It runs in the build job, so nothing it writes is trusted.

Usage: lake env lean --run Export.lean PREFIX MODULE... -- NAME...
-/
import LeanExport.Basic

open Lean

def main (args : List String) : IO Unit := do
  let (PREFIX :: modules, names) := args.span (· != "--")
    | throw <| .userError "usage: lean --run Export.lean PREFIX MODULE... -- NAME..."
  initSearchPath (← findSysroot)
  let env ← importModules (modules.toArray.map ({ module := ·.toName })) {}
  -- A name that does not exist is left out: Verify.lean reports it.
  let mut constants := (names.drop 1).toArray.map (·.toName) |>.filter env.contains
  for module in env.header.moduleNames, data in env.header.moduleData do
    if PREFIX.toName.isPrefixOf module then constants := constants ++ data.constNames
  LeanExport.dumpEnv env (some constants.toList)
