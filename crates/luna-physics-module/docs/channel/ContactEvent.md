+++
id = "luna-physics-module::ContactEvent"
summary = "Two bodies' sub shapes began or ended touching in fixed step `step`."
+++

Two bodies' sub shapes began or ended touching in fixed step `step`. `entity1 < entity2`; `point` (world space) and `normal` (pointing from entity1 to entity2) are those of the contact when it began, `relative_speed` the speed (m/s) at which the bodies approached along the normal; all three are zero in an `ENDED` record.
