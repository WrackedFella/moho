## wiki/reference/content-format.md
Section: the items.toml example block (the `[rifle.weapon]` table)
```toml
[rifle.weapon]
well = "rifle"
fire = "semi_auto"
cooldown_ticks = 6
remove_ticks = 39
seat_ticks = 75
charge_ticks = 60
muzzle = { side = 0.10, down = 0.29, forward = 0.87 }
```

## wiki/searchlight/architecture.md
Section: the paragraph on `check_magazine_place` (section 3, starting "In the held body the magazine follows the check")
Replace "the `draw` mark (0.3 of the check)" with "the `draw` mark (0.20 of the check)" and "the `reseat` mark (0.7)" with "the `reseat` mark (0.80)".
