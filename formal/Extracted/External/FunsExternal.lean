module
public import Aeneas
public import Generated.Types
@[expose] public section
open Aeneas Aeneas.Std Result ControlFlow Error
open pjson_rs

/-! TRUSTED models of the external functions of `json_tree::set`; nothing checks them against the
Rust code. Each states the documented contract, not the algorithm of `Pjs.Model`: an ordered finite
map (`BTreeMap`), byte-order string comparison, slice split. -/

@[rust_fun "core::slice::{[@T]}::split_last"]
def core.slice.Slice.split_last {T : Type _} (s : Slice T) : Result (Option (T × (Slice T))) :=
  match s.val.getLast? with
  | none => ok none
  | some x => ok (some (x, Slice.from s.val.dropLast (by
      have hp := s.property
      simp [List.length_dropLast]; omega)))

@[rust_fun "alloc::string::{core::cmp::PartialEq<alloc::string::String, alloc::string::String>}::eq"]
def alloc.string.String.Insts.CoreCmpPartialEqString.eq (a b : String) : Result Bool :=
  ok (decide (a = b))

@[rust_fun "alloc::string::{core::cmp::PartialOrd<alloc::string::String, alloc::string::String>}::partial_cmp"]
def alloc.string.String.Insts.CoreCmpPartialOrdString.partial_cmp (a b : String) :
    Result (Option Ordering) := ok (some (compare a b))

@[rust_fun "alloc::string::{core::cmp::Ord for alloc::string::String}::cmp"]
def alloc.string.String.Insts.CoreCmpOrd.cmp (a b : String) : Result Ordering := ok (compare a b)

@[rust_fun "alloc::string::{core::clone::Clone<alloc::string::String>}::clone"]
def alloc.string.String.Insts.CoreCloneClone.clone (s : String) : Result String := ok s

@[rust_fun "alloc::string::{core::hash::Hash<alloc::string::String>}::hash"]
def alloc.string.String.Insts.CoreHashHash.hash {H : Type _} (_ : core.hash.Hasher H)
    (_ : String) (h : H) : Result H := ok h

/-- The first binding whose key compares equal to `q`. -/
def findKey {Q : Type _} (b : core.borrow.Borrow String Q) (o : core.cmp.Ord Q) (q : Q) :
    List (String × serde_json.value.Value) → Result (Option String)
  | [] => ok none
  | (k, _) :: rest => do
    let kq ← b.borrow k
    let c ← o.cmp kq q
    if c = .eq then ok (some k) else findKey b o q rest

/-- `get_mut`: the value bound to the key; writing back rebinds that key only. -/
@[rust_fun "serde_json::map::{serde_json::map::Map<alloc::string::String, serde_json::value::Value>}::get_mut"]
def serde_json.map.MapStringValue.get_mut
  {Q : Type _} (b : core.borrow.Borrow String Q)
  (o : core.cmp.Ord Q) (_ : core.cmp.Eq Q) (_ : core.hash.Hash Q)
  (m : serde_json.map.Map String serde_json.value.Value) (q : Q) :
  Result ((Option serde_json.value.Value) × (Option serde_json.value.Value →
    serde_json.map.Map String serde_json.value.Value)) := do
  let found ← findKey b o q m.entries
  match found.bind (m.entries.lookup ·) , found with
  | some v, some k => ok (some v, fun
      | some v' => ⟨m.entries.map fun e => if e.1 = k then (e.1, v') else e⟩
      | none => m)
  | _, _ => ok (none, fun _ => m)

/-- `insert`: the old binding of the key is returned and replaced; bindings stay in key order. -/
@[rust_fun "serde_json::map::{serde_json::map::Map<alloc::string::String, serde_json::value::Value>}::insert"]
def serde_json.map.MapStringValue.insert
  (m : serde_json.map.Map String serde_json.value.Value) (key : String)
  (value : serde_json.value.Value) :
  Result ((Option serde_json.value.Value) × (serde_json.map.Map String serde_json.value.Value)) :=
  let old := m.entries.lookup key
  let entries := ((key, value) :: m.entries.filter (fun e => e.1 ≠ key)).mergeSort
    (fun a b => !decide (b.1 < a.1))
  ok (old, ⟨entries⟩)
