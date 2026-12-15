import Proofs.ResolveLoop
import Proofs.ResolveBody

/-! Proof of the L3 statement `setRefines`. -/

open Aeneas Aeneas.Std Result
open pjson_rs
open pjson_rs_domain.value_objects.json_path (PathSegment)

namespace Pjs.Extracted

open Pjs.Extracted.Proof

theorem applyLast_key_other {mp : Pjs.Model.Value} (h : ∀ m, mp ≠ .object m) (k : String)
    (v : Pjs.Model.Value) : applyLast mp (.key k) v = .error .expectedObject := by
  cases mp <;> simp_all [applyLast]

theorem applyLast_index_other {mp : Pjs.Model.Value} (h : ∀ m, mp ≠ .array m) (i : Nat)
    (v : Pjs.Model.Value) : applyLast mp (.index i) v = .error .expectedArray := by
  cases mp <;> simp_all [applyLast]

theorem set_refines : setRefines := by
  intro s v ms mv path hws hwv hs hv
  unfold json_tree.set
  cases hlast : path.val.getLast? with
  | none =>
    have hnil : path.val = [] := List.getLast?_eq_none_iff.mp hlast
    simp [core.slice.Slice.split_last, WP.spec_ok, hnil, Pjs.Model.set, hv]
  | some last =>
    have hpath : path.val.dropLast ++ [last] = path.val := List.dropLast_append_getLast? _ hlast
    simp only [core.slice.Slice.split_last, hlast, Aeneas.Std.bind_ok]
    unfold json_tree.resolve_mut
    simp only [SharedSlice.Insts.CoreIterTraitsCollectIntoIteratorSharedIter.into_iter, Aeneas.Std.bind_ok]
    refine WP.spec_bind (resolve_loop_spec _ _ (fun x => x) (fun x => x) s ms rfl
      (fun _ _ h => h) hs hws) ?_
    rintro ⟨r, B⟩ hpost
    simp only [WP.uncurry', List.drop_zero, Slice.from_val] at hpost
    have hP : path.val.map absSeg = path.val.dropLast.map absSeg ++ [absSeg last] := by
      conv_lhs => rw [← hpath]
      simp
    cases r with
    | Err e =>
      obtain ⟨me, habs, hget, hB⟩ := hpost
      refine (WP.spec_ok _).mpr ?_
      refine ⟨me, habs, ?_, hB⟩
      rw [hP, set_append, hget]
      rfl
    | Ok parent =>
      obtain ⟨mp, hget, hwp, hrp, hB, hset⟩ := hpost
      have hsa : Pjs.Model.set ms (path.val.map absSeg) mv =
          (applyLast mp (absSeg last) mv).bind
            (fun np => Pjs.Model.set ms (path.val.dropLast.map absSeg) np) := by
        rw [hP, set_append, hget]
        rfl
      have htot := fun np => set_of_getAt np _ ms mp hget
      cases parent with
      | Null | Bool _ | Number _ | String _ =>
        have hno : (∀ m, mp ≠ .object m) ∧ (∀ m, mp ≠ .array m) := by
          cases hrp
          simp
        cases last with
        | Key k =>
          refine (WP.spec_ok _).mpr ⟨_, rfl, ?_, hB⟩
          simp only [absSeg] at hsa
          rw [hsa, applyLast_key_other hno.1]; rfl
        | Index i =>
          refine (WP.spec_ok _).mpr ⟨_, rfl, ?_, hB⟩
          simp only [absSeg] at hsa
          rw [hsa, applyLast_index_other hno.2]; rfl
      | Array items =>
        obtain ⟨ys, rfl, hys⟩ := rel_array hrp
        cases last with
        | Key k =>
          refine (WP.spec_ok _).mpr ⟨_, rfl, ?_, hB⟩
          simp only [absSeg] at hsa
          rw [hsa]; rfl
        | Index idx =>
          simp [alloc.vec.Vec.deref_mut, core.slice.Slice.get_mut, lift]
          split
          next hg =>
            have hg' : ys[idx.val]? = none := forall₂_get_none hys hg
            have hlen : ys.length = items.val.length := hys.length_eq.symm
            have hge : ys.length ≤ idx.val := List.getElem?_eq_none_iff.mp hg'
            refine (WP.spec_ok _).mpr ⟨Model.PatchError.indexOutOfBounds idx.val ys.length, ?_, ?_, ?_⟩
            · simp [absErr, hlen]
            · simp only [absSeg] at hsa
              rw [hsa]
              simp [applyLast, Nat.not_lt.mpr hge]
              rfl
            · rw [slice_set_opt_none]
              exact hB
          next c hg =>
            have hlen : ys.length = items.val.length := hys.length_eq.symm
            have hlt : idx.val < ys.length := by
              have h2 : idx.val < items.val.length := (List.getElem?_eq_some_iff.mp hg).1
              omega
            obtain ⟨m1, hm1⟩ := htot (.array (ys.set idx.val mv))
            have hmodel : Pjs.Model.set ms (List.map absSeg path.val) mv = .ok m1 := by
              simp only [absSeg] at hsa
              rw [hsa]
              simp only [applyLast, hlt, ↓reduceIte]
              exact hm1
            refine (WP.spec_ok _).mpr ⟨m1, hmodel, ?_⟩
            refine hset _ (.array (ys.set idx.val mv)) m1 (.array _ _ ?_) hm1
            simpa [alloc.vec.Vec.val, Slice.set_opt, set_opt_some] using forall₂_set hys hv idx.val
      | Object m =>
        obtain ⟨ys, rfl, hys⟩ := rel_object hrp
        cases last with
        | Index idx =>
          refine (WP.spec_ok _).mpr ⟨_, rfl, ?_, hB⟩
          simp only [absSeg] at hsa
          rw [hsa, applyLast_index_other (by simp)]; rfl
        | Key key =>
          have hsorte : Sorted m.entries := by
            rw [sorted_iff_map, pairRel_keys hys, ← sorted_iff_map]
            exact (wf_object hwp).1
          obtain ⟨m1, hm1⟩ := htot (.object (Pjs.Model.insertMember key mv ys))
          have hmodel : Pjs.Model.set ms (List.map absSeg path.val) mv = .ok m1 := by
            simp only [absSeg] at hsa
            rw [hsa]
            simp only [applyLast]
            exact hm1
          simp [alloc.string.String.Insts.CoreCloneClone.clone, insert_ok _ _ _ hsorte]
          refine ⟨m1, hmodel, ?_⟩
          refine hset _ (.object (Pjs.Model.insertMember key mv ys)) m1 ?_ hm1
          rw [insertMember_eq_ins]
          exact rel_object_mk (pairRel_ins hys key hv)

end Pjs.Extracted
