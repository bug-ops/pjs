import Spec.SetRefines

/-!
# Non-vacuity witnesses of `setRefines`

On one concrete state the premises hold and the model reaches both outcomes (`model_*`), and the
extracted code computes the expected result (`code_*`).
-/

open Aeneas Aeneas.Std Result
open pjson_rs
open pjson_rs_domain.value_objects.json_path (PathSegment)

namespace Pjs.Extracted

private def state : serde_json.value.Value := .Object ⟨[("a", .Null)]⟩
private def modelState : Pjs.Model.Value := .object [("a", .null)]
private def okPath : Slice PathSegment := Slice.from [.Key "b"] (by simp; scalar_tac)
private def errPath : Slice PathSegment := Slice.from [.Key "x", .Key "y"] (by simp; scalar_tac)

/-- The premises of `setRefines` are satisfiable. -/
theorem premises_witness :
    modelState.wf = true ∧ Pjs.Model.Value.null.wf = true ∧ Rel state modelState ∧
      Rel .Null .null := by
  refine ⟨?_, ?_, .object _ _ rfl (.cons .null .nil), .null⟩ <;>
    simp [modelState, Pjs.Model.Value.wf, Pjs.Model.wfMembers, Pjs.Model.strictlySorted]

/-- The model reaches `Ok`: a key is inserted into an object. -/
theorem model_ok_witness :
    Pjs.Model.set modelState (okPath.val.map absSeg) .null =
      .ok (.object [("a", .null), ("b", .null)]) := by
  have lt : ¬("b" : String) < "a" := by decide
  simp [modelState, okPath, absSeg, Pjs.Model.set, Pjs.Model.insertMember, lt]

/-- The model reaches `Err`: a missing key on the way to the parent. -/
theorem model_err_witness :
    Pjs.Model.set modelState (errPath.val.map absSeg) .null = .error (.keyNotFound "x") := by
  simp [modelState, errPath, absSeg, Pjs.Model.set, List.lookup]

/-- The extracted code computes the `Ok` outcome of `model_ok_witness`. -/
theorem code_ok_witness :
    json_tree.set state okPath .Null ⦃ r s' =>
      r = .Ok () ∧ s' = .Object ⟨[("a", .Null), ("b", .Null)]⟩ ⦄ := by
  have h : okPath.val = [.Key "b"] := Slice.from_val _ _
  unfold json_tree.set json_tree.resolve_mut json_tree.resolve_mut_loop
  unfold loop
  simp [h, state, core.slice.Slice.split_last, json_tree.resolve_mut_loop.body,
    SharedSlice.Insts.CoreIterTraitsCollectIntoIteratorSharedIter.into_iter,
    core.slice.iter.IteratorSliceIter.next, serde_json.map.MapStringValue.insert]
  simp [alloc.string.String.Insts.CoreCloneClone.clone]

/-- The extracted code computes the `Err` outcome of `model_err_witness` and keeps the state. -/
theorem code_err_witness :
    json_tree.set state errPath .Null ⦃ r s' =>
      r = .Err (.KeyNotFound "x") ∧ s' = state ⦄ := by
  have h : errPath.val = [.Key "x", .Key "y"] := Slice.from_val _ _
  have parent : ∀ (bound : [PathSegment.Key "x"].length ≤ Usize.max) valid,
      (Slice.from [PathSegment.Key "x"] bound)[0]'valid = .Key "x" := by
    intro bound valid
    change (Slice.from [PathSegment.Key "x"] bound).val[0]'valid = _
    simp
  unfold json_tree.set json_tree.resolve_mut json_tree.resolve_mut_loop
  unfold loop
  simp [h, state, core.slice.Slice.split_last, json_tree.resolve_mut_loop.body,
    SharedSlice.Insts.CoreIterTraitsCollectIntoIteratorSharedIter.into_iter,
    core.slice.iter.IteratorSliceIter.next, serde_json.map.MapStringValue.get_mut, findKey,
    core.borrow.Borrow.Blanket, core.borrow.Borrow.Blanket.borrow,
    alloc.string.String.Insts.CoreCmpOrd, alloc.string.String.Insts.CoreCmpOrd.cmp]
  erw [parent]
  simp [alloc.string.String.Insts.CoreCloneClone.clone]

end Pjs.Extracted
