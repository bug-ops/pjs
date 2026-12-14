import Pjs.Spec.Plan

/-!
# Lemmas about the planner

Well-formedness, member lookup, and the frontier, skeleton and pruned skeleton of a document.
-/

namespace Pjs.Proofs.PlanAux
open Pjs.Model Pjs.Spec

theorem strictlySorted_iff (l : List String) : strictlySorted l = true ↔ l.Pairwise (· < ·) := by
  induction l with
  | nil => simp [strictlySorted]
  | cons a l ih =>
    cases l with
    | nil => simp [strictlySorted]
    | cons b l =>
      simp only [strictlySorted, Bool.and_eq_true, decide_eq_true_eq, ih, List.pairwise_cons]
      constructor
      · rintro ⟨hab, hb, hl⟩
        refine ⟨fun c hc => ?_, hb, hl⟩
        rcases List.mem_cons.mp hc with rfl | hc
        · exact hab
        · exact Std.lt_trans hab (hb c hc)
      · rintro ⟨ha, hb⟩
        exact ⟨ha b List.mem_cons_self, hb⟩

theorem nodup_of_sorted {l : List String} (h : l.Pairwise (· < ·)) : l.Nodup :=
  h.imp fun hab heq => by
    subst heq
    exact Std.lt_irrefl hab

theorem wfMembers_iff (ms : List (String × Value)) :
    wfMembers ms = true ↔ ∀ m ∈ ms, m.2.wf = true := by
  induction ms with
  | nil => simp [wfMembers]
  | cons m ms ih => simp [wfMembers, ih]

theorem wfItems_iff (items : List Value) : wfItems items = true ↔ ∀ v ∈ items, v.wf = true := by
  induction items with
  | nil => simp [wfItems]
  | cons v items ih => simp [wfItems, ih]

theorem wf_object (ms : List (String × Value)) :
    (Value.object ms).wf = true ↔
      (ms.map Prod.fst).Pairwise (· < ·) ∧ ∀ m ∈ ms, m.2.wf = true := by
  simp [Value.wf, strictlySorted_iff, wfMembers_iff]

theorem mem_of_lookup {k : String} {v : Value} {ms : List (String × Value)}
    (h : ms.lookup k = some v) : (k, v) ∈ ms := by
  induction ms with
  | nil => simp at h
  | cons m ms ih =>
    obtain ⟨j, w⟩ := m
    by_cases hk : k = j
    · subst hk
      simp at h
      simp [h]
    · simp [List.lookup_cons, beq_false_of_ne hk] at h
      exact List.mem_cons_of_mem _ (ih h)

theorem lookup_of_mem {k : String} {v : Value} {ms : List (String × Value)}
    (hn : (ms.map Prod.fst).Nodup) (h : (k, v) ∈ ms) : ms.lookup k = some v := by
  induction ms with
  | nil => simp at h
  | cons m ms ih =>
    obtain ⟨j, w⟩ := m
    rw [List.map_cons, List.nodup_cons] at hn
    rcases List.mem_cons.mp h with heq | h
    · cases heq
      simp
    · have hk : k ≠ j := fun hk => hn.1 (List.mem_map.mpr ⟨(k, v), h, hk⟩)
      simp [List.lookup_cons, beq_false_of_ne hk, ih hn.2 h]

theorem nodeAt_nil (v : Value) : nodeAt v [] = some v := by
  cases v <;> rfl

theorem nodeAt_append (v : Value) (s t : Path) :
    nodeAt v (s ++ t) = (nodeAt v s).bind (nodeAt · t) := by
  induction s generalizing v with
  | nil => simp [nodeAt_nil]
  | cons a s ih =>
    cases a <;> cases v <;> simp [nodeAt, Option.bind_assoc, ih]

theorem wf_nodeAt {d v : Value} {q : Path} (hd : d.wf = true) (h : nodeAt d q = some v) :
    v.wf = true := by
  induction q generalizing d with
  | nil => simp [nodeAt_nil] at h; exact h ▸ hd
  | cons a q ih =>
    cases a with
    | key k =>
      cases d <;> simp [nodeAt, Option.bind_eq_some_iff] at h
      obtain ⟨c, hc, h⟩ := h
      exact ih (((wf_object _).mp hd).2 _ (mem_of_lookup hc)) h
    | index i =>
      cases d <;> simp [nodeAt, Option.bind_eq_some_iff] at h
      obtain ⟨c, hc, h⟩ := h
      simp only [Value.wf, wfItems_iff] at hd
      exact ih (hd c (List.mem_of_getElem? hc)) h

