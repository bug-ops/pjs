import Lean.Data.Json
import Pjs.Model

open Lean Pjs.Model

/-!
JSON Lines server over the model. A request is `{"op": ..., "input": ...}`; the reply is
`{"ok": result}`, or `{"error": message}` when the request itself is malformed.
A path is an array of segments: a string is a key, a non-negative integer is an index.
-/

/-- The largest index of a 64-bit target. -/
def idxMax : Nat := 2 ^ 64 - 1

def segmentOfJson : Json → Except String Segment
  | .str name => pure (.key name)
  | json => do
    let n ← json.getNat?
    if n ≤ idxMax then pure (.index n) else throw s!"index above idxMax: {n}"

def pathOfJson (json : Json) : Except String Path := do
  (← json.getArr?).toList.mapM segmentOfJson

def segmentToJson : Segment → Json
  | .key name => Json.str name
  | .index n => toJson n

def pathToJson (p : Path) : Json :=
  Json.arr (p.map segmentToJson).toArray

def errorKind : ParseError → String
  | .invalidPath => "invalid_path"

/-- Runs one model operation on its JSON input. Every op the trace lists is a case here. -/
def handle : String → Json → Except String Json
  | "ping", _ => pure (Json.str "pong")
  | "path_render", input => do pure (Json.str (render (← pathOfJson input)))
  | "path_parse", input => do
    match parse idxMax (← input.getStr?) with
    | .ok p => pure (pathToJson p)
    | .error e => pure (Json.mkObj [("err", Json.str (errorKind e))])
  | op, _ => throw s!"unknown op: {op}"

/-- Answers one request line. -/
def respond (line : String) : Json :=
  let result : Except String Json := do
    let req ← Json.parse line
    let op ← req.getObjValAs? String "op"
    handle op ((req.getObjVal? "input").toOption.getD Json.null)
  match result with
  | .ok out => Json.mkObj [("ok", out)]
  | .error err => Json.mkObj [("error", Json.str err)]

/-- Reads JSON Lines from stdin until EOF and writes one reply line per request. -/
partial def serve (stdin stdout : IO.FS.Stream) : IO Unit := do
  let line ← stdin.getLine
  if line.isEmpty then return
  stdout.putStrLn (respond line).compress
  stdout.flush
  serve stdin stdout

def main : IO Unit := do
  serve (← IO.getStdin) (← IO.getStdout)
