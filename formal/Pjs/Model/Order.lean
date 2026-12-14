import Pjs.Model.Path

/-!
# Patch order and chunking (FR-044-027)

Highest priority first, then ascending path: `Index < Key`, indices numerically, keys by UTF-8
bytes, a proper prefix first.
-/
namespace Pjs.Model

/-- A patch priority; larger is delivered earlier. -/
abbrev Priority := Nat

def Segment.lt : Segment → Segment → Bool
  | .index a, .index b => decide (a < b)
  | .index _, .key _ => true
  | .key _, .index _ => false
  | .key a, .key b => decide (a < b)

/-- Lexicographic order of paths. -/
def pathLt : Path → Path → Bool
  | _, [] => false
  | [], _ :: _ => true
  | a :: p, b :: q => a.lt b || (a == b && pathLt p q)

/-- Stable sort by priority, highest first; input already in path order stays so within a
priority. -/
def byPriority {α : Type} (priority : α → Priority) (items : List α) : List α :=
  items.mergeSort fun a b => decide (priority b ≤ priority a)

/-- Consecutive pieces of `size` items; the last may be shorter. -/
def pieces {α : Type} (size : Nat) (items : List α) : List (List α) :=
  if _h : items = [] ∨ size = 0 then []
  else items.take size :: pieces size (items.drop size)
termination_by items.length
decreasing_by
  have : items.length ≠ 0 := by simp_all
  simp only [List.length_drop]
  omega

/-- At most `m` chunks of equal size except the last; none for `m = 0`. -/
def chunk {α : Type} (m : Nat) (items : List α) : List (List α) :=
  if m = 0 then [] else pieces ((items.length + m - 1) / m) items

end Pjs.Model