theorem mem_frontierMembers (md : Nat) (ms : List (String × Value)) (q : Path) (w : Value) :
    (q, w) ∈ frontierMembers md ms ↔
      ∃ k c rest, q = .key k :: rest ∧ (k, c) ∈ ms ∧ (rest, w) ∈ frontier md c := by
  induction ms with
  | nil => simp [frontierMembers]
  | cons m ms ih =>
    obtain ⟨k, c⟩ := m
    simp only [frontierMembers, List.mem_append, List.mem_map, ih, List.mem_cons, Prod.mk.injEq]
    constructor
    · rintro (⟨⟨p, x⟩, h, rfl, rfl⟩ | ⟨k', c', rest, hq, hm, h⟩)
      · exact ⟨k, c, p, rfl, .inl ⟨rfl, rfl⟩, h⟩
      · exact ⟨k', c', rest, hq, .inr hm, h⟩
    · rintro ⟨k', c', rest, hq, (⟨rfl, rfl⟩ | hm), h⟩
      · exact .inl ⟨(rest, w), h, hq.symm, rfl⟩
      · exact .inr ⟨k', c', rest, hq, hm, h⟩

/-- A frontier node that is not descended into: the whole value at the root. -/
theorem isFrontier_leaf {md : Nat} {v : Value} (hv : ¬ NonEmptyObject v ∨ md = 0)
    (q : Path) (w : Value) : IsFrontier md v q w ↔ q = [] ∧ w = v := by
  constructor
  · rintro ⟨hn, hpre, -⟩
    cases q with
    | nil => simp [nodeAt_nil] at hn; exact ⟨rfl, hn.symm⟩
    | cons a q =>
      obtain ⟨u, hu, hne, hlt⟩ := hpre [] (a :: q) rfl (by simp)
      simp [nodeAt_nil] at hu
      subst hu
      rcases hv with hv | hv
      · exact absurd hne hv
      · simp [hv] at hlt
  · rintro ⟨rfl, rfl⟩
    refine ⟨nodeAt_nil _, fun s t h ht => ?_, ?_⟩
    · simp_all
    · exact hv.imp id (by simp)

theorem isFrontier_object {md : Nat} {m : String × Value} {ms : List (String × Value)}
    (hwf : (Value.object (m :: ms)).wf = true) (q : Path) (w : Value) :
    IsFrontier (md + 1) (.object (m :: ms)) q w ↔
      ∃ k c rest, q = .key k :: rest ∧ (k, c) ∈ m :: ms ∧ IsFrontier md c rest w := by
  have hn := nodup_of_sorted ((wf_object _).mp hwf).1
  have hne : NonEmptyObject (.object (m :: ms)) := ⟨_, _, rfl⟩
  constructor
  · rintro ⟨hq, hpre, hleaf⟩
    cases q with
    | nil =>
      simp [nodeAt_nil] at hq
      subst hq
      rcases hleaf with h | h
      · exact absurd hne h
      · simp at h
    | cons a rest =>
      cases a with
      | index i => simp [nodeAt] at hq
      | key k =>
        simp only [nodeAt, Option.bind_eq_some_iff] at hq
        obtain ⟨c, hc, hq⟩ := hq
        refine ⟨k, c, rest, rfl, mem_of_lookup hc, hq, fun s t h ht => ?_, ?_⟩
        · obtain ⟨u, hu, hune, hlt⟩ := hpre (.key k :: s) t (by simp [h]) ht
          simp only [nodeAt, hc, Option.bind_some] at hu
          exact ⟨u, hu, hune, by simp at hlt; omega⟩
        · exact hleaf.imp id (by simp)
  · rintro ⟨k, c, rest, rfl, hm, hq, hpre, hleaf⟩
    have hc := lookup_of_mem hn hm
    refine ⟨by simp [nodeAt, hc, hq], fun s t h ht => ?_, hleaf.imp id (by simp)⟩
    cases s with
    | nil => exact ⟨_, nodeAt_nil _, hne, by simp⟩
    | cons a s =>
      simp only [List.cons_append, List.cons.injEq] at h
      obtain ⟨rfl, h⟩ := h
      obtain ⟨u, hu, hune, hlt⟩ := hpre s t h ht
      exact ⟨u, by simp [nodeAt, hc, hu], hune, by simp; omega⟩

