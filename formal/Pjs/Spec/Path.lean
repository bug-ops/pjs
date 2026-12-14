import Pjs.Model

/-!
# Path statements (FR-042-014)

One `Prop` per requirement clause, stated over the model, plus a witness for every premise.
Proofs live in `Pjs.Proofs.Path`: this file is hashed and approved, proofs are not.
-/

namespace Pjs.Spec
open Pjs.Model

/-- FR-042-014: "a path [is] well-indexed when every `Index` segment is at most `idxMax`". -/
def WellIndexed (idxMax : Nat) (p : Path) : Prop :=
  ∀ n, Segment.index n ∈ p → n ≤ idxMax

/-- FR-042-014: "WHEN a well-indexed path is rendered and the text is parsed THE SYSTEM SHALL
return the same path." -/
def renderParse : Prop :=
  ∀ (idxMax : Nat) (p : Path), WellIndexed idxMax p → parse idxMax (render p) = .ok p

/-- FR-042-014: "WHEN a text is accepted by the parser THE SYSTEM SHALL render the result
byte-for-byte as that text, and the result SHALL be well-indexed." -/
def parseRender : Prop :=
  ∀ (idxMax : Nat) (text : String) (p : Path),
    parse idxMax text = .ok p → render p = text ∧ WellIndexed idxMax p

/-- A well-indexed path with a plain key, a quoted key and an index at the bound. -/
theorem renderParse_witness :
    ∃ (idxMax : Nat) (p : Path), WellIndexed idxMax p ∧ p = [.key "a", .key ".", .index 7] :=
  ⟨7, _, by intro n h; simp at h; omega, rfl⟩

/-- A text that the parser accepts, with a non-root result. -/
theorem parseRender_witness :
    ∃ (idxMax : Nat) (text : String) (p : Path), parse idxMax text = .ok p ∧ p = [.index 7] :=
  ⟨7, "$[7]", _, by
    simp [parse, parseSegments, parseSegment, parseIndex, decimalValue, Except.map], rfl⟩

end Pjs.Spec
