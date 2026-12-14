import Pjs.Model.Json
import Pjs.Model.Order

/-!
# Skeleton and patch plan (FR-044-026)

The default priority heuristic is not modelled: priorities are a parameter.
-/

namespace Pjs.Model

/-- The skeleton's stand-in for a member value that is not an object. -/
def placeholder : Value → Value
  | .number token => .number (if isFloatToken token then "0.0" else "0")
  | .bool _ => .bool false
  | .array _ => .array []
  | _ => .null

mutual

/-- The object shape of a value down to `depth` object levels. -/
def skeleton : Nat → Value → Value
  | 0, _ => .null
  | depth + 1, .object members => .object (skeletonMembers depth members)
  | _, .array _ => .array []
  | _, _ => .null

def skeletonMembers (depth : Nat) : List (String × Value) → List (String × Value)
  | [] => []
  | (k, .object ms) :: rest => (k, skeleton depth (.object ms)) :: skeletonMembers depth rest
  | (k, v) :: rest => (k, placeholder v) :: skeletonMembers depth rest

end

mutual

/-- The values delivered whole, with their paths, in path order: everything that is not a
non-empty object, or is at the depth limit. -/
def frontier : Nat → Value → List (Path × Value)
  | depth + 1, .object (m :: ms) => frontierMembers depth (m :: ms)
  | _, v => [([], v)]

def frontierMembers (depth : Nat) : List (String × Value) → List (Path × Value)
  | [] => []
  | (k, v) :: rest =>
    (frontier depth v).map (fun (p, x) => (.key k :: p, x)) ++ frontierMembers depth rest

end

/-- What follows key `k` at the head of a path. -/
def under (k : String) : Path → Option Path
  | .key k' :: rest => if k' = k then some rest else none
  | _ => none

mutual

/-- The part of a skeleton that leads to one of the paths. -/
def prune (paths : List Path) : Value → Value
  | .object members =>
    if paths.contains [] then .object members else .object (pruneMembers paths members)
  | v => if paths.contains [] then v else .null

def pruneMembers (paths : List Path) : List (String × Value) → List (String × Value)
  | [] => []
  | (k, v) :: rest =>
    let below := paths.filterMap (under k)
    if below.isEmpty then pruneMembers paths rest
    else (k, prune below v) :: pruneMembers paths rest

end

/-- One `Set` patch of a plan. -/
structure Patch where
  path : Path
  value : Value
  priority : Priority
  deriving Inhabited, Repr

structure Plan where
  skeleton : Value
  patches : List Patch
  withheld : Bool
  deriving Inhabited, Repr

/-- The deepest traversal, whatever `maxDepth` asks for. -/
def depthCap : Nat := 64

/-- The plan of a document for the priorities `prio` and the threshold `thr`. -/
def plan (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (doc : Value) : Plan :=
  let depth := min maxDepth depthCap
  let nodes := (frontier depth doc).map fun (p, v) => Patch.mk p v (prio p)
  let patches := byPriority (·.priority) (nodes.filter fun n => decide (thr ≤ n.priority))
  let withheld := nodes.any fun n => decide (n.priority < thr)
  let full := skeleton depth doc
  { skeleton := if withheld then prune (patches.map (·.path)) full else full
    patches
    withheld }

/-- Priority of the skeleton and completion frames. -/
def critical : Priority := 100

/-- Patches in at most `m` chunks, each ranked by its highest patch. -/
def chunked (m : Nat) (patches : List Patch) : List (Priority × List Patch) :=
  (chunk m patches).map fun c => (c.foldl (fun acc n => max acc n.priority) 0, c)

inductive Frame where
  | skeleton (priority : Priority) (data : Value)
  | patch (priority : Priority) (patches : List Patch)
  | complete (priority : Priority)
  deriving Inhabited, Repr

/-- The frames of one stream: skeleton, at most `m` patch frames, completion. -/
def frames (prio : Path → Priority) (thr : Priority) (m : Nat) (doc : Value) : List Frame :=
  let p := plan prio thr depthCap doc
  .skeleton critical p.skeleton
    :: (chunked m p.patches).map (fun (rank, patches) => .patch rank patches)
    ++ [.complete critical]

end Pjs.Model
