import Pjs.Spec.Reconstruct
import Pjs.Proofs.Plan.Lemmas

/-!
# Lemmas about applying the patches of a plan

On a resolving path of keys `Set` is `replaceAt`, a plain structural rewrite. Replacements at
incomparable paths commute, which gives order independence without reasoning about key insertion.
-/

namespace Pjs.Proofs.ReconstructAux
open Pjs.Model Pjs.Spec PlanAux

/-- The value with the node at a resolving key path replaced; other paths leave it unchanged or
are never used. -/
def replaceAt : Value → Path → Value → Value
  | _, [], x => x
  | .object ms, .key k :: rest, x =>
    .object (ms.map fun m => (m.1, if m.1 = k then replaceAt m.2 rest x else m.2))
  | t, _, _ => t

/-- Neither path is a prefix of the other. -/
def Apart (p q : Path) : Prop :=
  ¬ p <+: q ∧ ¬ q <+: p

theorem Apart.symm {p q : Path} (h : Apart p q) : Apart q p :=
  ⟨h.2, h.1⟩

theorem Apart.append {p q : Path} (h : Apart p q) (s : Path) : Apart (p ++ s) q := by
  refine ⟨fun hc => h.1 ((List.prefix_append p s).trans hc), fun hc => ?_⟩
  rcases List.prefix_or_prefix_of_prefix hc (List.prefix_append p s) with h' | h'
  · exact h.2 h'
  · exact h.1 h'

theorem apart_cons (a : Segment) (p q : Path) : Apart (a :: p) (a :: q) ↔ Apart p q := by
  simp [Apart, List.cons_prefix_cons]