/-- A value is either descended into by the walk or delivered whole. -/
theorem descend_or_leaf (md : Nat) (v : Value) :
    (∃ n m ms, md = n + 1 ∧ v = .object (m :: ms))
      ∨ (frontier md v = [([], v)] ∧ (¬ NonEmptyObject v ∨ md = 0)) := by
  cases md with
  | zero => exact .inr ⟨by simp [frontier], .inr rfl⟩
  | succ n =>
    by_cases h : NonEmptyObject v
    · obtain ⟨m, ms, rfl⟩ := h
      exact .inl ⟨n, m, ms, rfl, rfl⟩
    · refine .inr ⟨?_, .inl h⟩
      cases v with
      | object ms =>
        cases ms with
        | nil => simp [frontier]
        | cons m ms => exact absurd ⟨m, ms, rfl⟩ h
      | _ => simp [frontier]

theorem mem_frontier (md : Nat) (d : Value) (hd : d.wf = true) (q : Path) (w : Value) :
    (q, w) ∈ frontier md d ↔ IsFrontier md d q w := by
  induction md generalizing d q w with
  | zero => simp [frontier, isFrontier_leaf (.inr rfl)]
  | succ n ih =>
    rcases descend_or_leaf (n + 1) d with ⟨n', m, ms, hn, rfl⟩ | ⟨hf, hl⟩
    · cases hn
      rw [frontier, mem_frontierMembers, isFrontier_object hd]
      refine exists_congr fun k => exists_congr fun c => exists_congr fun rest =>
        and_congr_right fun _ => and_congr_right fun hm => ?_
      exact ih c (((wf_object _).mp hd).2 _ hm) rest w
    · simp [hf, isFrontier_leaf hl]

theorem nodup_frontierMembers (md : Nat) (ih : ∀ c : Value, c.wf = true →
      ((frontier md c).map Prod.fst).Nodup) (ms : List (String × Value))
    (hn : (ms.map Prod.fst).Nodup) (hw : ∀ m ∈ ms, m.2.wf = true) :
    ((frontierMembers md ms).map Prod.fst).Nodup := by
  induction ms with
  | nil => simp [frontierMembers]
  | cons m ms ihm =>
    obtain ⟨k, c⟩ := m
    rw [List.map_cons, List.nodup_cons] at hn
    rw [frontierMembers, List.map_append, List.nodup_append]
    refine ⟨?_, ihm hn.2 fun m hm => hw m (List.mem_cons_of_mem _ hm), ?_⟩
    · have h := ih c (hw (k, c) List.mem_cons_self)
      rw [List.map_map]
      rw [List.Nodup, List.pairwise_map] at h ⊢
      exact h.imp fun hab heq => hab (List.cons.inj heq).2
    · intro a ha b hb hab
      subst hab
      simp only [List.map_map, List.mem_map] at ha hb
      obtain ⟨x, -, rfl⟩ := ha
      obtain ⟨⟨p, y⟩, hy, hp⟩ := hb
      obtain ⟨k', c', rest, hq, hm, -⟩ := (mem_frontierMembers _ _ _ _).mp hy
      simp only [Function.comp] at hp
      rw [hq] at hp
      cases hp
      exact hn.1 (List.mem_map.mpr ⟨_, hm, rfl⟩)

theorem nodup_frontier (md : Nat) (d : Value) (hd : d.wf = true) :
    ((frontier md d).map Prod.fst).Nodup := by
  induction md generalizing d with
  | zero => simp [frontier]
  | succ n ih =>
    rcases descend_or_leaf (n + 1) d with ⟨n', m, ms, hn, rfl⟩ | ⟨hf, -⟩
    · cases hn
      rw [frontier]
      have h := (wf_object _).mp hd
      exact nodup_frontierMembers n ih _ (nodup_of_sorted h.1) h.2
    · simp [hf]

/-- Every segment of the path is a key. -/
def KeysOnly (p : Path) : Prop :=
  ∀ s ∈ p, ∃ k, s = Segment.key k

