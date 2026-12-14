import Pjs.Spec.Path

/-! # Proofs of `Pjs.Spec.Path` -/

namespace Pjs.Proofs
open Pjs.Model

/-! ## Decimal indices -/

private theorem digitChar_eq_ofNat : ∀ k < 10, Nat.digitChar k = Char.ofNat (48 + k) := by
  decide

private theorem digit_spec {c : Char} (h : c.isDigit) :
    c.toNat - 48 < 10 ∧ Nat.digitChar (c.toNat - 48) = c := by
  have hb : 48 ≤ c.toNat ∧ c.toNat ≤ 57 := by
    simp [Char.isDigit, UInt32.le_iff_toNat_le] at h
    exact h
  refine ⟨by omega, ?_⟩
  rw [digitChar_eq_ofNat _ (by omega), show 48 + (c.toNat - 48) = c.toNat by omega,
    Char.ofNat_toNat]

private theorem decimalValue_eq (ds : List Char) : decimalValue ds = Nat.ofDigitChars 10 ds 0 := by
  rw [Nat.ofDigitChars_eq_foldl]
  rfl

private theorem decimalValue_concat (ds : List Char) (c : Char) :
    decimalValue (ds ++ [c]) = 10 * decimalValue ds + (c.toNat - 48) := by
  simp [decimalValue, List.foldl_append]

private theorem toDigits_decimalValue_reverse (r : List Char) (hne : r ≠ [])
    (hd : ∀ c ∈ r, c.isDigit) (h0 : r.reverse.head? ≠ some '0') :
    Nat.toDigits 10 (decimalValue r.reverse) = r.reverse ∧ 0 < decimalValue r.reverse := by
  induction r with
  | nil => exact absurd rfl hne
  | cons c r ih =>
    have ⟨hlt, hc⟩ := digit_spec (hd c (by simp))
    rw [List.reverse_cons, decimalValue_concat]
    by_cases hr : r = []
    · subst hr
      have hpos : 0 < c.toNat - 48 := by
        apply Nat.pos_of_ne_zero
        intro hz
        rw [hz] at hc
        subst hc
        exact h0 rfl
      refine ⟨?_, by omega⟩
      rw [show 10 * decimalValue [].reverse + (c.toNat - 48) = c.toNat - 48 by
        simp [decimalValue], Nat.toDigits_of_lt_base hlt, hc]
      rfl
    · have h0' : r.reverse.head? ≠ some '0' := by
        rw [List.reverse_cons, List.head?_append] at h0
        intro e
        rw [e] at h0
        exact h0 rfl
      have ⟨hds, hpos⟩ := ih hr (fun x hx => hd x (List.mem_cons_of_mem _ hx)) h0'
      refine ⟨?_, by omega⟩
      rw [← Nat.toDigits_append_toDigits (by omega) hpos hlt, hds,
        Nat.toDigits_of_lt_base hlt, hc]

private theorem parseIndex_some {idxMax n : Nat} {ds : List Char}
    (h : parseIndex idxMax ds = some n) : (toString n).toList = ds ∧ n ≤ idxMax := by
  simp only [parseIndex] at h
  split at h
  case isFalse => cases h
  case isTrue hc =>
    cases h
    simp only [Bool.and_eq_true, Bool.or_eq_true, Bool.not_eq_true', List.isEmpty_eq_false_iff,
      List.all_eq_true, beq_iff_eq, bne_iff_ne, decide_eq_true_eq] at hc
    obtain ⟨⟨⟨hne, hd⟩, h0⟩, hle⟩ := hc
    refine ⟨?_, hle⟩
    rw [Nat.toString_eq_ofList_toDigits, String.toList_ofList]
    rcases h0 with h0 | h0
    · subst h0
      rfl
    · have := toDigits_decimalValue_reverse ds.reverse (by simpa using hne)
        (by simpa using hd) (by simpa using h0)
      simpa using this.1

