import Pjs.Proofs.Plan.Lemmas

/-! # Proofs of `Pjs.Spec.Plan` -/

namespace Pjs.Proofs
open Pjs.Model Pjs.Spec PlanAux

theorem planCoverage : Pjs.Spec.planCoverage := by
  intro prio thr maxDepth d hd q v p
  rw [mem_patches, mem_frontier _ _ hd]

theorem planNoDuplicates : Pjs.Spec.planNoDuplicates :=
  fun prio thr maxDepth d hd => nodup_patches prio thr maxDepth d hd

theorem planWithheld : Pjs.Spec.planWithheld := by
  intro prio thr maxDepth d hd
  simp only [withheld_iff, mem_frontier _ _ hd]

theorem planAdmits : Pjs.Spec.planAdmits :=
  fun prio thr maxDepth d hd n hn => isSome_planSkeleton prio thr maxDepth d hd n hn

end Pjs.Proofs
