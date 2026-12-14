import Pjs.Spec.Order
import Pjs.Proofs.Plan.Lemmas

/-! # Proofs of `Pjs.Spec.Order` -/

namespace Pjs.Proofs
open Pjs.Model Pjs.Spec

/-! ## Segment and path order -/

private theorem segment_irrefl (a : Segment) : ¬ SegmentBefore a a := by
  cases a with
  | index n => exact Nat.lt_irrefl n
  | key k => exact Std.lt_irrefl (a := k)

private theorem segment_trans (a b c : Segment) :
    SegmentBefore a b → SegmentBefore b c → SegmentBefore a c := by
  cases a <;> cases b <;> cases c <;> simp only [SegmentBefore] <;> intro h₁ h₂ <;>
    first
    | exact Nat.lt_trans h₁ h₂
    | exact Std.lt_trans h₁ h₂
    | trivial
    | contradiction

private theorem segment_total (a b : Segment) :
    SegmentBefore a b ∨ a = b ∨ SegmentBefore b a := by
  cases a with
  | index n =>
    cases b with
    | index m =>
      simp only [SegmentBefore, Segment.index.injEq]
      omega
    | key k => exact .inl trivial
  | key k =>
    cases b with
    | index m => exact .inr (.inr trivial)
    | key l =>
      rcases Std.lt_trichotomy k l with h | h | h
      · exact .inl h
      · exact .inr (.inl (h ▸ rfl))
      · exact .inr (.inr h)

theorem segmentOrderTotal : Pjs.Spec.segmentOrderTotal :=
  ⟨segment_irrefl, segment_trans, segment_total⟩

private theorem not_before_nil (p : Path) : ¬ PathBefore p [] := by
  rintro (⟨s, hs, h⟩ | ⟨c, a, b, p', q', _, h, _⟩)
  · exact hs (List.append_eq_nil_iff.mp h.symm).2
  · simp at h

private theorem nil_before_cons (b : Segment) (q : Path) : PathBefore [] (b :: q) :=
  .inl ⟨b :: q, List.cons_ne_nil _ _, rfl⟩

private theorem cons_before_cons (a b : Segment) (p q : Path) :
    PathBefore (a :: p) (b :: q) ↔ SegmentBefore a b ∨ (a = b ∧ PathBefore p q) := by
  constructor
  · rintro (⟨s, hs, h⟩ | ⟨c, x, y, p', q', hp, hq, hxy⟩)
    · injection h with hab hq
      exact .inr ⟨hab.symm, .inl ⟨s, hs, hq⟩⟩
    · cases c with
      | nil =>
        injection hp with ha _
        injection hq with hb _
        exact .inl (ha ▸ hb ▸ hxy)
      | cons z c =>
        injection hp with ha hp
        injection hq with hb hq
        exact .inr ⟨ha.trans hb.symm, .inr ⟨c, x, y, p', q', hp, hq, hxy⟩⟩
  · rintro (h | ⟨rfl, ⟨s, hs, h⟩ | ⟨c, x, y, p', q', hp, hq, hxy⟩⟩)
    · exact .inr ⟨[], a, b, p, q, rfl, rfl, h⟩
    · exact .inl ⟨s, hs, by rw [h, List.cons_append]⟩
    · exact .inr ⟨a :: c, x, y, p', q', by rw [hp, List.cons_append],
        by rw [hq, List.cons_append], hxy⟩

private theorem path_irrefl : ∀ p : Path, ¬ PathBefore p p
  | [] => not_before_nil []
  | a :: p => by
    rw [cons_before_cons]
    rintro (h | ⟨_, h⟩)
    · exact segment_irrefl a h
    · exact path_irrefl p h

private theorem path_trans : ∀ p q r : Path, PathBefore p q → PathBefore q r → PathBefore p r
  | _, q, [], _, h => absurd h (not_before_nil q)
  | p, [], _ :: _, h, _ => absurd h (not_before_nil p)
  | [], _ :: _, c :: r, _, _ => nil_before_cons c r
  | a :: p, b :: q, c :: r, h₁, h₂ => by
    rw [cons_before_cons] at h₁ h₂ ⊢
    rcases h₁ with h₁ | ⟨rfl, h₁⟩
    · rcases h₂ with h₂ | ⟨rfl, _⟩
      · exact .inl (segment_trans _ _ _ h₁ h₂)
      · exact .inl h₁
    · rcases h₂ with h₂ | ⟨rfl, h₂⟩
      · exact .inl h₂
      · exact .inr ⟨rfl, path_trans p q r h₁ h₂⟩