private theorem parseIndex_toString {idxMax n : Nat} (hn : n ≤ idxMax) :
    parseIndex idxMax (Nat.toDigits 10 n) = some n := by
  have hval : decimalValue (Nat.toDigits 10 n) = n := by
    rw [decimalValue_eq, Nat.ofDigitChars_ten_toDigits]
  have hd : (Nat.toDigits 10 n).all Char.isDigit = true :=
    List.all_eq_true.2 fun c hc => Nat.isDigit_of_mem_toDigits (by omega) (by omega) hc
  have h0 : (Nat.toDigits 10 n == ['0'] || (Nat.toDigits 10 n).head? != some '0') = true := by
    by_cases hz : n = 0
    · subst hz
      rfl
    · have : (Nat.toDigits 10 n).head? ≠ some '0' := by
        intro hh
        obtain ⟨tl, htl⟩ := List.head?_eq_some_iff.1 hh
        -- a leading zero does not change the value, so the digits of `n` would be shorter
        have htlv : Nat.ofDigitChars 10 tl 0 = n := by
          rw [decimalValue_eq, htl, Nat.ofDigitChars_cons] at hval
          simpa using hval
        have hlen : (Nat.toDigits 10 n).length ≤ tl.length := by
          have htlne : tl ≠ [] := by
            intro e
            subst e
            simp at htlv
            exact hz htlv.symm
          have hlt : n < 10 ^ tl.length := by
            rw [← htlv]
            refine ofDigitChars_lt tl fun c hc => ?_
            have := List.all_eq_true.1 hd c (by rw [htl]; exact List.mem_cons_of_mem _ hc)
            exact this
          exact (Nat.length_toDigits_le_iff (by omega) (List.length_pos_iff.2 htlne)).2 hlt
        rw [htl] at hlen
        simp at hlen
        omega
      simp [this]
  have hne : (Nat.toDigits 10 n).isEmpty = false := by
    simp [Nat.toDigits_ne_nil]
  simp [parseIndex, hval, hd, h0, hne, hn]
where
  ofDigitChars_lt (l : List Char) (h : ∀ c ∈ l, c.isDigit) :
      Nat.ofDigitChars 10 l 0 < 10 ^ l.length := by
    induction l with
    | nil => simp
    | cons c l ih =>
      have hc := (digit_spec (h c (by simp))).1
      have hl := ih fun x hx => h x (List.mem_cons_of_mem _ hx)
      rw [Nat.ofDigitChars_cons, Nat.ofDigitChars_eq_ofDigitChars_zero, List.length_cons,
        Nat.pow_succ]
      have : 10 ^ l.length * (c.toNat - '0'.toNat) ≤ 10 ^ l.length * 9 :=
        Nat.mul_le_mul_left _ (by show c.toNat - 48 ≤ 9; omega)
      simp only [Nat.mul_zero, Nat.zero_add]
      omega

/-! ## Quoted keys -/

private theorem unicodeEscape_hex (c : Char) (h : c.toNat < 0x20)
    (he : escapeChar c = ['\\', 'u', '0', '0', hexDigit (c.toNat / 16), hexDigit (c.toNat % 16)]) :
    unicodeEscape (hexDigit (c.toNat / 16)) (hexDigit (c.toNat % 16)) = some c := by
  have all : ∀ n < 32,
      escapeChar (Char.ofNat n) = ['\\', 'u', '0', '0', hexDigit (n / 16), hexDigit (n % 16)] →
      unicodeEscape (hexDigit (n / 16)) (hexDigit (n % 16)) = some (Char.ofNat n) := by
    decide
  simpa [Char.ofNat_toNat, he] using all c.toNat h

