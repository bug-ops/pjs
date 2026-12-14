/-!
# Path text form (FR-042-011, FR-042-014)

`path = "$" *( "." plain / "[" index "]" / "[" quoted "]" )`. `idxMax` is the largest native index
of the target.
-/

namespace Pjs.Model

/-- One step of a path. -/
inductive Segment where
  | key (name : String)
  | index (n : Nat)
  deriving Inhabited, DecidableEq, Repr

/-- A path from the root; the root itself is `[]`. -/
abbrev Path := List Segment

/-- Why a text is not a path. -/
inductive ParseError where
  | invalidPath
  deriving Inhabited, DecidableEq, Repr

/-- Every index of the path fits the native index type. -/
def wfIdx (idxMax : Nat) (p : Path) : Bool :=
  p.all fun
    | .key _ => true
    | .index n => decide (n ≤ idxMax)

/-- A key that is written as `.key`: non-empty, without `.`, `[`, `]`. -/
def isPlainKey (key : List Char) : Bool :=
  !key.isEmpty && !key.any fun c => c == '.' || c == '[' || c == ']'

/-- Lowercase hexadecimal digit of `n < 16`. -/
def hexDigit (n : Nat) : Char :=
  if n < 10 then Char.ofNat ('0'.toNat + n) else Char.ofNat ('a'.toNat + (n - 10))

/-- Value of a hexadecimal digit of either case. -/
def hexValue (c : Char) : Option Nat :=
  if c.isDigit then some (c.toNat - '0'.toNat)
  else if 'a' ≤ c ∧ c ≤ 'f' then some (c.toNat - 'a'.toNat + 10)
  else if 'A' ≤ c ∧ c ≤ 'F' then some (c.toNat - 'A'.toNat + 10)
  else none

/-- The canonical `serde_json` escaping of one character (FR-042-011 table). -/
def escapeChar (c : Char) : List Char :=
  if c = '"' then ['\\', '"']
  else if c = '\\' then ['\\', '\\']
  else if c = '\x08' then ['\\', 'b']
  else if c = '\t' then ['\\', 't']
  else if c = '\n' then ['\\', 'n']
  else if c = '\x0c' then ['\\', 'f']
  else if c = '\r' then ['\\', 'r']
  else if c.toNat < 0x20 then
    ['\\', 'u', '0', '0', hexDigit (c.toNat / 16), hexDigit (c.toNat % 16)]
  else [c]

/-- The text of one segment. -/
def renderSegment : Segment → List Char
  | .key name =>
    if isPlainKey name.toList then '.' :: name.toList
    else '[' :: '"' :: (name.toList.flatMap escapeChar ++ ['"', ']'])
  | .index n => '[' :: (toString n).toList ++ [']']

/-- The text form of a path. -/
def render (p : Path) : String :=
  String.ofList ('$' :: p.flatMap renderSegment)

/-- The character written as `\e` for a two-character escape `e`. -/
def shortEscape : Char → Option Char
  | '"' => some '"'
  | '\\' => some '\\'
  | 'b' => some '\x08'
  | 't' => some '\t'
  | 'n' => some '\n'
  | 'f' => some '\x0c'
  | 'r' => some '\r'
  | _ => none

/-- The character of a `\u00hl` escape, only when that is its canonical spelling. -/
def unicodeEscape (h l : Char) : Option Char := do
  let high ← hexValue h
  let low ← hexValue l
  let c := Char.ofNat (16 * high + low)
  if escapeChar c = ['\\', 'u', '0', '0', h, l] then some c else none

/-- Decodes a canonical string literal after its opening quote: the key and the text after the
closing quote. -/
def decodeQuoted : List Char → Option (List Char × List Char)
  | '"' :: rest => some ([], rest)
  | '\\' :: 'u' :: '0' :: '0' :: h :: l :: rest => do
    let c ← unicodeEscape h l
    let (key, after) ← decodeQuoted rest
    some (c :: key, after)
  | '\\' :: e :: rest => do
    let c ← shortEscape e
    let (key, after) ← decodeQuoted rest
    some (c :: key, after)
  | c :: rest =>
    if c = '\\' ∨ c.toNat < 0x20 then none
    else do
      let (key, after) ← decodeQuoted rest
      some (c :: key, after)
  | [] => none

/-- The number spelled by decimal digits. -/
def decimalValue (digits : List Char) : Nat :=
  digits.foldl (fun acc c => 10 * acc + (c.toNat - '0'.toNat)) 0

/-- A canonical decimal index (`0` or no leading zero) not above `idxMax`. -/
def parseIndex (idxMax : Nat) (digits : List Char) : Option Nat :=
  let canonical := !digits.isEmpty && digits.all Char.isDigit
    && (digits == ['0'] || digits.head? != some '0')
  if canonical && decide (decimalValue digits ≤ idxMax) then some (decimalValue digits) else none

/-- Reads one segment off the front of the text. -/
def parseSegment (idxMax : Nat) : List Char → Option (Segment × List Char)
  | '.' :: body =>
    let stop : Char → Bool := fun c => c != '.' && c != '['
    let key := body.takeWhile stop
    if isPlainKey key then some (.key (String.ofList key), body.dropWhile stop) else none
  | '[' :: '"' :: body =>
    match decodeQuoted body with
    | some (key, ']' :: rest) =>
      if isPlainKey key then none else some (.key (String.ofList key), rest)
    | _ => none
  | '[' :: body =>
    match body.dropWhile (· != ']') with
    | ']' :: rest => (parseIndex idxMax (body.takeWhile (· != ']'))).map (.index ·, rest)
    | _ => none
  | _ => none

/-- Reads segments until the text is exhausted. -/
def parseSegments (idxMax : Nat) (text : List Char) : Except ParseError Path :=
  if text.isEmpty then .ok []
  else
    match parseSegment idxMax text with
    | none => .error .invalidPath
    | some (segment, rest) =>
      -- Always true; the check only discharges termination.
      if _h : rest.length < text.length then
        (parseSegments idxMax rest).map (segment :: ·)
      else .error .invalidPath
termination_by text.length

/-- Parses the text form of a path. -/
def parse (idxMax : Nat) (text : String) : Except ParseError Path :=
  match text.toList with
  | '$' :: rest => parseSegments idxMax rest
  | _ => .error .invalidPath

end Pjs.Model
