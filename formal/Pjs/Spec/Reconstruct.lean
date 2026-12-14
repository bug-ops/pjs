import Pjs.Spec.Plan

/-!
# Reconstruction statements (FR-082-002)

"Applying" is `Set` of FR-046-004, one patch after another. Proofs live in
`Pjs.Proofs.Reconstruct`.
-/

namespace Pjs.Spec
open Pjs.Model

/-- The state after applying the patches in order, or the first `Set` error. -/
def applyAll (state : Value) (patches : List Patch) : Except PatchError Value :=
  patches.foldlM (fun s n => set s n.path n.value) state

/-- `qs` is a sub-permutation of `patches`: any subset, in any order. -/
def SubPerm (qs patches : List Patch) : Prop :=
  ∃ reordered, reordered.Perm patches ∧ qs.Sublist reordered

/-- FR-082-002: the value of an undelivered root, "`{}` when `d` is an object and `md > 0`, and
`null` otherwise". -/
def undeliveredRoot (md : Nat) (d : Value) : Value :=
  match d, md with
  | .object _, _ + 1 => .object []
  | _, _ => .null

/-- FR-082-002 full: "if nothing was withheld, applying all patches to `skel` yields `d`". -/
def reconstructFull : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    let pl := plan prio thr maxDepth d
    pl.withheld = false → applyAll pl.skeleton pl.patches = .ok d

/-- FR-082-002 projection: "the result `r` agrees with `d` at and below every delivered path;
every non-object value or empty object of `r` lies at or below a delivered path, except an
undelivered root". -/
def reconstructProjection : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    let pl := plan prio thr maxDepth d
    ∃ r, applyAll pl.skeleton pl.patches = .ok r
      ∧ (∀ n ∈ pl.patches, ∀ s, nodeAt r (n.path ++ s) = nodeAt d (n.path ++ s))
      ∧ ∀ q v, nodeAt r q = some v → ¬ NonEmptyObject v →
          (∃ n ∈ pl.patches, n.path <+: q)
            ∨ (q = [] ∧ v = undeliveredRoot (min maxDepth 64) d)

/-- FR-082-002 order: "every permutation of the patches yields the same result". -/
def reconstructOrder : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    let pl := plan prio thr maxDepth d
    ∀ qs, qs.Perm pl.patches → applyAll pl.skeleton qs = applyAll pl.skeleton pl.patches

/-- FR-082-002 intermediate: "for every sub-permutation of the patches (any subset, in any order)
every `Set` succeeds, the state agrees with `d` at and below each applied path, a path
incomparable with every applied path keeps its skeleton value, and the state is well formed." -/
def reconstructIntermediate : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    let pl := plan prio thr maxDepth d
    ∀ qs, SubPerm qs pl.patches →
      ∃ r, applyAll pl.skeleton qs = .ok r
        ∧ (∀ n ∈ qs, ∀ s, nodeAt r (n.path ++ s) = nodeAt d (n.path ++ s))
        ∧ (∀ q, (∀ n ∈ qs, ¬ n.path <+: q ∧ ¬ q <+: n.path) → nodeAt r q = nodeAt pl.skeleton q)
        ∧ r.wf = true

/-- A plan of the witness document that withholds nothing and has several patches, so full
reconstruction and reordering are not trivial. -/
theorem reconstructFull_witness :
    let pl := plan witnessPrio 1 64 witnessDoc
    witnessDoc.wf = true ∧ pl.withheld = false
      ∧ pl.patches.map (·.path) = [[.key "a", .key "b"], [.key "a", .key "c"], [.key "d"]] := by
  refine ⟨planCoverage_witness.1, ?_, ?_⟩ <;>
    simp [plan, byPriority, depthCap, witnessDoc, witnessPrio, frontier, frontierMembers,
      List.mergeSort, List.MergeSort.Internal.splitInTwo]

/-- A plan of the witness document that withholds `$.d` and still delivers two patches, so a
sub-permutation can leave a delivered path unapplied. -/
theorem reconstructProjection_witness :
    let pl := plan witnessPrio 50 64 witnessDoc
    witnessDoc.wf = true ∧ pl.withheld = true
      ∧ pl.patches.map (·.path) = [[.key "a", .key "b"], [.key "a", .key "c"]] := by
  refine ⟨planCoverage_witness.1, ?_, ?_⟩ <;>
    simp [plan, byPriority, depthCap, witnessDoc, witnessPrio, frontier, frontierMembers]

end Pjs.Spec
