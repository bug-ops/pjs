import Pjs.Model

/-!
# Order and chunking statements (FR-044-027)

The path order is defined here, in the requirement's words; the model has no comparison of its
own. Proofs live in `Pjs.Proofs.Order`.
-/

namespace Pjs.Spec
open Pjs.Model

/-- FR-044-027: "`Index < Key`, indices numerically, keys by their UTF-8 bytes". -/
def SegmentBefore : Segment → Segment → Prop
  | .index a, .index b => a < b
  | .index _, .key _ => True
  | .key _, .index _ => False
  | .key a, .key b => a.toUTF8 < b.toUTF8

/-- FR-044-027: "paths compare lexicographically and a proper prefix sorts first". -/
def PathBefore (p q : Path) : Prop :=
  (∃ s, s ≠ [] ∧ q = p ++ s)
    ∨ ∃ c a b p' q', p = c ++ a :: p' ∧ q = c ++ b :: q' ∧ SegmentBefore a b

/-- FR-044-027: "by priority descending, then by path ascending", strictly. -/
def PatchBefore (a b : Patch) : Prop :=
  b.priority < a.priority ∨ (a.priority = b.priority ∧ PathBefore a.path b.path)

/-- FR-044-027: "Path segments are totally ordered". -/
def segmentOrderTotal : Prop :=
  (∀ a, ¬ SegmentBefore a a)
    ∧ (∀ a b c, SegmentBefore a b → SegmentBefore b c → SegmentBefore a c)
    ∧ ∀ a b, SegmentBefore a b ∨ a = b ∨ SegmentBefore b a

/-- FR-044-027: "paths compare lexicographically and a proper prefix sorts first", so paths are
totally ordered too. -/
def pathOrderTotal : Prop :=
  (∀ p, ¬ PathBefore p p)
    ∧ (∀ p q r, PathBefore p q → PathBefore q r → PathBefore p r)
    ∧ ∀ p q, PathBefore p q ∨ p = q ∨ PathBefore q p

/-- FR-044-027: "WHEN a patch plan is produced THE SYSTEM SHALL order the patches strictly by
priority descending, then by path ascending." -/
def patchOrder : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    (plan prio thr maxDepth d).patches.Pairwise PatchBefore

/-- FR-044-027: "WHEN patches are chunked into at most `m >= 1` frames THE SYSTEM SHALL guarantee
that the concatenation of the chunks equals the patches, there are at most `m` chunks, every chunk
is non-empty". -/
def chunkPartition : Prop :=
  ∀ (m : Nat) (patches : List Patch), 1 ≤ m →
    (chunked m patches).flatMap Prod.snd = patches
      ∧ (chunked m patches).length ≤ m
      ∧ ∀ c ∈ chunked m patches, c.2 ≠ []

/-- FR-044-027: "and, for input ordered as above, chunk priorities are non-increasing." -/
def chunkPriorities : Prop :=
  ∀ (m : Nat) (patches : List Patch), 1 ≤ m → patches.Pairwise PatchBefore →
    ((chunked m patches).map Prod.fst).Pairwise (fun earlier later => later ≤ earlier)

/-- Three ordered patches, more than the two frames they are chunked into. -/
theorem chunk_witness :
    ∃ (m : Nat) (patches : List Patch),
      1 ≤ m ∧ patches.Pairwise PatchBefore ∧ m < patches.length :=
  ⟨2, [⟨[.index 0], .null, 90⟩, ⟨[.index 1], .null, 90⟩, ⟨[], .null, 10⟩], by decide, by
    refine .cons ?_ (.cons ?_ (.cons (by simp) .nil))
    · intro b hb
      simp at hb
      rcases hb with rfl | rfl
      · exact .inr ⟨rfl, .inr ⟨[], .index 0, .index 1, [], [], rfl, rfl, Nat.zero_lt_one⟩⟩
      · exact .inl (by decide)
    · intro b hb
      simp at hb
      subst hb
      exact .inl (by decide), by decide⟩

/-- The premises of transitivity hold: an index, then a later index, then a key. -/
theorem order_witness :
    ∃ a b c : Segment, SegmentBefore a b ∧ SegmentBefore b c
      ∧ PathBefore [a] [b] ∧ PathBefore [b] [c] :=
  ⟨.index 0, .index 1, .key "a", Nat.zero_lt_one, trivial,
    .inr ⟨[], _, _, [], [], rfl, rfl, Nat.zero_lt_one⟩,
    .inr ⟨[], _, _, [], [], rfl, rfl, trivial⟩⟩

end Pjs.Spec
