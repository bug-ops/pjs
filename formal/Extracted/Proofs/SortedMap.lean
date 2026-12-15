import Spec.SetRefines

/-!
# Sorted association lists

The object representation shared by the model (`Pjs.Model.insertMember`) and the trusted
`serde_json::Map` model: bindings in strictly ascending key order.
-/

namespace Pjs.Extracted.Proof

/-- Strictly ascending keys. -/
def Sorted {α : Type _} (l : List (String × α)) : Prop := l.Pairwise fun a b => a.1 < b.1

/-- `Pjs.Model.insertMember` on any value type. -/
def ins {α : Type _} (k : String) (v : α) : List (String × α) → List (String × α)
  | [] => [(k, v)]
  | (k', v') :: rest =>
    if k < k' then (k, v) :: (k', v') :: rest
    else if k = k' then (k, v) :: rest
    else (k', v') :: ins k v rest

theorem strictlySorted_iff (ks : List String) :
    Pjs.Model.strictlySorted ks = true ↔ ks.Pairwise (· < ·) := by
  induction ks with
  | nil => simp [Pjs.Model.strictlySorted]
  | cons a t ih =>
    cases t with
    | nil => simp [Pjs.Model.strictlySorted]
    | cons b t =>
      rw [Pjs.Model.strictlySorted, Bool.and_eq_true, ih, decide_eq_true_eq]
      constructor
      · rintro ⟨hab, hb⟩
        refine List.Pairwise.cons ?_ hb
        intro x hx
        rcases List.mem_cons.mp hx with rfl | hx
        · exact hab
        · exact Std.lt_trans hab (List.rel_of_pairwise_cons hb hx)
      · intro h
        exact ⟨List.rel_of_pairwise_cons h List.mem_cons_self, h.tail⟩

theorem sorted_of_strictlySorted {α : Type _} {l : List (String × α)}
    (h : Pjs.Model.strictlySorted (l.map Prod.fst) = true) : Sorted l := by
  rw [strictlySorted_iff, List.pairwise_map] at h
  exact h

theorem sorted_iff_map {α : Type _} (l : List (String × α)) :
    Sorted l ↔ (l.map Prod.fst).Pairwise (· < ·) := by
  simp [Sorted, List.pairwise_map]

theorem sorted_cons {α : Type _} {a : String × α} {l : List (String × α)} :
    Sorted (a :: l) ↔ (∀ b ∈ l, a.1 < b.1) ∧ Sorted l := by
  simp [Sorted, List.pairwise_cons]

theorem mem_ins {α : Type _} {k : String} {v : α} {x : String × α} :
    ∀ {l : List (String × α)}, x ∈ ins k v l → x = (k, v) ∨ x ∈ l
  | [], h => by simp_all [ins]
  | (k', v') :: rest, h => by
    unfold ins at h
    split_ifs at h with h1 h2
    · simp_all
    · rcases List.mem_cons.mp h with h | h
      · exact Or.inl h
      · exact Or.inr (List.mem_cons_of_mem _ h)
    · rcases List.mem_cons.mp h with rfl | h
      · simp
      · rcases mem_ins h with h | h <;> simp_all

theorem ins_sorted {α : Type _} (k : String) (v : α) :
    ∀ {l : List (String × α)}, Sorted l → Sorted (ins k v l)
  | [], _ => by simp [ins, Sorted]
  | (k', v') :: rest, h => by
    obtain ⟨hr, hs⟩ := sorted_cons.mp h
    unfold ins
    split_ifs with h1 h2
    · exact sorted_cons.mpr ⟨by
        intro b hb
        rcases List.mem_cons.mp hb with rfl | hb
        · exact h1
        · exact Std.lt_trans h1 (hr _ hb), h⟩
    · subst h2
      exact sorted_cons.mpr ⟨fun b hb => hr b hb, hs⟩
    · refine sorted_cons.mpr ⟨?_, ins_sorted k v hs⟩
      intro b hb
      rcases mem_ins hb with rfl | hb
      · rcases Std.lt_trichotomy k k' with h3 | h3 | h3
        · exact absurd h3 h1
        · exact absurd h3 h2
        · exact h3
      · exact hr _ hb

theorem lookup_mem {α : Type _} {k : String} {c : α} :
    ∀ {l : List (String × α)}, l.lookup k = some c → (k, c) ∈ l
  | [], h => by simp [List.lookup] at h
  | (k', v') :: rest, h => by
    simp only [List.lookup] at h
    split at h
    · simp_all
    · exact List.mem_cons_of_mem _ (lookup_mem h)