private theorem decodeQuoted_escape (c : Char) (rest : List Char) :
    decodeQuoted (escapeChar c ++ rest) =
      (decodeQuoted rest).map fun (key, after) => (c :: key, after) := by
  by_cases h1 : c = '"'
  · subst h1; cases h : decodeQuoted rest <;> simp [escapeChar, decodeQuoted, shortEscape, h]
  by_cases h2 : c = '\\'
  · subst h2; cases h : decodeQuoted rest <;> simp [escapeChar, decodeQuoted, shortEscape, h]
  by_cases h3 : c = '\x08'
  · subst h3; cases h : decodeQuoted rest <;> simp [escapeChar, decodeQuoted, shortEscape, h]
  by_cases h4 : c = '\t'
  · subst h4; cases h : decodeQuoted rest <;> simp [escapeChar, decodeQuoted, shortEscape, h]
  by_cases h5 : c = '\n'
  · subst h5; cases h : decodeQuoted rest <;> simp [escapeChar, decodeQuoted, shortEscape, h]
  by_cases h6 : c = '\x0c'
  · subst h6; cases h : decodeQuoted rest <;> simp [escapeChar, decodeQuoted, shortEscape, h]
  by_cases h7 : c = '\r'
  · subst h7; cases h : decodeQuoted rest <;> simp [escapeChar, decodeQuoted, shortEscape, h]
  by_cases h8 : c.toNat < 0x20
  · have he : escapeChar c =
        ['\\', 'u', '0', '0', hexDigit (c.toNat / 16), hexDigit (c.toNat % 16)] := by
      simp [escapeChar, h1, h2, h3, h4, h5, h6, h7, h8]
    rw [he]
    cases h : decodeQuoted rest <;>
      simp [decodeQuoted, unicodeEscape_hex c h8 he, h]
  · have he : escapeChar c = [c] := by
      simp [escapeChar, h1, h2, h3, h4, h5, h6, h7, h8]
    rw [he, List.singleton_append, decodeQuoted.eq_4]
    · cases h : decodeQuoted rest <;> simp [h2, h8]
    all_goals intros; simp_all

private theorem decodeQuoted_render (key rest : List Char) :
    decodeQuoted (key.flatMap escapeChar ++ '"' :: rest) = some (key, rest) := by
  induction key with
  | nil => simp [decodeQuoted]
  | cons c key ih => simp [List.append_assoc, decodeQuoted_escape, ih]

private theorem unicodeEscape_some {h l c : Char} (he : unicodeEscape h l = some c) :
    escapeChar c = ['\\', 'u', '0', '0', h, l] := by
  simp only [unicodeEscape, bind, Option.bind_eq_some_iff] at he
  obtain ⟨_, _, _, _, he⟩ := he
  split at he
  · cases he; assumption
  · cases he

private theorem shortEscape_some {e c : Char} (he : shortEscape e = some c) :
    escapeChar c = ['\\', e] := by
  unfold shortEscape at he
  split at he <;> cases he <;> decide

private theorem decodeQuoted_some (text : List Char) :
    ∀ key after, decodeQuoted text = some (key, after) →
      text = key.flatMap escapeChar ++ '"' :: after := by
  induction text using decodeQuoted.induct with
  | case1 rest =>
    intro key after h
    simp [decodeQuoted] at h
    obtain ⟨rfl, rfl⟩ := h
    rfl
  | case2 a b rest ih =>
    intro key after h
    simp only [decodeQuoted, bind, Option.bind_eq_some_iff] at h
    obtain ⟨c, hc, ⟨k, r⟩, hr, h⟩ := h
    cases h
    simp [unicodeEscape_some hc, ← ih _ _ hr]
  | case3 e rest hu ih =>
    intro key after h
    rw [decodeQuoted.eq_3 _ _ hu] at h
    simp only [bind, Option.bind_eq_some_iff] at h
    obtain ⟨c, hc, ⟨k, r⟩, hr, h⟩ := h
    cases h
    simp [shortEscape_some hc, ← ih _ _ hr]
  | case4 c rest hq hu he hbad =>
    intro key after h
    rw [decodeQuoted.eq_4 _ _ hq hu he, ite_eq_left hbad] at h
    cases h
  | case5 c rest hq hu he hok ih =>
    intro key after h
    rw [decodeQuoted.eq_4 _ _ hq hu he, ite_eq_right hok] at h
    simp only [bind, Option.bind_eq_some_iff] at h
    obtain ⟨⟨k, r⟩, hr, h⟩ := h
    cases h
    have hc : escapeChar c = [c] := by
      have h1 : c ≠ '"' := fun e => hq e
      have h2 : c ≠ '\\' := fun e => hok (Or.inl e)
      have h8 : ¬c.toNat < 0x20 := fun e => hok (Or.inr e)
      have ne : ∀ d : Char, d.toNat < 0x20 → c ≠ d := fun d hd e => h8 (e ▸ hd)
      simp [escapeChar, h1, h2, h8, ne '\x08' (by decide), ne '\t' (by decide),
        ne '\n' (by decide), ne '\x0c' (by decide), ne '\r' (by decide)]
    simp [hc, ← ih _ _ hr]
  | case6 =>
    intro key after h
    simp [decodeQuoted] at h

