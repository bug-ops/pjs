module
public import Aeneas
@[expose] public section
open Aeneas Aeneas.Std Result ControlFlow Error

/-! TRUSTED models of the external types of `json_tree::set`; nothing checks them against the Rust
code. -/

/-- TRUSTED: `serde_json::Map` (BTreeMap, no `preserve_order`) as its bindings in key order. -/
@[rust_type "serde_json::map::Map"]
structure serde_json.map.Map (K : Type _) (V : Type _) where
  entries : List (K × V)

/-- TRUSTED: a number is its rendering (FR-082-001). -/
@[rust_type "serde_json::number::Number"]
structure serde_json.number.Number where
  token : String