theorem keysOnly_frontier (md : Nat) (d : Value) (q : Path) (w : Value)
    (h : (q, w) ∈ frontier md d) : KeysOnly q := by
  induction md generalizing d q w with
  | zero =>
    simp [frontier] at h
    simp [h.1, KeysOnly]
  | succ n ih =>
    rcases descend_or_leaf (n + 1) d with ⟨n', m, ms, hn, rfl⟩ | ⟨hf, -⟩
    · cases hn
      rw [frontier, mem_frontierMembers] at h
      obtain ⟨k, c, rest, rfl, -, h⟩ := h
      intro s hs
      rcases List.mem_cons.mp hs with rfl | hs
      · exact ⟨k, rfl⟩
      · exact ih c rest w h s hs
    · simp [hf] at h
      simp [h.1, KeysOnly]

/-- The skeleton's member value for a member of an object. -/
def memberSkeleton (depth : Nat) : Value → Value
  | .object ms => skeleton depth (.object ms)
  | v => placeholder v

theorem skeletonMembers_eq (depth : Nat) (ms : List (String × Value)) :
    skeletonMembers depth ms = ms.map fun m => (m.1, memberSkeleton depth m.2) := by
  induction ms with
  | nil => simp [skeletonMembers]
  | cons m ms ih =>
    obtain ⟨k, c⟩ := m
    cases c <;> simp [skeletonMembers, memberSkeleton, ih]

theorem lookup_map_snd (f : Value → Value) (k : String) (ms : List (String × Value)) :
    (ms.map fun m => (m.1, f m.2)).lookup k = (ms.lookup k).map f := by
  induction ms with
  | nil => simp
  | cons m ms ih =>
    obtain ⟨j, w⟩ := m
    simp only [List.map_cons, List.lookup_cons, ih]
    cases k == j <;> rfl

theorem isSome_skeleton (md : Nat) (d : Value) (hd : d.wf = true) (q : Path) (w : Value)
    (h : (q, w) ∈ frontier md d) : (nodeAt (skeleton md d) q).isSome = true := by
  induction md generalizing d q w with
  | zero =>
    simp [frontier] at h
    simp [h.1, nodeAt_nil]
  | succ n ih =>
    rcases descend_or_leaf (n + 1) d with ⟨n', m, ms, hn, rfl⟩ | ⟨hf, -⟩
    · cases hn
      rw [frontier, mem_frontierMembers] at h
      obtain ⟨k, c, rest, rfl, hm, h⟩ := h
      have hwf := (wf_object _).mp hd
      have hc := lookup_of_mem (nodup_of_sorted hwf.1) hm
      simp only [skeleton, skeletonMembers_eq, nodeAt, lookup_map_snd, hc, Option.map_some,
        Option.bind_some]
      have hrec := ih c (hwf.2 _ hm) rest w h
      cases c with
      | object cs => exact hrec
      | _ =>
        cases n <;> simp [frontier] at h <;> simp [h.1, nodeAt_nil]
    · simp [hf] at h
      simp [h.1, nodeAt_nil]

theorem lookup_pruneMembers (paths : List Path) (k : String) (ms : List (String × Value))
    (h : paths.filterMap (under k) ≠ []) :
    (pruneMembers paths ms).lookup k = (ms.lookup k).map (prune (paths.filterMap (under k))) := by
  induction ms with
  | nil => simp [pruneMembers]
  | cons m ms ih =>
    obtain ⟨j, c⟩ := m
    by_cases hk : k = j
    · subst hk
      simp [pruneMembers, h]
    · simp only [pruneMembers]
      split <;> simp [List.lookup_cons, beq_false_of_ne hk, ih]

theorem mem_under (paths : List Path) (k : String) (rest : Path) :
    rest ∈ paths.filterMap (under k) ↔ Segment.key k :: rest ∈ paths := by
  rw [List.mem_filterMap]
  constructor
  · rintro ⟨p, hp, h⟩
    cases p with
    | nil => simp [under] at h
    | cons a p =>
      cases a with
      | index i => simp [under] at h
      | key j =>
        simp only [under] at h
        split at h
        · rename_i hj
          cases h
          exact hj ▸ hp
        · cases h
  · exact fun h => ⟨_, h, by simp [under]⟩

theorem prune_of_nil {paths : List Path} (h : paths.contains [] = true) (t : Value) :
    prune paths t = t := by
  cases t <;> simp at h <;> simp [prune, h]

