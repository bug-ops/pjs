import Pjs.Proofs.Reconstruct.Lemmas

/-! # Proofs of `Pjs.Spec.Reconstruct` -/

namespace Pjs.Proofs
open Pjs.Model Pjs.Spec PlanAux ReconstructAux

theorem reconstructFull : Pjs.Spec.reconstructFull := by
  intro prio thr maxDepth d hd pl hw
  have h := applicable_plan prio thr maxDepth d hd
  have hall : ∀ n ∈ nodes prio maxDepth d, decide (thr ≤ n.priority) = true := by
    intro n hn
    obtain ⟨⟨q, v⟩, hf, rfl⟩ := List.mem_map.mp hn
    refine decide_eq_true (Nat.le_of_not_lt fun hlt => ?_)
    have := (withheld_iff prio thr maxDepth d).mpr ⟨q, v, hf, hlt⟩
    exact Bool.false_ne_true (hw.symm.trans this)
  have hperm : (nodes prio maxDepth d).Perm pl.patches := by
    have := patches_perm prio thr maxDepth d
    rw [List.filter_eq_self.mpr hall] at this
    exact this.symm
  have hsk : pl.skeleton = skeleton (min maxDepth 64) d := by
    have := skeleton_eq prio thr maxDepth d
    rwa [show (plan prio thr maxDepth d).withheld = false from hw] at this
  rw [applyAll_eq h, ← replaceAll_perm h hperm, replaceAll_nodes, hsk,
    replaceFrontier_skeleton _ _ hd]

theorem reconstructProjection : Pjs.Spec.reconstructProjection := by
  intro prio thr maxDepth d hd pl
  have h := applicable_plan prio thr maxDepth d hd
  have front : ∀ n ∈ pl.patches, IsFrontier (min maxDepth 64) d n.path n.value := fun n hn =>
    (mem_frontier _ _ hd _ _).mp ((mem_patches _ _ _ _ _).mp hn).1
  have below := nodeAt_replaceAll_below h
  refine ⟨_, applyAll_eq h, fun n hn s => ?_, fun q v hq hv => ?_⟩
  · rw [below n hn s, nodeAt_append, (front n hn).1, Option.bind_some]
  by_cases hpre : ∃ n ∈ pl.patches, n.path <+: q
  · exact .inl hpre
  refine .inr ?_
  have apart : ∀ n ∈ pl.patches, Apart n.path q := by
    intro n hn
    refine ⟨fun hc => hpre ⟨n, hn, hc⟩, fun ⟨s, hs⟩ => ?_⟩
    have hs0 : s ≠ [] := fun h0 => hpre ⟨n, hn, by simp [← hs, h0]⟩
    refine hv (nonEmptyObject_of_below hs0
      (fun x hx => h.keys n hn x (hs ▸ List.mem_append_right _ hx)) hq ?_)
    have := below n hn []
    rw [List.append_nil, nodeAt_nil] at this
    rw [hs]
    exact this ▸ rfl
  rw [nodeAt_replaceAll_apart _ _ _ apart] at hq
  have hsome : (nodeAt pl.skeleton q).isSome = true := by simp [hq]
  have hsk := skeleton_eq prio thr maxDepth d
  cases hw : pl.withheld with
  | false =>
    rw [show (plan prio thr maxDepth d).withheld = false from hw] at hsk
    simp only [Bool.false_eq_true, ite_false] at hsk
    rw [show pl.skeleton = _ from hsk] at hsome
    obtain ⟨p, x, hf, hcmp⟩ := skeleton_comparable _ _ hd _ hsome
    have hle : thr ≤ prio p := Nat.le_of_not_lt fun hlt => by
      have := (withheld_iff prio thr maxDepth d).mpr ⟨p, x, hf, hlt⟩
      exact Bool.false_ne_true (hw.symm.trans this)
    have hm : Patch.mk p x (prio p) ∈ pl.patches :=
      (mem_patches _ _ _ _ _).mpr ⟨hf, rfl, hle⟩
    rcases hcmp with hc | hc
    · exact absurd hc (apart _ hm).1
    · exact absurd hc (apart _ hm).2
  | true =>
    rw [show (plan prio thr maxDepth d).withheld = true from hw] at hsk
    simp only [ite_true] at hsk
    rw [show pl.skeleton = _ from hsk] at hsome hq
    have hq0 : q = [] := by
      rcases prune_comparable _ _ _ hsome with h0 | ⟨p, hp, hcmp⟩
      · exact h0
      obtain ⟨n, hn, rfl⟩ := List.mem_map.mp hp
      rcases hcmp with hc | hc
      · exact absurd hc (apart _ hn).1
      · exact absurd hc (apart _ hn).2
    subst hq0
    have hnone : pl.patches = [] :=
      List.eq_nil_iff_forall_not_mem.mpr fun n hn => (apart n hn).2 List.nil_prefix
    rw [show (plan prio thr maxDepth d).patches = [] from hnone, nodeAt_nil,
      Option.some.injEq] at hq
    refine ⟨rfl, ?_⟩
    subst hq
    cases hmd : min maxDepth 64 with
    | zero => cases d <;> simp [skeleton, prune, undeliveredRoot]
    | succ k =>
      cases d with
      | object ms =>
        have : ∀ l, pruneMembers [] l = [] := by
          intro l
          induction l with
          | nil => simp [pruneMembers]
          | cons x l ih => simp [pruneMembers, ih]
        simp [skeleton, prune, undeliveredRoot, this]
      | _ => simp [skeleton, prune, undeliveredRoot]

theorem reconstructOrder : Pjs.Spec.reconstructOrder := by
  intro prio thr maxDepth d hd pl qs hp
  have h := applicable_plan prio thr maxDepth d hd
  have hq := h.subPerm ⟨qs, hp, List.Sublist.refl _⟩
  rw [applyAll_eq h, applyAll_eq hq, replaceAll_perm h hp]

theorem reconstructIntermediate : Pjs.Spec.reconstructIntermediate := by
  intro prio thr maxDepth d hd pl qs hs
  have h := applicable_plan prio thr maxDepth d hd
  have hq := h.subPerm hs
  refine ⟨_, applyAll_eq hq, fun n hn s => ?_, fun q ha => nodeAt_replaceAll_apart _ _ _ ha,
    wf_replaceAll hq⟩
  have hmem : n ∈ pl.patches := by
    obtain ⟨l, hp, hsub⟩ := hs
    exact hp.mem_iff.mp (hsub.subset hn)
  have hf := (mem_frontier _ _ hd _ _).mp ((mem_patches _ _ _ _ _).mp hmem).1
  rw [nodeAt_replaceAll_below hq n hn s, nodeAt_append, hf.1, Option.bind_some]

end Pjs.Proofs
