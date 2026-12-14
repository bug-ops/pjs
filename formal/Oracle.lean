import Lean.Data.Json
import Pjs.Model

open Lean Pjs.Model

/-!
JSON Lines server over the model. A request is `{"op": ..., "input": ...}`; the reply is
`{"ok": result}`, or `{"error": message}` when the request itself is malformed.
A path is an array of segments: a string is a key, a non-negative integer is an index.
A value is tagged: `["null"]`, `["bool",b]`, `["num",token]`, `["str",s]`, `["arr",[v..]]`,
`["obj",[[k,v]..]]` with strictly ascending keys.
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

def tagged (tag : String) (payload : List Json) : Json :=
  Json.arr (Json.str tag :: payload).toArray

mutual

def valueToJson : Value → Json
  | .null => tagged "null" []
  | .bool b => tagged "bool" [Json.bool b]
  | .number token => tagged "num" [Json.str token]
  | .string s => tagged "str" [Json.str s]
  | .array items => tagged "arr" [Json.arr (itemsToJson items).toArray]
  | .object members => tagged "obj" [Json.arr (membersToJson members).toArray]

def itemsToJson : List Value → List Json
  | [] => []
  | v :: rest => valueToJson v :: itemsToJson rest

def membersToJson : List (String × Value) → List Json
  | [] => []
  | (k, v) :: rest => Json.arr #[Json.str k, valueToJson v] :: membersToJson rest

end

/-- Decodes a tagged value nested at most `fuel` levels. -/
def valueOfJson : Nat → Json → Except String Value
  | 0, _ => throw "value nested too deeply"
  | fuel + 1, json => do
    match (← json.getArr?).toList with
    | [.str "null"] => pure .null
    | [.str "bool", b] => .bool <$> b.getBool?
    | [.str "num", token] => .number <$> token.getStr?
    | [.str "str", s] => .string <$> s.getStr?
    | [.str "arr", items] =>
      .array <$> (← items.getArr?).toList.mapM (valueOfJson fuel)
    | [.str "obj", members] =>
      let members ← (← members.getArr?).toList.mapM fun member => do
        match (← member.getArr?).toList with
        | [k, v] => pure (← k.getStr?, ← valueOfJson fuel v)
        | _ => throw s!"not a member: {member.compress}"
      if strictlySorted (members.map Prod.fst) then pure (.object members)
      else throw "object keys are not strictly ascending"
    | _ => throw s!"not a tagged value: {json.compress}"

/-- Far above any generated document. -/
def valueFuel : Nat := 1000

def field (json : Json) (name : String) : Except String Json :=
  json.getObjVal? name

def valueField (json : Json) (name : String) : Except String Value := do
  valueOfJson valueFuel (← field json name)

def natField (json : Json) (name : String) : Except String Nat := do
  (← field json name).getNat?

def listField {α : Type} (json : Json) (name : String) (item : Json → Except String α) :
    Except String (List α) := do
  (← (← field json name).getArr?).toList.mapM item

def priorityOfJson (json : Json) : Except String Priority := do
  let n ← json.getNat?
  if 1 ≤ n ∧ n ≤ 255 then pure n else throw s!"priority outside 1..255: {n}"

def framesField (json : Json) : Except String Nat := do
  let m ← natField json "max_frames"
  if m = 0 then throw "max_frames must be at least 1" else pure m

/-- The priority table as a function; every frontier path down to `depth` must be listed. -/
def priorities (json : Json) (depth : Nat) (doc : Value) : Except String (Path → Priority) := do
  let table ← listField json "table" fun entry => do
    match (← entry.getArr?).toList with
    | [p, rank] => pure (← pathOfJson p, ← priorityOfJson rank)
    | _ => throw s!"not a table entry: {entry.compress}"
  for (p, _) in frontier (min depth depthCap) doc do
    if (table.lookup p).isNone then
      throw s!"no priority for path {(pathToJson p).compress}"
  pure fun p => (table.lookup p).getD 0