/-! ## Segments -/

/-- The text that may follow a rendered segment: nothing, or the start of another one. -/
private def Boundary (rest : List Char) : Prop :=
  rest = [] ∨ ∃ c tl, rest = c :: tl ∧ (c = '.' ∨ c = '[')

private theorem boundary_render (p : Path) : Boundary (p.flatMap renderSegment) := by
  cases p with
  | nil => exact Or.inl rfl
  | cons s p =>
    refine Or.inr ?_
    cases s with
    | key name =>
      simp only [List.flatMap_cons, renderSegment]
      split <;> simp
    | index n => simp [renderSegment]

private theorem parseSegment_index (idxMax : Nat) (body : List Char) (h : body.head? ≠ some '"') :
    parseSegment idxMax ('[' :: body) =
      match body.dropWhile (· != ']') with
      | ']' :: rest => (parseIndex idxMax (body.takeWhile (· != ']'))).map (.index ·, rest)
      | _ => none := by
  rw [parseSegment.eq_3]
  · rfl
  · intro b e
    subst e
    exact h rfl

private theorem parseSegment_render (idxMax : Nat) (s : Segment) (rest : List Char)
    (hs : ∀ n, s = .index n → n ≤ idxMax) (hr : Boundary rest) :
    parseSegment idxMax (renderSegment s ++ rest) = some (s, rest) := by
  cases s with
  | key name =>
    simp only [renderSegment]
    split
    case isTrue hp =>
      have hall : ∀ c ∈ name.toList, (c != '.' && c != '[') = true := by
        intro c hc
        simp only [isPlainKey, Bool.and_eq_true, Bool.not_eq_true', List.any_eq_false] at hp
        have := hp.2 c hc
        simp_all
      have htake : rest.takeWhile (fun c => c != '.' && c != '[') = [] := by
        rcases hr with rfl | ⟨c, tl, rfl, rfl | rfl⟩ <;> simp
      have hdrop : rest.dropWhile (fun c => c != '.' && c != '[') = rest := by
        rcases hr with rfl | ⟨c, tl, rfl, rfl | rfl⟩ <;> simp
      simp only [List.cons_append, parseSegment]
      rw [List.takeWhile_append_of_pos hall, List.dropWhile_append_of_pos hall, htake, hdrop,
        List.append_nil, ite_eq_left hp, String.ofList_toList]
    case isFalse hp =>
      simp only [List.cons_append, List.append_assoc, List.nil_append, parseSegment,
        decodeQuoted_render]
      rw [ite_eq_right hp, String.ofList_toList]
  | index n =>
    have hdig : ∀ c ∈ Nat.toDigits 10 n, c.isDigit = true := fun c hc =>
      Nat.isDigit_of_mem_toDigits (by omega) (by omega) hc
    have hall : ∀ c ∈ Nat.toDigits 10 n, (c != ']') = true := by
      intro c hc
      have := hdig c hc
      simp only [bne_iff_ne, ne_eq]
      rintro rfl
      exact absurd this (by decide)
    have hhead : (Nat.toDigits 10 n ++ ']' :: rest).head? ≠ some '"' := by
      rw [List.head?_append]
      intro h
      cases e : (Nat.toDigits 10 n).head? with
      | none => exact Nat.toDigits_ne_nil (List.head?_eq_none_iff.1 e)
      | some d =>
        rw [e] at h
        cases h
        exact absurd (hdig _ (List.mem_of_head? e)) (by decide)
    simp only [renderSegment, Nat.toString_eq_ofList_toDigits, String.toList_ofList,
      List.cons_append, List.append_assoc, List.nil_append]
    rw [parseSegment_index _ _ hhead, List.dropWhile_append_of_pos hall,
      List.takeWhile_append_of_pos hall]
    simp [parseIndex_toString (hs n rfl)]

private theorem parseSegment_some {idxMax : Nat} {text rest : List Char} {s : Segment}
    (h : parseSegment idxMax text = some (s, rest)) :
    text = renderSegment s ++ rest ∧ ∀ n, s = .index n → n ≤ idxMax := by
  unfold parseSegment at h
  split at h
  case h_1 body =>
    simp only at h
    split at h
    case isFalse => cases h
    case isTrue hp =>
      cases h
      refine ⟨?_, fun n e => (by cases e)⟩
      simp [renderSegment, hp]
  case h_2 body =>
    split at h
    case h_2 => cases h
    case h_1 key r hd =>
      split at h
      case isTrue => cases h
      case isFalse hp =>
        cases h
        refine ⟨?_, fun n e => (by cases e)⟩
        simp [renderSegment, hp, decodeQuoted_some _ _ _ hd]
  case h_3 body _ =>
    split at h
    case h_2 => cases h
    case h_1 r hd =>
      obtain ⟨n, hn, h⟩ := Option.map_eq_some_iff.1 h
      cases h
      have ⟨hds, hle⟩ := parseIndex_some hn
      refine ⟨?_, fun m e => by cases e; exact hle⟩
      simp only [renderSegment, hds, List.cons_append, List.append_assoc, List.nil_append]
      rw [← hd, List.takeWhile_append_dropWhile]
  case h_4 => cases h

private theorem renderSegment_ne_nil (s : Segment) : renderSegment s ≠ [] := by
  cases s with
  | key name => simp only [renderSegment]; split <;> simp
  | index n => simp [renderSegment]

private theorem parseSegments_render (idxMax : Nat) (p : Path) (h : Pjs.Spec.WellIndexed idxMax p) :
    parseSegments idxMax (p.flatMap renderSegment) = .ok p := by
  induction p with
  | nil => simp [parseSegments]
  | cons s p ih =>
    have hlen : 0 < (renderSegment s).length := List.length_pos_iff.2 (renderSegment_ne_nil s)
    have hs := parseSegment_render idxMax s _ (fun n e => h n (e ▸ List.mem_cons_self))
      (boundary_render p)
    rw [List.flatMap_cons, parseSegments]
    rw [ite_eq_right (by simp [renderSegment_ne_nil]), hs]
    simp only
    rw [dite_eq_left (by simp; omega), ih fun n hn => h n (List.mem_cons_of_mem _ hn)]
    rfl

private theorem parseSegments_some (idxMax : Nat) (text : List Char) (p : Path)
    (h : parseSegments idxMax text = .ok p) :
    p.flatMap renderSegment = text ∧ Pjs.Spec.WellIndexed idxMax p := by
  induction hl : text.length using Nat.strongRecOn generalizing text p with
  | ind len ih =>
    rw [parseSegments] at h
    split at h
    case isTrue he =>
      cases h
      exact ⟨(List.isEmpty_iff.1 he).symm, fun n hn => (by cases hn)⟩
    case isFalse =>
      split at h
      case h_1 => cases h
      case h_2 s rest hs =>
        split at h
        case isFalse => cases h
        case isTrue hlt =>
          cases hr : parseSegments idxMax rest with
          | error e => rw [hr] at h; cases h
          | ok q =>
            rw [hr] at h
            cases h
            have ⟨htext, hidx⟩ := parseSegment_some hs
            have ⟨hq, hw⟩ := ih rest.length (hl ▸ hlt) rest q hr rfl
            refine ⟨by rw [List.flatMap_cons, hq, htext], fun n hn => ?_⟩
            rcases List.mem_cons.1 hn with e | hn
            · exact hidx n e.symm
            · exact hw n hn

theorem renderParse : Pjs.Spec.renderParse := by
  intro idxMax p h
  simp only [parse, render, String.toList_ofList]
  exact parseSegments_render idxMax p h

theorem parseRender : Pjs.Spec.parseRender := by
  intro idxMax text p h
  unfold parse at h
  split at h
  case h_2 => cases h
  case h_1 rest ht =>
    have ⟨hr, hw⟩ := parseSegments_some idxMax rest p h
    refine ⟨?_, hw⟩
    rw [render, hr, ← ht, String.ofList_toList]

end Pjs.Proofs
