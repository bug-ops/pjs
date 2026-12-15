import Proofs.RelObject

open Aeneas Aeneas.Std Result
open pjson_rs

namespace Pjs.Extracted.Proof

open Pjs.Extracted

theorem findKey_str (q : String) :
    ∀ es : List (String × serde_json.value.Value),
      findKey (core.borrow.Borrow.Blanket String) alloc.string.String.Insts.CoreCmpOrd q es =
        ok (if (es.lookup q).isSome then some q else none)
  | [] => by simp [findKey, List.lookup]
  | (k, w) :: rest => by
    by_cases h : k = q
    · subst h
      simp [findKey, core.borrow.Borrow.Blanket, core.borrow.Borrow.Blanket.borrow,
        alloc.string.String.Insts.CoreCmpOrd, alloc.string.String.Insts.CoreCmpOrd.cmp,
        List.lookup]
    · have h' : ¬ q = k := fun e => h e.symm
      have hl : List.lookup q ((k, w) :: rest) = List.lookup q rest := by
        have hb : (q == k) = false := beq_false_of_ne h'
        show (match (q == k) with | true => some w | false => List.lookup q rest) = _
        rw [hb]
      rw [hl]
      simp [findKey, core.borrow.Borrow.Blanket, core.borrow.Borrow.Blanket.borrow,
        alloc.string.String.Insts.CoreCmpOrd, alloc.string.String.Insts.CoreCmpOrd.cmp,
        h, findKey_str q rest]

theorem get_mut_some (m : serde_json.map.Map String serde_json.value.Value) (key : String)
    {c : serde_json.value.Value} (h : m.entries.lookup key = some c) :
    serde_json.map.MapStringValue.get_mut (core.borrow.Borrow.Blanket String)
        alloc.string.String.Insts.CoreCmpOrd alloc.string.String.Insts.CoreCmpEq
        alloc.string.String.Insts.CoreHashHash m key =
      ok (some c, fun
        | some v' => ⟨m.entries.map fun e => if e.1 = key then (e.1, v') else e⟩
        | none => m) := by
  simp [serde_json.map.MapStringValue.get_mut, findKey_str, h]
  rfl

theorem get_mut_none (m : serde_json.map.Map String serde_json.value.Value) (key : String)
    (h : m.entries.lookup key = none) :
    serde_json.map.MapStringValue.get_mut (core.borrow.Borrow.Blanket String)
        alloc.string.String.Insts.CoreCmpOrd alloc.string.String.Insts.CoreCmpEq
        alloc.string.String.Insts.CoreHashHash m key = ok (none, fun _ => m) := by
  simp [serde_json.map.MapStringValue.get_mut, findKey_str, h]

theorem insert_ok (m : serde_json.map.Map String serde_json.value.Value) (key : String)
    (v : serde_json.value.Value) (hs : Sorted m.entries) :
    serde_json.map.MapStringValue.insert m key v =
      ok (m.entries.lookup key, ⟨ins key v m.entries⟩) := by
  simp only [serde_json.map.MapStringValue.insert]
  rw [mergeSort_ins key v hs]

end Pjs.Extracted.Proof