theorem insertMember_eq_map (k : String) (v : Value) (ms : List (String × Value))
    (hs : (ms.map Prod.fst).Pairwise (· < ·)) (hk : k ∈ ms.map Prod.fst) :
    insertMember k v ms = ms.map fun m => (m.1, if m.1 = k then v else m.2) := by
  induction ms with
  | nil => simp at hk
  | cons m ms ih =>
    obtain ⟨j, w⟩ := m
    rw [List.map_cons, List.pairwise_cons] at hs
    rw [List.map_cons, List.mem_cons] at hk
    rw [insertMember]
    split
    · rename_i hlt
      rcases hk with rfl | hk
      · exact absurd hlt Std.lt_irrefl
      · exact absurd (Std.lt_trans hlt (hs.1 k hk)) Std.lt_irrefl
    · split
      · rename_i heq
        subst heq
        have : ms.map (fun m => (m.1, if m.1 = k then v else m.2)) = ms := by
          refine (List.map_congr_left fun m hm => ?_).trans (List.map_id ms)
          have hne : m.1 ≠ k := fun h => by
            have := hs.1 m.1 (List.mem_map_of_mem hm)
            rw [h] at this
            exact Std.lt_irrefl this
          simp [hne]
        simp [this]
      · rename_i hne
        have hk' := hk.resolve_left hne
        simp [ih hs.2 hk', Ne.symm hne]

theorem set_eq_replaceAt (p : Path) (hk : KeysOnly p) (t x : Value) (hw : t.wf = true)
    (h : (nodeAt t p).isSome = true) : Model.set t p x = .ok (replaceAt t p x) := by
  induction p generalizing t with
  | nil => simp [Model.set, replaceAt]
  | cons a rest ih =>
    obtain ⟨k, rfl⟩ := hk a List.mem_cons_self
    cases t <;> simp [nodeAt] at h
    rename_i ms
    have hwf := (wf_object _).mp hw
    have hn := nodup_of_sorted hwf.1
    cases hl : ms.lookup k with
    | none => simp [hl] at h
    | some c =>
      simp only [hl, Option.bind_some] at h
      have hm := mem_of_lookup hl
      have hkm : k ∈ ms.map Prod.fst := List.mem_map.mpr ⟨_, hm, rfl⟩
      cases rest with
      | nil =>
        simp only [Model.set, replaceAt, insertMember_eq_map k x ms hwf.1 hkm]
      | cons b rest =>
        have hrec := ih (fun s hs => hk s (List.mem_cons_of_mem _ hs)) c (hwf.2 _ hm) h
        rw [Model.set]
        · simp only [hl, hrec, Except.map, replaceAt, insertMember_eq_map k _ ms hwf.1 hkm]
          congr 2
          refine List.map_congr_left fun m hmm => ?_
          by_cases hmk : m.1 = k
          · have : ms.lookup k = some m.2 := lookup_of_mem hn (hmk ▸ hmm)
            simp only [hl, Option.some.injEq] at this
            simp [hmk, this]
          · simp [hmk]
        · simp

theorem lookup_map_at (k j : String) (f : Value → Value) (ms : List (String × Value)) :
    (ms.map fun m => (m.1, if m.1 = k then f m.2 else m.2)).lookup j =
      (ms.lookup j).map fun c => if j = k then f c else c := by
  induction ms with
  | nil => simp
  | cons m ms ih =>
    obtain ⟨i, w⟩ := m
    by_cases h : j = i
    · subst h
      simp
    · simp [List.lookup_cons, beq_false_of_ne h, ih]

theorem nodeAt_replaceAt_below (p : Path) (hk : KeysOnly p) (t x : Value)
    (h : (nodeAt t p).isSome = true) (s : Path) :
    nodeAt (replaceAt t p x) (p ++ s) = nodeAt x s := by
  induction p generalizing t with
  | nil => simp [replaceAt]
  | cons a rest ih =>
    obtain ⟨k, rfl⟩ := hk a List.mem_cons_self
    cases t <;> simp [nodeAt] at h
    rename_i ms
    cases hl : ms.lookup k with
    | none => simp [hl] at h
    | some c =>
      simp only [hl, Option.bind_some] at h
      simp only [replaceAt, List.cons_append, nodeAt,
        lookup_map_at k k (fun c => replaceAt c rest x), hl, Option.map_some, ite_true,
        Option.bind_some]
      exact ih (fun s hs => hk s (List.mem_cons_of_mem _ hs)) c h

theorem nodeAt_replaceAt_apart (p q : Path) (ha : Apart p q) (t x : Value) :
    nodeAt (replaceAt t p x) q = nodeAt t q := by
  induction p generalizing t q with
  | nil => exact absurd List.nil_prefix ha.1
  | cons a rest ih =>
    cases q with
    | nil => exact absurd List.nil_prefix ha.2
    | cons b q =>
      cases a with
      | index i => cases t <;> simp [replaceAt]
      | key k =>
        cases t with
        | object ms =>
          cases b with
          | index i => simp [replaceAt, nodeAt]
          | key j =>
            simp only [replaceAt, nodeAt, lookup_map_at k j (fun c => replaceAt c rest x)]
            cases ms.lookup j with
            | none => rfl
            | some c =>
              by_cases hjk : j = k
              · subst hjk
                simpa using ih q ((apart_cons _ _ _).mp ha) c
              · simp [hjk]
        | _ => simp [replaceAt]

theorem replaceAt_comm (p q : Path) (ha : Apart p q) (t x y : Value) :
    replaceAt (replaceAt t p x) q y = replaceAt (replaceAt t q y) p x := by
  induction p generalizing t q with
  | nil => exact absurd List.nil_prefix ha.1
  | cons a rest ih =>
    cases q with
    | nil => exact absurd List.nil_prefix ha.2
    | cons b q =>
      cases t with
      | object ms =>
        cases a with
        | index i => simp [replaceAt]
        | key k =>
          cases b with
          | index i => simp [replaceAt]
          | key j =>
            simp only [replaceAt, List.map_map]
            congr 1
            refine List.map_congr_left fun m _ => ?_
            simp only [Function.comp]
            by_cases hk : m.1 = k <;> by_cases hj : m.1 = j <;> simp [hk, hj]
            · have hkj : k = j := hk.symm.trans hj
              subst hkj
              simp only [ite_true]
              exact ih q ((apart_cons _ _ _).mp ha) m.2
            all_goals (split <;> simp_all)
      | _ => simp [replaceAt]

theorem wf_replaceAt (p : Path) (t x : Value) (ht : t.wf = true) (hx : x.wf = true) :
    (replaceAt t p x).wf = true := by
  induction p generalizing t with
  | nil => simpa [replaceAt] using hx
  | cons a rest ih =>
    cases t with
    | object ms =>
      cases a with
      | index i => simpa [replaceAt] using ht
      | key k =>
        have h := (wf_object _).mp ht
        rw [replaceAt, wf_object, List.map_map]
        refine ⟨h.1, fun m hm => ?_⟩
        obtain ⟨n, hn, rfl⟩ := List.mem_map.mp hm
        dsimp only
        split
        · exact ih _ (h.2 n hn)
        · exact h.2 n hn
    | _ => simpa [replaceAt] using ht

/-- The patches applied as replacements, in order. -/
def replaceAll (t : Value) (patches : List Patch) : Value :=
  patches.foldl (fun s n => replaceAt s n.path n.value) t

/-- What `Set` application and order independence need from a list of patches. -/
structure Applicable (t : Value) (qs : List Patch) : Prop where
  wf : t.wf = true
  apart : qs.Pairwise fun a b => Apart a.path b.path
  keys : ∀ n ∈ qs, KeysOnly n.path
  resolves : ∀ n ∈ qs, (nodeAt t n.path).isSome = true
  values : ∀ n ∈ qs, n.value.wf = true

theorem Applicable.tail {t : Value} {n : Patch} {qs : List Patch} (h : Applicable t (n :: qs)) :
    Applicable (replaceAt t n.path n.value) qs where
  wf := wf_replaceAt _ _ _ h.wf (h.values n List.mem_cons_self)
  apart := (List.pairwise_cons.mp h.apart).2
  keys m hm := h.keys m (List.mem_cons_of_mem _ hm)
  resolves m hm := by
    rw [nodeAt_replaceAt_apart _ _ ((List.pairwise_cons.mp h.apart).1 m hm)]
    exact h.resolves m (List.mem_cons_of_mem _ hm)
  values m hm := h.values m (List.mem_cons_of_mem _ hm)

theorem applyAll_eq {t : Value} {qs : List Patch} (h : Applicable t qs) :
    applyAll t qs = .ok (replaceAll t qs) := by
  induction qs generalizing t with
  | nil => rfl
  | cons n qs ih =>
    have hs := set_eq_replaceAt _ (h.keys n List.mem_cons_self) t n.value h.wf
      (h.resolves n List.mem_cons_self)
    rw [applyAll, List.foldlM_cons, hs]
    exact ih h.tail

theorem wf_replaceAll {t : Value} {qs : List Patch} (h : Applicable t qs) :
    (replaceAll t qs).wf = true := by
  induction qs generalizing t with
  | nil => exact h.wf
  | cons n qs ih => exact ih h.tail

theorem nodeAt_replaceAll_apart (qs : List Patch) (t : Value) (q : Path)
    (h : ∀ n ∈ qs, Apart n.path q) : nodeAt (replaceAll t qs) q = nodeAt t q := by
  induction qs generalizing t with
  | nil => rfl
  | cons n qs ih =>
    exact (ih _ fun m hm => h m (List.mem_cons_of_mem _ hm)).trans
      (nodeAt_replaceAt_apart _ _ (h n List.mem_cons_self) _ _)

theorem nodeAt_replaceAll_below {t : Value} {qs : List Patch} (h : Applicable t qs) :
    ∀ n ∈ qs, ∀ s, nodeAt (replaceAll t qs) (n.path ++ s) = nodeAt n.value s := by
  induction qs generalizing t with
  | nil => simp
  | cons m qs ih =>
    intro n hn s
    rcases List.mem_cons.mp hn with rfl | hn
    · refine (nodeAt_replaceAll_apart qs _ _ fun k hk => ?_).trans
        (nodeAt_replaceAt_below _ (h.keys n List.mem_cons_self) _ _
          (h.resolves n List.mem_cons_self) s)
      exact (((List.pairwise_cons.mp h.apart).1 k hk).append s).symm
    · exact ih h.tail n hn s

theorem replaceAll_perm {t : Value} {qs rs : List Patch} (h : Applicable t qs)
    (hp : rs.Perm qs) : replaceAll t rs = replaceAll t qs := by
  refine hp.foldl_eq' (fun a ha b hb s => ?_) t
  by_cases hab : a = b
  · rw [hab]
  · refine replaceAt_comm _ _ ?_ _ _ _
    have key : ∀ {l : List Patch}, l.Pairwise (fun a b => Apart a.path b.path) →
        a ∈ l → b ∈ l → Apart a.path b.path := by
      intro l hl
      induction hl with
      | nil => simp
      | cons hx _ ih =>
        intro ha hb
        rcases List.mem_cons.mp ha with rfl | ha' <;> rcases List.mem_cons.mp hb with rfl | hb'
        · exact absurd rfl hab
        · exact hx _ hb'
        · exact (hx _ ha').symm
        · exact ih ha' hb'
    exact key h.apart (hp.mem_iff.mp ha) (hp.mem_iff.mp hb)

theorem Applicable.subPerm {t : Value} {qs patches : List Patch} (h : Applicable t patches)
    (hs : SubPerm qs patches) : Applicable t qs := by
  obtain ⟨l, hp, hsub⟩ := hs
  have hmem : ∀ n ∈ qs, n ∈ patches := fun n hn => hp.mem_iff.mp (hsub.subset hn)
  refine ⟨h.wf, ?_, fun n hn => h.keys n (hmem n hn), fun n hn => h.resolves n (hmem n hn),
    fun n hn => h.values n (hmem n hn)⟩
  exact List.Pairwise.sublist hsub ((hp.pairwise_iff fun h => h.symm).mpr h.apart)

/-- A frontier path is never a strict prefix of another. -/
theorem frontier_prefix_eq {md : Nat} {d v w : Value} {p q : Path} (hp : IsFrontier md d p v)
    (hq : IsFrontier md d q w) (h : p <+: q) : p = q := by
  obtain ⟨s, rfl⟩ := h
  cases s with
  | nil => simp
  | cons a s =>
    obtain ⟨u, hu, hne, hlt⟩ := hq.2.1 p (a :: s) rfl (by simp)
    rw [hp.1, Option.some.injEq] at hu
    subst hu
    rcases hp.2.2 with h | h
    · exact absurd hne h
    · omega

theorem wf_memberSkeleton_of (depth : Nat)
    (ih : ∀ d : Value, d.wf = true → (skeleton depth d).wf = true) (v : Value)
    (hv : v.wf = true) : (memberSkeleton depth v).wf = true := by
  cases v with
  | object ms => exact ih _ hv
  | _ => simp [memberSkeleton, placeholder, Value.wf, wfItems]

theorem wf_skeleton (depth : Nat) (d : Value) (hd : d.wf = true) :
    (skeleton depth d).wf = true := by
  induction depth generalizing d with
  | zero => simp [skeleton, Value.wf]
  | succ n ih =>
    cases d with
    | object ms =>
      have h := (wf_object _).mp hd
      rw [skeleton, skeletonMembers_eq, wf_object, List.map_map]
      refine ⟨h.1, fun m hm => ?_⟩
      obtain ⟨x, hx, rfl⟩ := List.mem_map.mp hm
      exact wf_memberSkeleton_of n ih _ (h.2 x hx)
    | _ => simp [skeleton, Value.wf, wfItems]

theorem keys_pruneMembers (paths : List Path) (ms : List (String × Value)) :
    ((pruneMembers paths ms).map Prod.fst).Sublist (ms.map Prod.fst) := by
  induction ms with
  | nil => simp [pruneMembers]
  | cons m ms ih =>
    obtain ⟨k, c⟩ := m
    simp only [pruneMembers]
    split
    · exact ih.cons _
    · exact ih.cons_cons _

theorem mem_pruneMembers {paths : List Path} {ms : List (String × Value)} {m : String × Value}
    (h : m ∈ pruneMembers paths ms) :
    ∃ c, (m.1, c) ∈ ms ∧ m.2 = prune (paths.filterMap (under m.1)) c := by
  induction ms with
  | nil => simp [pruneMembers] at h
  | cons x ms ih =>
    obtain ⟨k, c⟩ := x
    have tail : m ∈ pruneMembers paths ms →
        ∃ c', (m.1, c') ∈ (k, c) :: ms ∧ m.2 = prune (paths.filterMap (under m.1)) c' :=
      fun h => (ih h).imp fun _ h => ⟨List.mem_cons_of_mem _ h.1, h.2⟩
    simp only [pruneMembers] at h
    split at h
    · exact tail h
    · rcases List.mem_cons.mp h with rfl | h
      · exact ⟨c, List.mem_cons_self, rfl⟩
      · exact tail h

theorem wf_prune (t : Value) (ht : t.wf = true) (paths : List Path) :
    (prune paths t).wf = true := by
  cases hc : paths.contains [] with
  | true => rwa [prune_of_nil hc]
  | false =>
    cases t with
    | object ms =>
      have h := (wf_object _).mp ht
      simp only [prune, hc, Bool.false_eq_true, ite_false, wf_object]
      refine ⟨h.1.sublist (keys_pruneMembers _ _), fun m hm => ?_⟩
      obtain ⟨c, hcm, heq⟩ := mem_pruneMembers hm
      rw [heq]
      have : sizeOf c < sizeOf (Value.object ms) := by
        have := List.sizeOf_lt_of_mem hcm
        simp only [Prod.mk.sizeOf_spec, Value.object.sizeOf_spec] at this ⊢
        omega
      exact wf_prune c (h.2 _ hcm) _
    | _ => simp at hc; simp [prune, hc, Value.wf]
termination_by sizeOf t

theorem applicable_plan (prio : Path → Priority) (thr : Priority) (maxDepth : Nat) (d : Value)
    (hd : d.wf = true) :
    Applicable (plan prio thr maxDepth d).skeleton (plan prio thr maxDepth d).patches := by
  have front : ∀ n ∈ (plan prio thr maxDepth d).patches,
      IsFrontier (min maxDepth 64) d n.path n.value := fun n hn =>
    (mem_frontier _ _ hd _ _).mp ((mem_patches _ _ _ _ _).mp hn).1
  refine ⟨?_, ?_, ?_, fun n hn => isSome_planSkeleton _ _ _ _ hd n hn,
    fun n hn => wf_nodeAt hd (front n hn).1⟩
  · rw [skeleton_eq]
    split
    · exact wf_prune _ (wf_skeleton _ _ hd) _
    · exact wf_skeleton _ _ hd
  · have h := nodup_patches prio thr maxDepth d hd
    rw [List.Nodup, List.pairwise_map] at h
    refine h.imp_of_mem fun {a b} ha hb hne => ?_
    exact ⟨fun hc => hne (frontier_prefix_eq (front a ha) (front b hb) hc),
      fun hc => hne (frontier_prefix_eq (front b hb) (front a ha) hc).symm⟩
  · exact fun n hn => keysOnly_frontier _ _ _ _ ((mem_patches _ _ _ _ _).mp hn).1

/-- Frontier entries applied as replacements. -/
def replaceFrontier (t : Value) (entries : List (Path × Value)) : Value :=
  entries.foldl (fun s n => replaceAt s n.1 n.2) t

theorem replaceFrontier_under (k : String) (entries : List (Path × Value))
    (ms : List (String × Value)) :
    replaceFrontier (.object ms) (entries.map fun n => (.key k :: n.1, n.2)) =
      .object (ms.map fun m => (m.1, if m.1 = k then replaceFrontier m.2 entries else m.2)) := by
  induction entries generalizing ms with
  | nil => simp [replaceFrontier]
  | cons n entries ih =>
    simp only [replaceFrontier, List.map_cons, List.foldl_cons, replaceAt] at ih ⊢
    rw [ih, List.map_map]
    congr 1
    refine List.map_congr_left fun m _ => ?_
    by_cases h : m.1 = k <;> simp [h]

theorem replaceFrontier_members (depth : Nat)
    (ih : ∀ c : Value, c.wf = true →
      replaceFrontier (skeleton depth c) (frontier depth c) = c)
    (ms done : List (String × Value)) (hn : ((done ++ ms).map Prod.fst).Nodup)
    (hw : ∀ m ∈ ms, m.2.wf = true) :
    replaceFrontier (.object (done ++ skeletonMembers depth ms)) (frontierMembers depth ms) =
      .object (done ++ ms) := by
  induction ms generalizing done with
  | nil => simp [skeletonMembers, frontierMembers, replaceFrontier]
  | cons m ms ihm =>
    obtain ⟨k, c⟩ := m
    have hmember : replaceFrontier (memberSkeleton depth c) (frontier depth c) = c := by
      have hc := hw (k, c) List.mem_cons_self
      cases c with
      | object cs => exact ih _ hc
      | _ => cases depth <;> simp [frontier, replaceFrontier, replaceAt]
    have hn' := hn
    rw [List.map_append, List.map_cons, List.nodup_append, List.nodup_cons] at hn'
    obtain ⟨-, ⟨hknot, -⟩, hdisj⟩ := hn'
    have keep : ∀ (l : List (String × Value)), k ∉ l.map Prod.fst →
        l.map (fun m => (m.1, if m.1 = k then replaceFrontier m.2 (frontier depth c) else m.2))
          = l := by
      intro l hl
      refine (List.map_congr_left fun m hm => ?_).trans (List.map_id l)
      have : m.1 ≠ k := fun h => hl (List.mem_map.mpr ⟨m, hm, h⟩)
      simp [this]
    have hdone : k ∉ done.map Prod.fst := fun h => hdisj k h k List.mem_cons_self rfl
    have hrest : k ∉ (skeletonMembers depth ms).map Prod.fst := by
      simpa [skeletonMembers_eq, Function.comp_def] using hknot
    have step : replaceFrontier (.object (done ++ skeletonMembers depth ((k, c) :: ms)))
        ((frontier depth c).map fun n => (.key k :: n.1, n.2)) =
        .object ((done ++ [(k, c)]) ++ skeletonMembers depth ms) := by
      have hcons : skeletonMembers depth ((k, c) :: ms) =
          (k, memberSkeleton depth c) :: skeletonMembers depth ms := by
        simp [skeletonMembers_eq]
      rw [replaceFrontier_under, hcons, List.map_append, List.map_cons, keep _ hdone,
        keep _ hrest]
      simp [hmember]
    rw [frontierMembers, replaceFrontier, List.foldl_append]
    simp only [replaceFrontier] at step ⊢
    rw [step]
    have := ihm (done ++ [(k, c)]) (by simpa using hn)
      fun m hm => hw m (List.mem_cons_of_mem _ hm)
    simpa [replaceFrontier] using this

/-- Replacing every frontier node of the skeleton gives the document back. -/
theorem replaceFrontier_skeleton (depth : Nat) (d : Value) (hd : d.wf = true) :
    replaceFrontier (skeleton depth d) (frontier depth d) = d := by
  induction depth generalizing d with
  | zero => simp [frontier, replaceFrontier, replaceAt]
  | succ n ih =>
    rcases descend_or_leaf (n + 1) d with ⟨n', m, ms, hn, rfl⟩ | ⟨hf, -⟩
    · cases hn
      rw [frontier, skeleton]
      have h := (wf_object _).mp hd
      simpa using replaceFrontier_members n ih (m :: ms) [] (nodup_of_sorted h.1) h.2
    · simp [hf, replaceFrontier, replaceAt]

theorem replaceAll_nodes (prio : Path → Priority) (maxDepth : Nat) (d t : Value) :
    replaceAll t (nodes prio maxDepth d) = replaceFrontier t (frontier (min maxDepth 64) d) := by
  simp [replaceAll, nodes, replaceFrontier, List.foldl_map]

/-- Every node of a skeleton lies on the way to a frontier path or below one. -/
theorem skeleton_comparable (depth : Nat) (d : Value) (hd : d.wf = true) (q : Path)
    (h : (nodeAt (skeleton depth d) q).isSome = true) :
    ∃ p v, (p, v) ∈ frontier depth d ∧ (p <+: q ∨ q <+: p) := by
  induction depth generalizing d q with
  | zero => exact ⟨[], d, by simp [frontier], .inl List.nil_prefix⟩
  | succ n ih =>
    rcases descend_or_leaf (n + 1) d with ⟨n', m, ms, hn, rfl⟩ | ⟨hf, -⟩
    · cases hn
      have hwf := (wf_object _).mp hd
      have lift : ∀ k c, (k, c) ∈ m :: ms → ∀ p v, (p, v) ∈ frontier n c →
          (Segment.key k :: p, v) ∈ frontier (n + 1) (.object (m :: ms)) := by
        intro k c hm p v hp
        rw [frontier, mem_frontierMembers]
        exact ⟨k, c, p, rfl, hm, hp⟩
      have nonempty : ∀ c : Value, c.wf = true → ∃ p v, (p, v) ∈ frontier n c := by
        intro c hc
        obtain ⟨p, v, hp, -⟩ := ih c hc [] (by simp [nodeAt_nil])
        exact ⟨p, v, hp⟩
      cases q with
      | nil =>
        obtain ⟨p, v, hp⟩ := nonempty m.2 (hwf.2 m List.mem_cons_self)
        exact ⟨_, v, lift m.1 m.2 List.mem_cons_self p v hp, .inr List.nil_prefix⟩
      | cons a q =>
        cases a with
        | index i => simp [skeleton, nodeAt] at h
        | key k =>
          simp only [skeleton, skeletonMembers_eq, nodeAt, lookup_map_snd] at h
          cases hl : (m :: ms).lookup k with
          | none => simp [hl] at h
          | some c =>
            have hm := mem_of_lookup hl
            have hc := hwf.2 _ hm
            simp only [hl, Option.map_some, Option.bind_some] at h
            rcases descend_or_leaf n c with ⟨_, m', cs, -, rfl⟩ | ⟨hf, -⟩
            · obtain ⟨p, v, hp, hcmp⟩ := ih _ hc q h
              exact ⟨_, v, lift k _ hm p v hp, by simpa [List.cons_prefix_cons] using hcmp⟩
            · exact ⟨[.key k], c, lift k c hm [] c (by simp [hf]),
                .inl (by simp [List.cons_prefix_cons])⟩
    · exact ⟨[], d, by simp [hf], .inl List.nil_prefix⟩

/-- Every node of a pruned tree, apart from the root, lies on the way to a kept path or below
one. -/
theorem prune_comparable (q : Path) (paths : List Path) (t : Value)
    (h : (nodeAt (prune paths t) q).isSome = true) :
    q = [] ∨ ∃ p ∈ paths, p <+: q ∨ q <+: p := by
  induction q generalizing paths t with
  | nil => exact .inl rfl
  | cons a q ih =>
    refine .inr ?_
    cases hc : paths.contains [] with
    | true => exact ⟨[], by simpa using hc, .inl List.nil_prefix⟩
    | false =>
      cases t with
      | object ms =>
        simp only [prune, hc, Bool.false_eq_true, ite_false] at h
        cases a with
        | index i => simp [nodeAt] at h
        | key k =>
          simp only [nodeAt] at h
          cases hl : (pruneMembers paths ms).lookup k with
          | none => simp [hl] at h
          | some c' =>
            simp only [hl, Option.bind_some] at h
            have hm := mem_of_lookup hl
            have hne : paths.filterMap (under k) ≠ [] := by
              intro he
              have : ∀ l : List (String × Value), ∀ c, (k, c) ∉ pruneMembers paths l := by
                intro l
                induction l with
                | nil => simp [pruneMembers]
                | cons x l ihl =>
                  intro c
                  obtain ⟨j, w⟩ := x
                  simp only [pruneMembers]
                  split
                  · exact ihl c
                  · rename_i hj
                    intro hmem
                    rcases List.mem_cons.mp hmem with heq | hmem
                    · cases heq
                      simp [he] at hj
                    · exact ihl c hmem
              exact this _ _ hm
            obtain ⟨c, -, heq⟩ := mem_pruneMembers hm
            dsimp only at heq
            rw [heq] at h
            rcases ih _ c h with rfl | ⟨p, hp, hcmp⟩
            · obtain ⟨p, hp⟩ := List.exists_mem_of_ne_nil _ hne
              exact ⟨_, (mem_under _ _ _).mp hp,
                .inr (by simp [List.cons_prefix_cons])⟩
            · exact ⟨_, (mem_under _ _ _).mp hp, by simpa [List.cons_prefix_cons] using hcmp⟩
      | _ => simp at hc; simp [prune, hc, nodeAt] at h

/-- A node with a key path going on below it is a non-empty object. -/
theorem nonEmptyObject_of_below {r v : Value} {q s : Path} (hs : s ≠ []) (hk : KeysOnly s)
    (hq : nodeAt r q = some v) (h : (nodeAt r (q ++ s)).isSome = true) : NonEmptyObject v := by
  rw [nodeAt_append, hq, Option.bind_some] at h
  cases s with
  | nil => exact absurd rfl hs
  | cons a s =>
    obtain ⟨k, rfl⟩ := hk a List.mem_cons_self
    cases v <;> simp [nodeAt] at h
    rename_i ms
    cases ms with
    | nil => simp at h
    | cons m ms => exact ⟨m, ms, rfl⟩

end Pjs.Proofs.ReconstructAux
