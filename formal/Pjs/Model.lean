import Pjs.Model.Json
import Pjs.Model.Path
import Pjs.Model.Patch
import Pjs.Model.Order
import Pjs.Model.Plan
/-!
# Pjs model

Executable reference model of the formalized requirements. The oracle runs it and the
statements in `Pjs.Spec` are about it, so it is part of what a human approves.
Keep it total: no `partial`, `unsafe`, `sorry`, or `implemented_by`.
-/
