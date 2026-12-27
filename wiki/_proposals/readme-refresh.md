## wiki/searchlight/architecture.md
Section: the introduction, paragraph on the rules prelude (replace "Only renames (`Stance as Posture` in `sim.rs`)" with the text below)
Only renames (`Stance as Posture` in the `sim/` modules)

Section: 1 Layers, the module diagram (replace the `game["game.rs<br/>SearchlightGame: Game impl"]` and `sim["sim.rs<br/>SearchlightSim"]` node labels; the edges stay)
    main --> game["game/<br/>SearchlightGame: Game impl"]
    mode --> sim["sim/<br/>SearchlightSim"]

## wiki/architecture/overview.md
Section: the "Simulation math" row of the ownership table (replace "`searchlight/src/sim.rs`" in the list of scanned files with the text below)
the listed files under `searchlight/src/sim/`
