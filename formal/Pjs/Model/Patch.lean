import Pjs.Model.Json
import Pjs.Model.Path

/-! # `Set` application (FR-046-004) -/

namespace Pjs.Model

/-- Why a path does not resolve for `Set`. -/
inductive PatchError where
  | keyNotFound (key : String)
  | indexOutOfBounds (index len : Nat)
  | expectedObject
  | expectedArray
  deriving Inhabited, DecidableEq, Repr

/-- Inserts or overwrites a member, keeping the keys sorted. -/
def insertMember (key : String) (value : Value) : List (String × Value) → List (String × Value)
  | [] => [(key, value)]
  | (k, v) :: rest =>
    if key < k then (key, value) :: (k, v) :: rest
    else if key = k then (key, value) :: rest
    else (k, v) :: insertMember key value rest

/-- The state with the node at the path replaced; an object may gain its last key. -/
def set (state : Value) : Path → Value → Except PatchError Value
  | [], value => .ok value
  | [.key k], value =>
    match state with
    | .object members => .ok (.object (insertMember k value members))
    | _ => .error .expectedObject
  | .key k :: rest, value =>
    match state with
    | .object members =>
      match members.lookup k with
      | some child => (set child rest value).map (.object <| insertMember k · members)
      | none => .error (.keyNotFound k)
    | _ => .error .expectedObject
  | .index i :: rest, value =>
    match state with
    | .array items =>
      match items[i]? with
      | some child => (set child rest value).map (.array <| items.set i ·)
      | none => .error (.indexOutOfBounds i items.length)
    | _ => .error .expectedArray
termination_by path => path.length

/-- The states seen while applying the patches in the given order, the initial one first. -/
def trajectory (state : Value) : List (Path × Value) → Except PatchError (List Value)
  | [] => .ok [state]
  | (path, value) :: rest => do
    let next ← set state path value
    let states ← trajectory next rest
    pure (state :: states)

end Pjs.Model
