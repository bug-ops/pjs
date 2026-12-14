import Generated.Funs
import Pjs.Model

/-!
# L3 statement of FR-046-004: the extracted `json_tree::set` refines the model `Set`

`setRefines` relates the code extracted into `Generated/` to `Pjs.Model.set`. It holds relative to
the trusted models in `External/` and to the Charon and Aeneas translation.
-/

open Aeneas Aeneas.Std
open pjson_rs
open pjson_rs_domain.value_objects.json_path (PathSegment)

namespace Pjs.Extracted

/-- The model segment of an extracted `PathSegment`. -/
def absSeg : PathSegment → Pjs.Model.Segment
  | .Key k => .key k
  | .Index i => .index i.val

/-- The model error of an extracted `PatchError`; `ExpectedString` and `PathTooDeep` are not `Set`
errors and have none. -/
def absErr : error.PatchError → Option Pjs.Model.PatchError
  | .KeyNotFound k => some (.keyNotFound k)
  | .IndexOutOfBounds i n => some (.indexOutOfBounds i.val n.val)
  | .ExpectedObject => some .expectedObject
  | .ExpectedArray => some .expectedArray
  | .ExpectedString => none
  | .PathTooDeep _ _ => none

/-- A `serde_json::Value` and a model value denote the same JSON document. -/
inductive Rel : serde_json.value.Value → Pjs.Model.Value → Prop
  | null : Rel .Null .null
  | bool (b : Bool) : Rel (.Bool b) (.bool b)
  | number (n : serde_json.number.Number) : Rel (.Number n) (.number n.token)
  | string (s : String) : Rel (.String s) (.string s)
  | array (xs : alloc.vec.Vec serde_json.value.Value) (ys : List Pjs.Model.Value) :
      List.Forall₂ Rel xs.val ys → Rel (.Array xs) (.array ys)
  | object (m : serde_json.map.Map String serde_json.value.Value)
      (ys : List (String × Pjs.Model.Value)) :
      m.entries.map Prod.fst = ys.map Prod.fst →
      List.Forall₂ Rel (m.entries.map Prod.snd) (ys.map Prod.snd) → Rel (.Object m) (.object ys)

/-- On every input related to a well-formed model state the extracted code terminates without
panic; `Ok` gives a state related to the model's result, `Err` is a `Set` error equal to the
model's and leaves the state unchanged. -/
def setRefines : Prop :=
  ∀ (s v : serde_json.value.Value) (ms mv : Pjs.Model.Value) (path : Slice PathSegment),
    ms.wf = true → mv.wf = true → Rel s ms → Rel v mv →
    json_tree.set s path v ⦃ r s' =>
      match r with
      | .Ok () => ∃ m', Pjs.Model.set ms (path.val.map absSeg) mv = .ok m' ∧ Rel s' m'
      | .Err e => ∃ me, absErr e = some me ∧
          Pjs.Model.set ms (path.val.map absSeg) mv = .error me ∧ s' = s ⦄

end Pjs.Extracted