private theorem path_total : ∀ p q : Path, PathBefore p q ∨ p = q ∨ PathBefore q p
  | [], [] => .inr (.inl rfl)
  | [], b :: q => .inl (nil_before_cons b q)
  | a :: p, [] => .inr (.inr (nil_before_cons a p))
  | a :: p, b :: q => by
    simp only [cons_before_cons, List.cons.injEq]
    rcases segment_total a b with h | rfl | h
    · exact .inl (.inl h)
    · rcases path_total p q with h | h | h
      · exact .inl (.inr ⟨rfl, h⟩)
      · exact .inr (.inl ⟨rfl, h⟩)
      · exact .inr (.inr (.inr ⟨rfl, h⟩))
    · exact .inr (.inr (.inl h))

theorem pathOrderTotal : Pjs.Spec.pathOrderTotal :=
  ⟨path_irrefl, path_trans, path_total⟩

/-! ## The frontier is listed in path order -/

private abbrev InPathOrder (nodes : List (Path × Value)) : Prop :=
  nodes.Pairwise fun x y => PathBefore x.1 y.1

private theorem frontierMembers_head (depth : Nat) :
    ∀ (members : List (String × Value)), ∀ x ∈ frontierMembers depth members,
      ∃ k p, k ∈ members.map Prod.fst ∧ x.1 = .key k :: p
  | [], x, hx => by simp [frontierMembers] at hx
  | (k, v) :: rest, x, hx => by
    simp only [frontierMembers, List.mem_append, List.mem_map] at hx
    rcases hx with ⟨y, _, rfl⟩ | hx
    · exact ⟨k, y.1, by simp, rfl⟩
    · obtain ⟨l, p, hl, hp⟩ := frontierMembers_head depth rest x hx
      exact ⟨l, p, List.mem_cons_of_mem _ hl, hp⟩

private theorem frontierMembers_ordered (depth : Nat)
    (ih : ∀ v : Value, v.wf = true → InPathOrder (frontier depth v)) :
    ∀ members : List (String × Value), strictlySorted (members.map Prod.fst) = true →
      wfMembers members = true → InPathOrder (frontierMembers depth members)
  | [], _, _ => by simp [frontierMembers, InPathOrder]
  | (k, v) :: rest, sorted, wf => by
    simp only [wfMembers, Bool.and_eq_true] at wf
    have keys := List.pairwise_cons.mp ((PlanAux.strictlySorted_iff _).mp sorted)
    simp only [frontierMembers, InPathOrder, List.pairwise_append, List.pairwise_map]
    refine ⟨?_, frontierMembers_ordered depth ih rest
      ((PlanAux.strictlySorted_iff _).mpr keys.2) wf.2, ?_⟩
    · exact (ih v wf.1).imp fun h => (cons_before_cons ..).mpr (.inr ⟨rfl, h⟩)
    · intro x hx y hy
      obtain ⟨z, _, rfl⟩ := List.mem_map.mp hx
      obtain ⟨l, p, hl, hp⟩ := frontierMembers_head depth rest y hy
      rw [hp]
      exact (cons_before_cons ..).mpr (.inl (keys.1 l hl))

private theorem frontier_ordered :
    ∀ (depth : Nat) (v : Value), v.wf = true → InPathOrder (frontier depth v)
  | 0, v, _ => by simp [frontier, InPathOrder]
  | depth + 1, v, wf => by
    cases v with
    | object members =>
      cases members with
      | nil => simp [frontier, InPathOrder]
      | cons m ms =>
        simp only [Value.wf, Bool.and_eq_true] at wf
        simp only [frontier]
        exact frontierMembers_ordered depth (frontier_ordered depth) _ wf.1 wf.2
    | _ => simp [frontier, InPathOrder]

/-! ## Stable sort by priority -/

