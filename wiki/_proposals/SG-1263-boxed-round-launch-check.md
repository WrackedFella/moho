## wiki/reference/content-format.md
Section: the paragraph after the `backpack` row of the item sections table (the `carried` entry and `Kit` resolution paragraph); only the `TooSlowFromWeapon` clause changes
`Kit` resolution fails (`KitError`) on an unknown item, an item of the wrong kind,
a round of another caliber than its magazine, more rounds than the magazine holds, a `loaded`
magazine whose `well` differs from the weapon's, a round of the weapon's `well` that the barrel launches
at a speed that is not finite or not above `MIN_SPEED` (`TooSlowFromWeapon`, `NotFiniteFromWeapon`),
or more magazines of a kind than the rig has slots of that kind. The launch check covers a `carried` ammo box
too: a boxed round is checked against each worn weapon whose magazine accepts its caliber, and a box of a
caliber no worn weapon takes is not checked. Both the `start` kit and the `enemy` kits are checked the same way. Rig
magazines of another `well` are allowed; reload skips them.
