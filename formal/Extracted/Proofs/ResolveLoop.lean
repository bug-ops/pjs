import Proofs.ResolveBody

open Aeneas Aeneas.Std Result ControlFlow
open pjson_rs
open pjson_rs_domain.value_objects.json_path (PathSegment)

namespace Pjs.Extracted.Proof

open Pjs.Extracted

theorem resolve_loop_spec :
    ∀ (n : Nat) (iter : core.slice.iter.Iter PathSegment)
      (K : serde_json.value.Value → serde_json.value.Value)
      (MK : Pjs.Model.Value → Pjs.Model.Value) (node : serde_json.value.Value)
      (mnode : Pjs.Model.Value),
    iter.slice.length - iter.i = n →
    (∀ x mx, Rel x mx → Rel (K x) (MK mx)) → Rel node mnode → mnode.wf = true →
    json_tree.resolve_mut_loop iter K node ⦃ r B =>
      match r with
      | .Ok p => ∃ mp, getAt mnode ((iter.slice.val.drop iter.i).map absSeg) = .ok mp ∧
          mp.wf = true ∧ Rel p mp ∧ B (.Ok p) = K node ∧
          ∀ y my m', Rel y my → Pjs.Model.set mnode ((iter.slice.val.drop iter.i).map absSeg) my = .ok m' →
            Rel (B (.Ok y)) (MK m')
      | .Err e => ∃ me, absErr e = some me ∧
          getAt mnode ((iter.slice.val.drop iter.i).map absSeg) = .error me ∧ B (.Err e) = K node ⦄ := by
  intro n
  induction n using Nat.strong_induction_on with
  | _ n ih =>
    intro iter K MK node mnode hn hK hrel hwf
    unfold json_tree.resolve_mut_loop
    unfold loop
    by_cases hi : iter.i < iter.slice.val.length
    swap
    · simp [json_tree.resolve_mut_loop.body, core.slice.iter.IteratorSliceIter.next, hi,
        List.drop_eq_nil_of_le (Nat.le_of_not_lt hi), getAt, Pjs.Model.set, WP.spec_ok]
      exact ⟨hwf, hrel, hK⟩
    · have hb := body_spec iter K MK node mnode hi _ rfl hK hrel hwf
      have hdrop : iter.slice.val.drop iter.i =
          iter.slice.val[iter.i]'hi :: iter.slice.val.drop (iter.i + 1) :=
        List.drop_eq_getElem_cons hi
      refine WP.spec_bind hb ?_
      intro r hr
      cases r with
      | done x =>
        obtain ⟨res, B⟩ := x
        obtain ⟨e, me, rfl, habs, hB, hget⟩ := hr
        simp only [WP.spec_ok]
        rw [hdrop]
        refine ⟨me, habs, hget _, hB⟩
      | cont x =>
        obtain ⟨iter1, K', child⟩ := x
        obtain ⟨rfl, mchild, F, hwfc, hrelc, hK', hrt, hq⟩ := hr
        have hlen : iter.slice.length = iter.slice.val.length := rfl
        have hlt : iter.slice.length - (iter.i + 1) < n := by omega
        have h := ih _ hlt ⟨iter.slice, iter.i + 1⟩ K' (fun m => MK (F m)) child mchild rfl hK'
          hrelc hwfc
        refine WP.spec_mono h ?_
        rintro ⟨r, B⟩ hpost
        simp only [WP.uncurry'] at hpost ⊢
        rw [hdrop, List.map_cons]
        cases r with
        | Ok p =>
          obtain ⟨mp, hget, hwp, hrp, hBp, hset⟩ := hpost
          refine ⟨mp, ?_, hwp, hrp, ?_, fun y my m' hy hm => ?_⟩
          · rw [(hq _).1]; exact hget
          · rw [hBp, hrt]
          · rw [(hq _).2 my] at hm
            cases hs : Pjs.Model.set mchild (List.map absSeg (List.drop (iter.i + 1) iter.slice.val)) my with
            | error e => rw [hs] at hm; simp [Except.map] at hm
            | ok m1 =>
              rw [hs] at hm
              simp only [Except.map, Except.ok.injEq] at hm
              subst hm
              exact hset y my m1 hy hs
        | Err e =>
          obtain ⟨me, habs, hget, hB⟩ := hpost
          exact ⟨me, habs, by rw [(hq _).1]; exact hget, by rw [hB, hrt]⟩

end Pjs.Extracted.Proof