private theorem eq_of_both_orders {α : Type} {a b : α} :
    ∀ {l : List α}, l.Nodup → [a, b].Sublist l → [b, a].Sublist l → a = b
  | [], _, h, _ => by simp at h
  | x :: l, nodup, hab, hba => by
    rw [List.nodup_cons] at nodup
    cases hab with
    | cons _ hab =>
      cases hba with
      | cons _ hba => exact eq_of_both_orders nodup.2 hab hba
      | cons_cons _ _ => exact absurd (hab.subset (by simp)) nodup.1
    | cons_cons _ _ =>
      cases hba with
      | cons _ hba => exact absurd (hba.subset (by simp)) nodup.1
      | cons_cons _ _ => rfl

private theorem byPriority_patchOrder (patches : List Patch)
    (ordered : patches.Pairwise fun a b => PathBefore a.path b.path) :
    (byPriority (·.priority) patches).Pairwise PatchBefore := by
  let le : Patch → Patch → Bool := fun a b => decide (b.priority ≤ a.priority)
  have trans : ∀ a b c, le a b = true → le b c = true → le a c = true := by
    intro a b c h₁ h₂
    simp only [le, decide_eq_true_eq] at *
    exact Nat.le_trans h₂ h₁
  have total : ∀ a b, (le a b || le b a) = true := by
    intro a b
    simp only [le, Bool.or_eq_true, decide_eq_true_eq]
    exact Nat.le_total _ _
  have distinct : patches.Pairwise fun a b => a.path ≠ b.path :=
    ordered.imp fun {a b} h (eq : a.path = b.path) => path_irrefl b.path (by rwa [eq] at h)
  have perm := List.mergeSort_perm patches le
  have sortedDistinct : (patches.mergeSort le).Pairwise fun a b => a.path ≠ b.path :=
    (perm.pairwise_iff fun h => Ne.symm h).mpr distinct
  have nodup : (patches.mergeSort le).Nodup :=
    sortedDistinct.imp fun h eq => h (congrArg Patch.path eq)
  rw [List.pairwise_iff_forall_sublist]
  intro a b sub
  change [a, b].Sublist (patches.mergeSort le) at sub
  have ge : b.priority ≤ a.priority := by
    simpa [le] using List.pairwise_iff_forall_sublist.mp
      (List.pairwise_mergeSort trans total patches) sub
  have ne : a.path ≠ b.path := List.pairwise_iff_forall_sublist.mp sortedDistinct sub
  rcases Nat.lt_or_eq_of_le ge with lt | eq
  · exact .inl lt
  refine .inr ⟨eq.symm, ?_⟩
  rcases path_total a.path b.path with h | h | h
  · exact h
  · exact absurd h ne
  have mem : ∀ x ∈ [a, b], x ∈ patches := fun x hx => perm.mem_iff.mp (sub.subset hx)
  have reversed : [b, a].Sublist patches := by
    have ha := mem a (by simp)
    have hb := mem b (by simp)
    clear sub perm sortedDistinct nodup distinct mem
    induction patches with
    | nil => simp at ha
    | cons x rest ih =>
      rw [List.pairwise_cons] at ordered
      rcases List.mem_cons.mp hb with rfl | hb'
      · rcases List.mem_cons.mp ha with rfl | ha'
        · exact absurd rfl ne
        · exact .cons_cons _ (List.singleton_sublist.mpr ha')
      · rcases List.mem_cons.mp ha with rfl | ha'
        · exact absurd (path_trans _ _ _ h (ordered.1 b hb')) (path_irrefl _)
        · exact .cons _ (ih ordered.2 ha' hb')
  have sorted : [b, a].Sublist (patches.mergeSort le) :=
    List.pair_sublist_mergeSort trans total (by simp [le, eq]) reversed
  exact absurd (congrArg Patch.path (eq_of_both_orders nodup sub sorted)) ne

theorem patchOrder : Pjs.Spec.patchOrder := by
  intro prio thr maxDepth d wf
  apply byPriority_patchOrder
  apply List.Pairwise.filter
  rw [List.pairwise_map]
  exact frontier_ordered _ d wf

/-! ## Chunking -/

private theorem pieces_flatten {α : Type} (size : Nat) (items : List α) (pos : size ≠ 0) :
    (pieces size items).flatten = items := by
  induction items using pieces.induct size with
  | case1 items h =>
    rw [pieces, dite_eq_left h]
    simp [h.resolve_right pos]
  | case2 items h ih => rw [pieces, dite_eq_right h, List.flatten_cons, ih, List.take_append_drop]

private theorem pieces_ne_nil {α : Type} (size : Nat) (items : List α) :
    ∀ c ∈ pieces size items, c ≠ [] := by
  induction items using pieces.induct size with
  | case1 items h =>
    rw [pieces, dite_eq_left h]
    simp
  | case2 items h ih =>
    rw [pieces, dite_eq_right h]
    intro c hc
    rcases List.mem_cons.mp hc with rfl | hc
    · simpa [and_comm, not_or] using h
    · exact ih c hc

private theorem pieces_length_le {α : Type} (size : Nat) (items : List α) :
    ∀ m, items.length ≤ m * size → (pieces size items).length ≤ m := by
  induction items using pieces.induct size with
  | case1 items h =>
    rw [pieces, dite_eq_left h]
    simp
  | case2 items h ih =>
    intro m le
    rw [pieces, dite_eq_right h]
    cases m with
    | zero => exact absurd (List.eq_nil_of_length_eq_zero (by omega)) (not_or.mp h).1
    | succ m =>
      rw [Nat.succ_mul] at le
      exact Nat.succ_le_succ (ih m (by rw [List.length_drop]; omega))

private theorem chunk_spec {α : Type} (m : Nat) (items : List α) (pos : 1 ≤ m) :
    (chunk m items).flatten = items ∧ (chunk m items).length ≤ m
      ∧ ∀ c ∈ chunk m items, c ≠ [] := by
  have m0 : m ≠ 0 := by omega
  simp only [chunk, ite_eq_right m0]
  refine ⟨?_, ?_, pieces_ne_nil _ _⟩
  · cases items with
    | nil => simp [pieces]
    | cons x xs =>
      refine pieces_flatten _ _ (Nat.ne_of_gt (Nat.div_pos ?_ pos))
      simp only [List.length_cons]
      omega
  · apply pieces_length_le
    have division := Nat.div_add_mod (items.length + m - 1) m
    have remainder := Nat.mod_lt (items.length + m - 1) pos
    omega

theorem chunkPartition : Pjs.Spec.chunkPartition := by
  intro m patches pos
  obtain ⟨flat, len, ne⟩ := chunk_spec m patches pos
  refine ⟨?_, by simpa [chunked] using len, ?_⟩
  · simpa [chunked, List.flatMap_map] using flat
  · intro c hc
    obtain ⟨piece, hp, rfl⟩ := List.mem_map.mp hc
    exact ne piece hp

private theorem rank_le_iff (bound : Nat) : ∀ (c : List Patch) (init : Nat),
    c.foldl (fun acc n => max acc n.priority) init ≤ bound
      ↔ init ≤ bound ∧ ∀ x ∈ c, x.priority ≤ bound
  | [], init => by simp
  | x :: c, init => by
    rw [List.foldl_cons, rank_le_iff bound c, Nat.max_le, List.forall_mem_cons, and_assoc]

theorem chunkPriorities : Pjs.Spec.chunkPriorities := by
  intro m patches pos ordered
  obtain ⟨flat, _, ne⟩ := chunk_spec m patches pos
  have descending : patches.Pairwise fun a b => b.priority ≤ a.priority :=
    ordered.imp fun h => h.elim Nat.le_of_lt fun h => Nat.le_of_eq h.1.symm
  rw [← flat, List.pairwise_flatten] at descending
  simp only [chunked, List.map_map, List.pairwise_map, Function.comp_apply]
  refine descending.2.imp_of_mem fun {earlier later} he _ cross => ?_
  refine (rank_le_iff _ _ _).mpr ⟨Nat.zero_le _, fun y hy => ?_⟩
  obtain ⟨x, hx⟩ := List.exists_mem_of_ne_nil _ (ne earlier he)
  exact Nat.le_trans (cross x hx y hy) (((rank_le_iff _ _ _).mp (Nat.le_refl _)).2 x hx)

end Pjs.Proofs
