/-!
# JSON value model (FR-082-001)

Objects are member lists sorted by key with unique keys (`Value.wf`), so `=` on values is protocol
equality. Numbers are their `serde_json` rendering and are never reinterpreted.
-/

namespace Pjs.Model

/-- A JSON value. -/
inductive Value where
  | null
  | bool (value : Bool)
  | number (token : String)
  | string (value : String)
  | array (items : List Value)
  | object (members : List (String × Value))
  deriving Inhabited, BEq, Repr

/-- Whether a number token denotes a float rather than an integer. -/
def isFloatToken (token : String) : Bool :=
  token.toList.any fun c => c == '.' || c == 'e' || c == 'E'

/-- Keys in strictly ascending order; `String` order by code point equals UTF-8 byte order. -/
def strictlySorted : List String → Bool
  | a :: b :: rest => decide (a < b) && strictlySorted (b :: rest)
  | _ => true

mutual

/-- Every object in the value has strictly ascending, hence unique, keys. -/
def Value.wf : Value → Bool
  | .array items => wfItems items
  | .object members => strictlySorted (members.map Prod.fst) && wfMembers members
  | _ => true

/-- `Value.wf` on every array item. -/
def wfItems : List Value → Bool
  | [] => true
  | v :: rest => v.wf && wfItems rest

/-- `Value.wf` on every object member value. -/
def wfMembers : List (String × Value) → Bool
  | [] => true
  | (_, v) :: rest => v.wf && wfMembers rest

end

end Pjs.Model