/-- Overwriting the binding of a present key is `ins`. -/
theorem ins_eq_map {α : Type _} {k : String} {c : α} (v : α) :
    ∀ {l : List (String × α)}, Sorted l → l.lookup k = some c →
      ins k v l = l.map fun e => if e.1 = k then (e.1, v) else e
  | [], _, h => by simp [List.lookup] at h
  | (k', v') :: rest, hs, h => by
    obtain ⟨hr, hs'⟩ := sorted_cons.mp hs
    by_cases hk : k = k'
    · subst hk
      simp only [ins, Std.lt_irrefl, ite_false, ite_true, List.map_cons]
      congr 1
      symm
      rw [List.map_congr_left (g := id)]
      · exact List.map_id _
      · intro e he
        have := hr e he
        have : e.1 ≠ k := fun h' => Std.lt_irrefl (h' ▸ this)
        simp [this]
    · have hl : rest.lookup k = some c := by
        rw [List.lookup, beq_false_of_ne hk] at h
        exact h
      have hlt : k' < k := by
        rcases Std.lt_trichotomy k k' with h3 | h3 | h3
        · exact absurd (hr _ (lookup_mem hl)) (Std.not_gt_of_lt h3)
        · exact absurd h3 hk
        · exact h3
      have h1 : ¬ k < k' := Std.not_gt_of_lt hlt
      simp only [ins, h1, hk, ite_false, List.map_cons]
      rw [ins_eq_map v hs' hl]
      simp [Ne.symm hk]

theorem lt_ne {a b : String} (h : a < b) : a ≠ b := fun e => Std.lt_irrefl (e ▸ h)

theorem sorted_key_inj {α : Type _} :
    ∀ {l : List (String × α)}, Sorted l → ∀ {a b}, a ∈ l → b ∈ l → a.1 = b.1 → a = b
  | [], _, _, _, ha, _, _ => by simp at ha
  | x :: rest, hs, a, b, ha, hb, hab => by
    obtain ⟨hr, hs'⟩ := sorted_cons.mp hs
    rcases List.mem_cons.mp ha with ha' | ha'
    · rcases List.mem_cons.mp hb with hb' | hb'
      · rw [ha', hb']
      · rw [ha'] at hab
        exact absurd hab (lt_ne (hr _ hb'))
    · rcases List.mem_cons.mp hb with hb' | hb'
      · rw [hb'] at hab
        exact absurd hab.symm (lt_ne (hr _ ha'))
      · exact sorted_key_inj hs' ha' hb' hab

theorem ins_perm {α : Type _} (k : String) (v : α) :
    ∀ {l : List (String × α)}, Sorted l →
      (ins k v l).Perm ((k, v) :: l.filter fun e => decide (e.1 ≠ k))
  | [], _ => by simp [ins]
  | (k', v') :: rest, hs => by
    obtain ⟨hr, hs'⟩ := sorted_cons.mp hs
    unfold ins
    split_ifs with h1 h2
    · have hk : k' ≠ k := (lt_ne h1).symm
      have hall : ∀ e ∈ rest, decide (e.1 ≠ k) = true := fun e he => by
        simpa using (lt_ne (Std.lt_trans h1 (hr e he))).symm
      rw [List.filter_cons_of_pos (by simpa using hk), List.filter_eq_self.mpr hall]
    · subst h2
      have hall : ∀ e ∈ rest, decide (e.1 ≠ k) = true := fun e he => by
        simpa using (lt_ne (hr e he)).symm
      rw [List.filter_cons_of_neg (by simp), List.filter_eq_self.mpr hall]
    · have hlt : k' < k := by
        rcases Std.lt_trichotomy k k' with h3 | h3 | h3
        · exact absurd h3 h1
        · exact absurd h3 h2
        · exact h3
      have hk : k' ≠ k := lt_ne hlt
      rw [List.filter_cons_of_pos (by simpa using hk)]
      exact ((ins_perm k v hs').cons (k', v')).trans (List.Perm.swap _ _ _)

/-- The key order of the trusted `Map::insert`. -/
def keyLe {α : Type _} (a b : String × α) : Bool := !decide (b.1 < a.1)

theorem keyLe_trans {α : Type _} (a b c : String × α) (h1 : keyLe a b = true)
    (h2 : keyLe b c = true) : keyLe a c = true := by
  simp only [keyLe, Bool.not_eq_true', decide_eq_false_iff_not] at *
  intro h3
  rcases Std.lt_trichotomy a.1 b.1 with h | h | h
  · exact h2 (Std.lt_trans h3 h)
  · exact h2 (h ▸ h3)
  · exact h1 h

theorem keyLe_total {α : Type _} (a b : String × α) : (keyLe a b || keyLe b a) = true := by
  simp only [keyLe, Bool.or_eq_true, Bool.not_eq_true', decide_eq_false_iff_not]
  by_cases h : b.1 < a.1
  · exact Or.inr (Std.not_gt_of_lt h)
  · exact Or.inl h

/-- The trusted `Map::insert` on a sorted map is `ins`. -/
theorem mergeSort_ins {α : Type _} (k : String) (v : α) {l : List (String × α)} (hs : Sorted l) :
    ((k, v) :: l.filter fun e => decide (e.1 ≠ k)).mergeSort (fun a b => !decide (b.1 < a.1)) =
      ins k v l := by
  have hle : (fun a b : String × α => !decide (b.1 < a.1)) = keyLe := rfl
  rw [hle]
  have hperm := ins_perm k v hs
  have hI : (ins k v l).Pairwise (fun a b => keyLe a b = true) :=
    (ins_sorted k v hs).imp fun {a b} h => by
      simp only [keyLe, Bool.not_eq_true', decide_eq_false_iff_not]
      exact Std.not_gt_of_lt h
  apply List.Perm.eq_of_pairwise (le := fun a b => keyLe a b = true)
  · intro a b ha hb hab hba
    have ha' := (List.mem_mergeSort.mp ha)
    have hb' := hperm.mem_iff.mp hb
    simp only [keyLe, Bool.not_eq_true', decide_eq_false_iff_not] at hab hba
    have hkey : a.1 = b.1 := by
      rcases Std.lt_trichotomy a.1 b.1 with h | h | h
      · exact absurd h hba
      · exact h
      · exact absurd h hab
    rcases List.mem_cons.mp ha' with rfl | ha'' <;> rcases List.mem_cons.mp hb' with rfl | hb''
    · rfl
    · have := (List.mem_filter.mp hb'').2
      simp at this
      exact absurd hkey.symm this
    · have := (List.mem_filter.mp ha'').2
      simp at this
      exact absurd hkey this
    · exact sorted_key_inj hs (List.mem_filter.mp ha'').1 (List.mem_filter.mp hb'').1 hkey
  · exact List.pairwise_mergeSort (le := keyLe) keyLe_trans keyLe_total _
  · exact hI
  · exact (List.mergeSort_perm _ _).trans hperm.symm

end Pjs.Extracted.Proof
