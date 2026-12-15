import Proofs.ModelSet

open Aeneas Aeneas.Std
open pjson_rs

namespace Pjs.Extracted.Proof

open Pjs.Extracted

theorem set_opt_some {α : Type _} (l : List α) (i : Nat) (v : α) :
    l.set_opt i (some v) = l.set i v := by
  induction l generalizing i with
  | nil => simp
  | cons x t ih => cases i <;> simp [List.set_opt, ih]

theorem set_opt_none {α : Type _} (l : List α) (i : Nat) : l.set_opt i none = l := by
  induction l generalizing i with
  | nil => simp
  | cons x t ih => cases i <;> simp [List.set_opt, ih]

theorem forall₂_set {α β : Type _} {R : α → β → Prop} {xs : List α} {ys : List β}
    (h : List.Forall₂ R xs ys) {v : α} {mv : β} (hv : R v mv) (i : Nat) :
    List.Forall₂ R (xs.set i v) (ys.set i mv) := by
  induction h generalizing i with
  | nil => simp
  | cons hxy _ ih => cases i <;> simp_all

theorem forall₂_get {α β : Type _} {R : α → β → Prop} {xs : List α} {ys : List β}
    (h : List.Forall₂ R xs ys) {i : Nat} {c : α} (hc : xs[i]? = some c) :
    ∃ mc, ys[i]? = some mc ∧ R c mc := by
  induction h generalizing i with
  | nil => simp at hc
  | cons hxy _ ih => cases i <;> simp_all

theorem forall₂_get_none {α β : Type _} {R : α → β → Prop} {xs : List α} {ys : List β}
    (h : List.Forall₂ R xs ys) {i : Nat} (hc : xs[i]? = none) : ys[i]? = none := by
  induction h generalizing i with
  | nil => simp
  | cons hxy _ ih => cases i <;> simp_all

end Pjs.Extracted.Proof