theorem isSome_prune (p : Path) (hk : KeysOnly p) (paths : List Path) (hp : p ∈ paths)
    (t : Value) (h : (nodeAt t p).isSome = true) : (nodeAt (prune paths t) p).isSome = true := by
  induction p generalizing paths t with
  | nil => simp [nodeAt_nil]
  | cons a rest ih =>
    obtain ⟨k, rfl⟩ := hk a List.mem_cons_self
    cases hc : paths.contains [] with
    | true => rwa [prune_of_nil hc]
    | false =>
      cases t <;> simp [nodeAt] at h
      rename_i ms
      have hu : rest ∈ paths.filterMap (under k) := (mem_under _ _ _).mpr hp
      have hne := List.ne_nil_of_mem hu
      simp only [prune, hc, Bool.false_eq_true, ite_false, nodeAt, lookup_pruneMembers _ _ _ hne]
      cases hl : ms.lookup k with
      | none => simp [hl] at h
      | some c =>
        simp only [hl, Option.bind_some] at h
        exact ih (fun s hs => hk s (List.mem_cons_of_mem _ hs)) _ hu c h

/-- The frontier as patches, before the threshold. -/
def nodes (prio : Path → Priority) (maxDepth : Nat) (d : Value) : List Patch :=
  (frontier (min maxDepth 64) d).map fun n => Patch.mk n.1 n.2 (prio n.1)

theorem patches_perm (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value) :
    (plan prio thr maxDepth d).patches.Perm
      ((nodes prio maxDepth d).filter fun n => decide (thr ≤ n.priority)) := by
  simp only [plan, byPriority, depthCap, nodes]
  exact List.mergeSort_perm _ _

theorem mem_patches (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value)
    (n : Patch) :
    n ∈ (plan prio thr maxDepth d).patches ↔
      (n.path, n.value) ∈ frontier (min maxDepth 64) d ∧ n.priority = prio n.path
        ∧ thr ≤ n.priority := by
  rw [(patches_perm prio thr maxDepth d).mem_iff, List.mem_filter, decide_eq_true_eq,
    ← and_assoc]
  refine and_congr_left' ?_
  simp only [nodes, List.mem_map]
  constructor
  · rintro ⟨⟨p, v⟩, h, rfl⟩
    exact ⟨h, rfl⟩
  · rintro ⟨h, hp⟩
    refine ⟨_, h, ?_⟩
    cases n
    simp_all

theorem withheld_iff (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value) :
    (plan prio thr maxDepth d).withheld = true ↔
      ∃ q v, (q, v) ∈ frontier (min maxDepth 64) d ∧ prio q < thr := by
  simp only [plan, depthCap, List.any_eq_true, List.mem_map, decide_eq_true_eq]
  constructor
  · rintro ⟨_, ⟨⟨q, v⟩, h, rfl⟩, hlt⟩
    exact ⟨q, v, h, hlt⟩
  · rintro ⟨q, v, h, hlt⟩
    exact ⟨_, ⟨(q, v), h, rfl⟩, hlt⟩

theorem skeleton_eq (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value) :
    (plan prio thr maxDepth d).skeleton =
      if (plan prio thr maxDepth d).withheld then
        prune ((plan prio thr maxDepth d).patches.map (·.path)) (skeleton (min maxDepth 64) d)
      else skeleton (min maxDepth 64) d :=
  rfl

theorem nodup_patches (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value)
    (hd : d.wf = true) : ((plan prio thr maxDepth d).patches.map (·.path)).Nodup := by
  rw [((patches_perm prio thr maxDepth d).map _).nodup_iff]
  refine List.Nodup.sublist (List.filter_sublist.map _) ?_
  have h := nodup_frontier (min maxDepth 64) d hd
  simpa [nodes, Function.comp_def] using h

theorem isSome_planSkeleton (prio : Path → Priority) (thr : Priority) (maxDepth : Nat)
    (d : Value) (hd : d.wf = true) (n : Patch) (hn : n ∈ (plan prio thr maxDepth d).patches) :
    (nodeAt (plan prio thr maxDepth d).skeleton n.path).isSome = true := by
  have hf := ((mem_patches _ _ _ _ _).mp hn).1
  have hs := isSome_skeleton _ d hd _ _ hf
  rw [skeleton_eq]
  split
  · exact isSome_prune _ (keysOnly_frontier _ _ _ _ hf) _ (List.mem_map_of_mem hn) _ hs
  · exact hs

end Pjs.Proofs.PlanAux