def planOf (input : Json) : Except String Plan := do
  let doc ← valueField input "data"
  let depth ← natField input "max_depth"
  let thr ← priorityOfJson (← field input "threshold")
  pure (plan (← priorities input depth doc) thr depth doc)

def errorJson (kind : String) (payload : List (String × Json) := []) : Json :=
  Json.mkObj (("err", Json.str kind) :: payload)

def patchError : PatchError → Json
  | .keyNotFound key => errorJson "key_not_found" [("key", Json.str key)]
  | .indexOutOfBounds i len => errorJson "index_out_of_bounds" [("index", toJson i), ("len", toJson len)]
  | .expectedObject => errorJson "expected_object"
  | .expectedArray => errorJson "expected_array"

def pairToJson (n : Patch) : Json :=
  Json.arr #[pathToJson n.path, valueToJson n.value]

def patchToJson (n : Patch) : Json :=
  Json.arr #[pathToJson n.path, valueToJson n.value, toJson n.priority]

def patchOfJson (json : Json) : Except String Patch := do
  match (← json.getArr?).toList with
  | [p, v, rank] =>
    pure ⟨← pathOfJson p, ← valueOfJson valueFuel v, ← priorityOfJson rank⟩
  | _ => throw s!"not a patch: {json.compress}"

def chunkToJson (c : Priority × List Patch) : List Json :=
  [toJson c.1, Json.arr (c.2.map pairToJson).toArray]

def frameToJson : Frame → Json
  | .skeleton rank data => Json.arr #["skeleton", toJson rank, valueToJson data]
  | .patch rank patches => Json.arr (#[Json.str "patch"] ++ (chunkToJson (rank, patches)).toArray)
  | .complete rank => Json.arr #["complete", toJson rank]

def reconstruct (input : Json) : Except String Json := do
  let p ← planOf input
  let order ← listField input "order" Json.getNat?
  if ¬ order.Nodup then throw "order repeats an index"
  let patches ← order.mapM fun i =>
    match p.patches[i]? with
    | some n => pure (n.path, n.value)
    | none => throw s!"order index out of range: {i}"
  match trajectory p.skeleton patches with
  | .ok states => pure (Json.mkObj [("states", Json.arr (states.map valueToJson).toArray)])
  | .error e => pure (patchError e)

/-- Runs one model operation on its JSON input. Every op the trace lists is a case here. -/
def handle : String → Json → Except String Json
  | "ping", _ => pure (Json.str "pong")
  | "path_render", input => do pure (Json.str (render (← pathOfJson input)))
  | "path_parse", input => do
    match parse idxMax (← input.getStr?) with
    | .ok p => pure (pathToJson p)
    | .error .invalidPath => pure (errorJson "invalid_path")
  | "apply_set", input => do
    let state ← valueField input "state"
    let path ← pathOfJson (← field input "path")
    match set state path (← valueField input "value") with
    | .ok next => pure (valueToJson next)
    | .error e => pure (patchError e)
  | "skeleton", input => do
    pure (valueToJson (skeleton (← natField input "max_depth") (← valueField input "data")))
  | "plan", input => do
    let p ← planOf input
    pure (Json.mkObj [("skeleton", valueToJson p.skeleton),
      ("patches", Json.arr (p.patches.map patchToJson).toArray),
      ("withheld", Json.bool p.withheld)])
  | "reconstruct", input => reconstruct input
  | "chunk", input => do
    let patches ← listField input "patches" patchOfJson
    let chunks := chunked (← framesField input) patches
    pure (Json.arr (chunks.map fun c => Json.arr (chunkToJson c).toArray).toArray)
  | "frames", input => do
    let doc ← valueField input "data"
    let thr ← priorityOfJson (← field input "threshold")
    let m ← framesField input
    let prio ← priorities input depthCap doc
    pure (Json.arr ((frames prio thr m doc).map frameToJson).toArray)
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
