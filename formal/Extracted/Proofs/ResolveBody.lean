import Proofs.TrustedModelLemmas

open Aeneas Aeneas.Std Result ControlFlow
open pjson_rs
open pjson_rs_domain.value_objects.json_path (PathSegment)

namespace Pjs.Extracted.Proof

open Pjs.Extracted

theorem slice_set_opt_none {α : Type _} (s : Slice α) (i : Usize) : s.set_opt i none = s :=
  Slice.ext _ _ (by simp [Slice.set_opt, set_opt_none])

theorem vec_set_opt_some_self {α : Type _} (items : alloc.vec.Vec α) (idx : Usize) {c : α}
    (h : items.slice.val[idx.val]? = some c) :
    ({ slice := items.slice.set_opt idx (some c) } : alloc.vec.Vec α) = items :=
  alloc.vec.Vec.ext _ _ (by
    obtain ⟨hlt, rfl⟩ := List.getElem?_eq_some_iff.mp h
    simp [alloc.vec.Vec.val, Slice.set_opt, set_opt_some])

theorem body_spec (iter : core.slice.iter.Iter PathSegment)
    (K : serde_json.value.Value → serde_json.value.Value)
    (MK : Pjs.Model.Value → Pjs.Model.Value) (node : serde_json.value.Value)
    (mnode : Pjs.Model.Value) (hi : iter.i < iter.slice.val.length) (seg : PathSegment)
    (hseg : iter.slice.val[iter.i]'hi = seg)
    (hK : ∀ x mx, Rel x mx → Rel (K x) (MK mx)) (hrel : Rel node mnode)
    (hwf : mnode.wf = true) :
    json_tree.resolve_mut_loop.body iter K node ⦃ r =>
      match r with
      | .done (res, B) => ∃ e me, res = .Err e ∧ absErr e = some me ∧ B (.Err e) = K node ∧
          ∀ rest, getAt mnode (absSeg seg :: rest) = .error me
      | .cont (iter1, K', child) => iter1 = ⟨iter.slice, iter.i + 1⟩ ∧
          ∃ mchild F, mchild.wf = true ∧ Rel child mchild ∧
            (∀ x mx, Rel x mx → Rel (K' x) (MK (F mx))) ∧ K' child = K node ∧
            ∀ rest, getAt mnode (absSeg seg :: rest) = getAt mchild rest ∧
              ∀ my, Pjs.Model.set mnode (absSeg seg :: rest) my =
                (Pjs.Model.set mchild rest my).map F ⦄ := by
  have hn : core.slice.iter.IteratorSliceIter.next iter = ok (some seg, ⟨iter.slice, iter.i + 1⟩) := by
    simp [core.slice.iter.IteratorSliceIter.next, hi, ← hseg]
    rfl
  unfold json_tree.resolve_mut_loop.body
  rw [hn]
  cases node with
  | Null =>
    cases hrel
    cases seg <;> simp [WP.spec_ok, getAt, absErr, absSeg]
  | Bool b => cases hrel; cases seg <;> simp [WP.spec_ok, getAt, absErr, absSeg]
  | Number n => cases hrel; cases seg <;> simp [WP.spec_ok, getAt, absErr, absSeg]
  | String s => cases hrel; cases seg <;> simp [WP.spec_ok, getAt, absErr, absSeg]
  | Array items =>
    obtain ⟨ys, rfl, hys⟩ := rel_array hrel
    cases seg with
    | Key k => simp [WP.spec_ok, getAt, absErr, absSeg]
    | Index idx =>
      simp [alloc.vec.Vec.deref_mut, core.slice.Slice.get_mut, lift, absSeg]
      split
      next hg =>
        rw [WP.spec_ok]
        have hg' : ys[idx.val]? = none := forall₂_get_none hys hg
        have hlen : ys.length = items.val.length := hys.length_eq.symm
        refine ⟨_, rfl, Model.PatchError.indexOutOfBounds idx.val ys.length, ?_, ?_, fun rest => ?_⟩
        · simp [absErr, hlen]
        · simp [slice_set_opt_none]
        · simp [getAt, hg']
      next child hg =>
        simp only [WP.spec_ok]
        obtain ⟨mc, hmc, hrelc⟩ := forall₂_get hys hg
        have hwf' : Pjs.Model.wfItems ys = true := by simpa [Pjs.Model.Value.wf] using hwf
        refine ⟨trivial, mc, wf_get hwf' hmc, hrelc, fun m1 => .array (ys.set idx.val m1), ?_, ?_,
          fun rest => ⟨?_, fun my => ?_⟩⟩
        · intro x mx hx
          apply hK
          refine .array _ _ ?_
          simpa [alloc.vec.Vec.val, Slice.set_opt, set_opt_some] using forall₂_set hys hx idx.val
        · rw [vec_set_opt_some_self items idx hg]
        · simp [getAt, hmc]
        · exact set_index_some _ _ _ hmc
  | Object m =>
    obtain ⟨ys, rfl, hys⟩ := rel_object hrel
    obtain ⟨hsort, hwfm⟩ := wf_object hwf
    cases seg with
    | Index i => simp [WP.spec_ok, getAt, absErr, absSeg]
    | Key key =>
      have hlk := pairRel_lookup (k := key) hys
      rcases hl : m.entries.lookup key with _ | c
      · rw [hl] at hlk
        have hl' : ys.lookup key = none := by
          rcases h2 : ys.lookup key with _ | mc <;> simp_all
        simp [WP.spec_ok, get_mut_none _ _ hl, absSeg, hl', getAt, absErr,
          alloc.string.String.Insts.CoreCloneClone.clone]
      · rw [hl] at hlk
        obtain ⟨mc, hmc⟩ : ∃ mc, ys.lookup key = some mc := by
          rcases h2 : ys.lookup key with _ | mc <;> simp_all
        rw [hmc] at hlk
        have hsorte : Sorted m.entries := by
          rw [sorted_iff_map, pairRel_keys hys, ← sorted_iff_map]
          exact hsort
        simp [WP.spec_ok, get_mut_some _ _ hl, absSeg]
        refine ⟨mc, wf_lookup hwfm hmc, hlk, fun m1 => .object (Pjs.Model.insertMember key m1 ys),
          ?_, ?_, fun rest => ⟨?_, fun my => ?_⟩⟩
        · intro x mx hx
          apply hK
          show Rel _ (.object (Pjs.Model.insertMember key mx ys))
          rw [insertMember_eq_ins, ins_eq_map mx hsort hmc]
          exact rel_object_mk (pairRel_replace hys key hx)
        · have hid : m.entries.map (fun e => if e.1 = key then (e.1, c) else e) = m.entries := by
            rw [List.map_congr_left (g := id)]
            · exact List.map_id _
            · intro e he
              by_cases hek : e.1 = key
              · have := sorted_key_inj hsorte he (lookup_mem hl) hek
                simp [hek, ← this]
              · simp [hek]
          rw [hid]
        · simp [getAt, hmc]
        · exact set_key_some _ _ _ hmc

end Pjs.Extracted.Proof
