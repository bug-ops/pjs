import Spec.SetRefines

/-!
# Model-side lemmas of the `Set` refinement

`getAt` is the node a path resolves to and `applyLast` is the step of `Pjs.Model.set` on the last
segment; `set_append` splits `Pjs.Model.set` into the two.
-/

namespace Pjs.Extracted.Proof

open Pjs.Model hiding set

/-- The node `path` resolves to, with the errors of `Pjs.Model.set` on the way. -/
def getAt : Value → Path → Except PatchError Value
  | v, [] => .ok v
  | .object ms, .key k :: rest =>
    match ms.lookup k with
    | some c => getAt c rest
    | none => .error (.keyNotFound k)
  | _, .key _ :: _ => .error .expectedObject
  | .array items, .index i :: rest =>
    match items[i]? with
    | some c => getAt c rest
    | none => .error (.indexOutOfBounds i items.length)
  | _, .index _ :: _ => .error .expectedArray

/-- `Pjs.Model.set` on a one-segment path. -/
def applyLast : Value → Segment → Value → Except PatchError Value
  | .object ms, .key k, v => .ok (.object (insertMember k v ms))
  | _, .key _, _ => .error .expectedObject
  | .array items, .index i, v =>
    if i < items.length then .ok (.array (items.set i v))
    else .error (.indexOutOfBounds i items.length)
  | _, .index _, _ => .error .expectedArray

theorem set_nil (ms v : Value) : Pjs.Model.set ms [] v = .ok v := by simp [Pjs.Model.set]

theorem set_key_other {ms : Value} (h : ∀ m, ms ≠ .object m) (k : String) (p : Path) (v : Value) :
    Pjs.Model.set ms (.key k :: p) v = .error .expectedObject := by
  cases p <;> cases ms <;> simp_all [Pjs.Model.set]

theorem set_index_other {ms : Value} (h : ∀ m, ms ≠ .array m) (i : Nat) (p : Path) (v : Value) :
    Pjs.Model.set ms (.index i :: p) v = .error .expectedArray := by
  cases ms <;> simp_all [Pjs.Model.set]

theorem set_key_some {ms : List (String × Value)} {c : Value} (k : String) (p : Path) (v : Value)
    (h : ms.lookup k = some c) :
    Pjs.Model.set (.object ms) (.key k :: p) v =
      (Pjs.Model.set c p v).map (fun c' => .object (insertMember k c' ms)) := by
  cases p with
  | nil => simp [Pjs.Model.set, set_nil, Except.map]
  | cons s p => simp [Pjs.Model.set, h]

theorem set_key_none {ms : List (String × Value)} (k : String) (s : Segment) (p : Path)
    (v : Value) (h : ms.lookup k = none) :
    Pjs.Model.set (.object ms) (.key k :: s :: p) v = .error (.keyNotFound k) := by
  simp [Pjs.Model.set, h]

theorem set_index_some {items : List Value} {c : Value} (i : Nat) (p : Path) (v : Value)
    (h : items[i]? = some c) :
    Pjs.Model.set (.array items) (.index i :: p) v = (Pjs.Model.set c p v).map (fun c' => .array (items.set i c')) := by
  simp [Pjs.Model.set, h]

theorem set_index_none {items : List Value} (i : Nat) (p : Path) (v : Value)
    (h : items[i]? = none) :
    Pjs.Model.set (.array items) (.index i :: p) v = .error (.indexOutOfBounds i items.length) := by
  simp [Pjs.Model.set, h]

theorem set_append (l : Segment) (v : Value) :
    ∀ (p : Path) (ms : Value), Pjs.Model.set ms (p ++ [l]) v =
      (getAt ms p).bind fun par => (applyLast par l v).bind fun np => Pjs.Model.set ms p np
  | [], ms => by
    cases l with
    | key k => cases ms <;> simp [Pjs.Model.set, getAt, applyLast, Except.bind]
    | index i =>
      cases ms <;> simp [Pjs.Model.set, getAt, applyLast, Except.bind, Except.map]
      rename_i items
      by_cases h : i < items.length
      · simp [h]
      · simp [h]
  | s :: p, ms => by
    have ih := set_append l v p
    rw [List.cons_append]
    cases s with
    | key k =>
      by_cases ho : ∃ m, ms = .object m
      · obtain ⟨m, rfl⟩ := ho
        cases hl : m.lookup k with
        | none =>
          have e : p ++ [l] = (p ++ [l]).head (by simp) :: (p ++ [l]).tail := by
            cases p <;> simp
          rw [e, set_key_none _ _ _ _ hl]
          simp [getAt, hl, Except.bind]
        | some c =>
          rw [set_key_some _ _ _ hl, ih c]
          simp only [getAt, hl]
          cases hg : getAt c p with
          | error e => simp [Except.bind, Except.map]
          | ok par =>
            cases ha : applyLast par l v with
            | error e => simp [ha, Except.bind, Except.map]
            | ok np => simp [ha, Except.bind, Except.map, set_key_some _ _ _ hl]
      · have h : ∀ m, ms ≠ .object m := fun m hm => ho ⟨m, hm⟩
        rw [set_key_other h]
        cases ms <;> simp_all [getAt, Except.bind]
    | index i =>
      by_cases ho : ∃ m, ms = .array m
      · obtain ⟨m, rfl⟩ := ho
        cases hl : m[i]? with
        | none =>
          rw [set_index_none _ _ _ hl]
          simp [getAt, hl, Except.bind]
        | some c =>
          rw [set_index_some _ _ _ hl, ih c]
          simp only [getAt, hl]
          cases hg : getAt c p with
          | error e => simp [Except.bind, Except.map]
          | ok par =>
            cases ha : applyLast par l v with
            | error e => simp [ha, Except.bind, Except.map]
            | ok np => simp [ha, Except.bind, Except.map, set_index_some _ _ _ hl]
      · have h : ∀ m, ms ≠ .array m := fun m hm => ho ⟨m, hm⟩
        rw [set_index_other h]
        cases ms <;> simp_all [getAt, Except.bind]

theorem set_of_getAt (np : Value) :
    ∀ (p : Path) (ms mp : Value), getAt ms p = .ok mp → ∃ m', Pjs.Model.set ms p np = .ok m'
  | [], ms, _, _ => ⟨np, set_nil _ _⟩
  | .key k :: p, ms, mp, h => by
    cases ms with
    | object members =>
      cases hl : members.lookup k with
      | none => simp [getAt, hl] at h
      | some c =>
        simp only [getAt, hl] at h
        obtain ⟨m1, hm⟩ := set_of_getAt np p c mp h
        exact ⟨_, by rw [set_key_some _ _ _ hl, hm]; rfl⟩
    | _ => simp [getAt] at h
  | .index i :: p, ms, mp, h => by
    cases ms with
    | array items =>
      cases hl : items[i]? with
      | none => simp [getAt, hl] at h
      | some c =>
        simp only [getAt, hl] at h
        obtain ⟨m1, hm⟩ := set_of_getAt np p c mp h
        exact ⟨_, by rw [set_index_some _ _ _ hl, hm]; rfl⟩
    | _ => simp [getAt] at h

end Pjs.Extracted.Proof
