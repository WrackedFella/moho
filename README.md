[![CI](https://github.com/WrackedFella/moho/actions/workflows/ci.yml/badge.svg)](https://github.com/WrackedFella/moho/actions/workflows/ci.yml)

# Moho

Moho is a Rust workspace with one shared game engine and the two games built on it. The engine
supplies the window and fixed-tick loop, rendering (wgpu), physics (rapier), audio, input,
saving and UI hosting. Each game supplies its own rules and content, and neither depends on
the other.

| Game | What it is | Run it |
|---|---|---|
| [Flagstone](wiki/flagstone/README.md) | A colony base-builder and mining game on editable voxel terrain | `cargo run -p flagstone` |
| [Searchlight](wiki/searchlight/README.md) | A survival-focused looter shooter with realistic gunplay; a prototype today | `cargo run -p searchlight` |

Both games are in development.

## Getting started

You need [rustup](https://rustup.rs), which installs the toolchain pinned in
[`rust-toolchain.toml`](rust-toolchain.toml), and a GPU with Vulkan, Metal or DirectX 12 drivers.
On Debian or Ubuntu, install the native libraries first:

```sh
sudo apt-get install pkg-config libudev-dev libasound2-dev libssl-dev
```

Searchlight starts in its arena. Name another level to load that one, for example
`cargo run -p searchlight -- proving_ground`; the
[asset README](searchlight/assets/README.md) describes the levels. Set `RUST_LOG=debug` for logs
from either game.

## Working on the code

Checks run through [`just`](https://just.systems) and
[`cargo-nextest`](https://nexte.st), and the recipes need `bash` (Git Bash on Windows).

```sh
just check                         # the gate: format, lints, tests and repo checks; CI runs the same recipe
just test -E 'package(moho_core)'  # the tests of one crate
just --list                        # everything else
```

Branches start from `dev` and pull requests go back into it. [`CLAUDE.md`](CLAUDE.md) holds the
repository's working rules.

## Documentation

| I want to… | Read |
|---|---|
| Find any page | [Wiki](wiki/README.md) |
| See the crates and how they fit together | [Architecture overview](wiki/architecture/overview.md) |
| Know what comes next | [Roadmap](wiki/roadmap.md) and the [project board](https://github.com/users/WrackedFella/projects/1) |
| Know why a boundary exists | [Architecture decisions](_todo/adr/README.md) |
| Use the in-game debug console | [Console commands](wiki/reference/console-commands.md) |
