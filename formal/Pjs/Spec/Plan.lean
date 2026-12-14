import Pjs.Model

/-!
# Plan statements (FR-044-026)

The vocabulary (`nodeAt`, `IsFrontier`) is the requirement's own definitions; it does not mention
the planner's walk. Proofs live in `Pjs.Proofs.Plan`.
-/

namespace Pjs.Spec
open Pjs.Model

/-- The node at a path: a key steps into an object member, an index into an array element. -/
def nodeAt : Value → Path → Option Value
  | v, [] => some v
  | .object members, .key k :: rest => (members.lookup k).bind (nodeAt · rest)
  | .array items, .index i :: rest => items[i]?.bind (nodeAt · rest)
  | _, _ => none

/-- An object with at least one member. -/
def NonEmptyObject (v : Value) : Prop :=
  ∃ m ms, v = .object (m :: ms)

/-- FR-044-026: "A path `q` is a frontier path of `d` iff it resolves in `d`, every strict prefix
of `q` addresses a non-empty object at depth `< md`, and the node at `q` is not a non-empty object
or `|q| >= md`." `v` is the value of `d` at `q`. -/
def IsFrontier (md : Nat) (d : Value) (q : Path) (v : Value) : Prop :=
  nodeAt d q = some v
    ∧ (∀ s t, q = s ++ t → t ≠ [] →
        ∃ u, nodeAt d s = some u ∧ NonEmptyObject u ∧ s.length < md)
    ∧ (¬ NonEmptyObject v ∨ md ≤ q.length)

/-- FR-044-026 coverage: "`(q, v, p)` is a patch iff `q` is a frontier path, `v` is the value of
`d` at `q`, `p` is the priority of `q`, and `thr <= p`." -/
def planCoverage : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    ∀ (q : Path) (v : Value) (p : Priority),
      Patch.mk q v p ∈ (plan prio thr maxDepth d).patches ↔
        IsFrontier (min maxDepth 64) d q v ∧ p = prio q ∧ thr ≤ p

/-- FR-044-026 no duplicates: "patch paths are pairwise distinct." -/
def planNoDuplicates : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    ((plan prio thr maxDepth d).patches.map (·.path)).Nodup

/-- FR-044-026 withheld: "`withheld` is true iff some frontier path has a priority below `thr`." -/
def planWithheld : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    ((plan prio thr maxDepth d).withheld = true ↔
      ∃ q v, IsFrontier (min maxDepth 64) d q v ∧ prio q < thr)

/-- FR-044-026 admits: "every patch path resolves in the plan skeleton." -/
def planAdmits : Prop :=
  ∀ (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value), d.wf = true →
    ∀ n ∈ (plan prio thr maxDepth d).patches,
      (nodeAt (plan prio thr maxDepth d).skeleton n.path).isSome = true

/-- A nested document used by the witnesses of the plan and reconstruction statements. -/
def witnessDoc : Value :=
  .object [("a", .object [("b", .number "1"), ("c", .string "x")]), ("d", .array [.null])]

/-- Ranks `$.d` below the other paths, so a threshold of 50 withholds it alone. -/
def witnessPrio : Path → Priority :=
  fun p => if p = [.key "d"] then 10 else 90

/-- The document is well formed, `$.a.b` is a delivered frontier path at threshold 50 and `$.d`
a withheld one. -/
theorem planCoverage_witness :
    witnessDoc.wf = true
      ∧ IsFrontier (min 64 64) witnessDoc [.key "a", .key "b"] (.number "1")
      ∧ 50 ≤ witnessPrio [.key "a", .key "b"]
      ∧ IsFrontier (min 64 64) witnessDoc [.key "d"] (.array [.null])
      ∧ witnessPrio [.key "d"] < 50 := by
  have hwf : witnessDoc.wf = true := by
    simp [witnessDoc, Value.wf, wfItems, wfMembers, strictlySorted]
  refine ⟨hwf, ⟨rfl, ?_, ?_⟩, by decide, ⟨rfl, ?_, ?_⟩, by decide⟩
  · intro s t h ht
    match s, h with
    | [], _ => exact ⟨_, rfl, ⟨_, _, rfl⟩, by decide⟩
    | [x], h =>
      simp at h
      obtain ⟨rfl, _⟩ := h
      exact ⟨_, rfl, ⟨_, _, rfl⟩, by decide⟩
    | [x, y], h => simp at h; exact absurd h.2.2 ht
    | x :: y :: z :: s, h => simp at h
  · exact .inl (by rintro ⟨_, _, h⟩; cases h)
  · intro s t h ht
    match s, h with
    | [], _ => exact ⟨_, rfl, ⟨_, _, rfl⟩, by decide⟩
    | [x], h => simp at h; exact absurd h.2 ht
    | x :: y :: s, h => simp at h
  · exact .inl (by rintro ⟨_, _, h⟩; cases h)

/-- The depth branch of `IsFrontier` is reachable: at `max_depth` 1 a non-empty object is a
frontier node. -/
theorem frontierDepth_witness :
    let d : Value := .object [("a", .object [("x", .number "1")])]
    d.wf = true ∧ NonEmptyObject (.object [("x", .number "1")])
      ∧ IsFrontier (min 1 64) d [.key "a"] (.object [("x", .number "1")]) := by
  refine ⟨by simp [Value.wf, wfMembers, strictlySorted], ⟨_, _, rfl⟩, rfl, ?_, .inr (by decide)⟩
  intro s t h ht
  match s, h with
  | [], _ => exact ⟨_, rfl, ⟨_, _, rfl⟩, by decide⟩
  | [x], h => simp at h; exact absurd h.2 ht
  | x :: y :: s, h => simp at h

end Pjs.Spec
