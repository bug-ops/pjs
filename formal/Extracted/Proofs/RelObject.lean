import Proofs.SortedMap
import Proofs.RelArray

open Aeneas Aeneas.Std
open pjson_rs

namespace Pjs.Extracted.Proof

open Pjs.Extracted

/-- A binding of an extracted object and a binding of a model object denote the same member. -/
def PairRel (e : String × serde_json.value.Value) (y : String × Pjs.Model.Value) : Prop :=
  e.1 = y.1 ∧ Rel e.2 y.2

theorem object_iff (es : List (String × serde_json.value.Value)) (ys : List (String × Pjs.Model.Value)) :
    (es.map Prod.fst = ys.map Prod.fst ∧ List.Forall₂ Rel (es.map Prod.snd) (ys.map Prod.snd)) ↔
      List.Forall₂ PairRel es ys := by
  induction es generalizing ys with
  | nil => cases ys <;> simp
  | cons e t ih =>
    cases ys with
    | nil => simp
    | cons y u =>
      simp only [List.map_cons, List.cons.injEq, List.forall₂_cons, PairRel]
      rw [← ih u]
      tauto

theorem rel_object {m : serde_json.map.Map String serde_json.value.Value} {mv : Pjs.Model.Value}
    (h : Rel (.Object m) mv) : ∃ ys, mv = .object ys ∧ List.Forall₂ PairRel m.entries ys := by
  cases h with
  | object _ ys hk hv => exact ⟨ys, rfl, (object_iff _ _).mp ⟨hk, hv⟩⟩

theorem rel_array {xs : alloc.vec.Vec serde_json.value.Value} {mv : Pjs.Model.Value}
    (h : Rel (.Array xs) mv) : ∃ ys, mv = .array ys ∧ List.Forall₂ Rel xs.val ys := by
  cases h with
  | array _ ys h => exact ⟨ys, rfl, h⟩

theorem rel_object_mk {es : List (String × serde_json.value.Value)} {ys : List (String × Pjs.Model.Value)}
    (h : List.Forall₂ PairRel es ys) : Rel (.Object ⟨es⟩) (.object ys) :=
  have := (object_iff es ys).mpr h
  .object ⟨es⟩ ys this.1 this.2

theorem pairRel_keys {es : List (String × serde_json.value.Value)} {ys : List (String × Pjs.Model.Value)}
    (h : List.Forall₂ PairRel es ys) : es.map Prod.fst = ys.map Prod.fst :=
  ((object_iff es ys).mpr h).1

theorem pairRel_lookup {k : String} {es : List (String × serde_json.value.Value)}
    {ys : List (String × Pjs.Model.Value)} (h : List.Forall₂ PairRel es ys) :
    match es.lookup k, ys.lookup k with
    | some c, some mc => Rel c mc
    | none, none => True
    | _, _ => False := by
  induction h with
  | nil => simp [List.lookup]
  | @cons a b _ _ hxy _ ih =>
    obtain ⟨k1, w1⟩ := a
    obtain ⟨k2, w2⟩ := b
    obtain ⟨hk, hv⟩ := hxy
    simp only at hk hv
    subst hk
    by_cases hkk : k = k1
    · simp [List.lookup, hkk, hv]
    · simp only [List.lookup, beq_false_of_ne hkk]
      exact ih

theorem pairRel_ins {es : List (String × serde_json.value.Value)}
    {ys : List (String × Pjs.Model.Value)} (h : List.Forall₂ PairRel es ys) {v mv} (k : String)
    (hv : Rel v mv) : List.Forall₂ PairRel (ins k v es) (ins k mv ys) := by
  induction h with
  | nil => simp [ins, PairRel, hv]
  | @cons a b _ _ hxy hrest ih =>
    obtain ⟨k1, w1⟩ := a
    obtain ⟨k2, w2⟩ := b
    obtain ⟨hk, hw⟩ := hxy
    simp only at hk hw
    subst hk
    simp only [ins]
    split_ifs
    · exact .cons ⟨rfl, hv⟩ (.cons ⟨rfl, hw⟩ hrest)
    · exact .cons ⟨rfl, hv⟩ hrest
    · exact .cons ⟨rfl, hw⟩ ih

theorem pairRel_replace {es : List (String × serde_json.value.Value)}
    {ys : List (String × Pjs.Model.Value)} (h : List.Forall₂ PairRel es ys) {v mv} (k : String)
    (hv : Rel v mv) :
    List.Forall₂ PairRel (es.map fun e => if e.1 = k then (e.1, v) else e)
      (ys.map fun e => if e.1 = k then (e.1, mv) else e) := by
  induction h with
  | nil => simp
  | @cons a b _ _ hxy _ ih =>
    obtain ⟨k1, w1⟩ := a
    obtain ⟨k2, w2⟩ := b
    obtain ⟨hk, hw⟩ := hxy
    simp only at hk hw
    subst hk
    simp only [List.map_cons]
    split_ifs
    · exact .cons ⟨rfl, hv⟩ ih
    · exact .cons ⟨rfl, hw⟩ ih

theorem insertMember_eq_ins (k : String) (v : Pjs.Model.Value) :
    ∀ ms : List (String × Pjs.Model.Value), Pjs.Model.insertMember k v ms = ins k v ms
  | [] => rfl
  | (k', v') :: rest => by
    simp only [Pjs.Model.insertMember, ins]
    split_ifs <;> simp [insertMember_eq_ins k v rest]

theorem wf_object {ms : List (String × Pjs.Model.Value)} (h : (Pjs.Model.Value.object ms).wf = true) :
    Sorted ms ∧ Pjs.Model.wfMembers ms = true := by
  simp only [Pjs.Model.Value.wf, Bool.and_eq_true] at h
  exact ⟨sorted_of_strictlySorted h.1, h.2⟩

theorem wf_lookup {ms : List (String × Pjs.Model.Value)} (h : Pjs.Model.wfMembers ms = true)
    {k : String} {c : Pjs.Model.Value} (hl : ms.lookup k = some c) : c.wf = true := by
  induction ms with
  | nil => simp [List.lookup] at hl
  | cons e t ih =>
    simp only [Pjs.Model.wfMembers, Bool.and_eq_true] at h
    simp only [List.lookup] at hl
    split at hl
    · cases hl; exact h.1
    · exact ih h.2 hl

theorem wf_get {items : List Pjs.Model.Value} (h : Pjs.Model.wfItems items = true) {i : Nat}
    {c : Pjs.Model.Value} (hl : items[i]? = some c) : c.wf = true := by
  induction items generalizing i with
  | nil => simp at hl
  | cons x t ih =>
    simp only [Pjs.Model.wfItems, Bool.and_eq_true] at h
    cases i with
    | zero => simp at hl; subst hl; exact h.1
    | succ i => exact ih h.2 (by simpa using hl)

end Pjs.Extracted.Proof
