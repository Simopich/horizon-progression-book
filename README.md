# Progression Book (Horizon) — FTB Quests Overhaul

Original, MIT-licensed Rust/Horizon WASM mod (`progression_book`, `api = "0.2"`, `side = "both"`) replicating **FTB Quests** with customizable chapter/quest ordering, branching node graphs, persistent multiplayer Teams, and a Prestige Perks shop.

## Features

- **FTB Quests Visual UI (`420×228` dark slate-charcoal panel `#1a1e26`)**:
  - **Left Vertical Chapter Sidebar** with colored accents, Minecraft item icons, completion counts (`x/y`), mini progress bars, amber ready badges (`!`), and bottom **Prestige** & **Teams** buttons.
  - **Main Node-Graph Quest Canvas** with subtle dotted grid, crisp **dependency connector lines** colored by state, real item icons inside nodes, and 4 distinct FTB Quests states:
    - **Locked** (dark gray — dependencies not met)
    - **Available** (slate with blue border)
    - **Ready to Claim** (amber outline + `!` badge)
    - **Completed** (emerald tint + `+` badge)
  - **Right Quest Detail Inspector** showing Title, status badge, wrapped description, task progress bar (`x%`), rewards + Prestige Points, dependency status, and crisp **Claim Reward** button.
  - **Zero hotbar bleed-through**: both the required dummy result slot and the 36-slot player inventory/hotbar coordinates are pushed to `[-10000.0, -10000.0]`.
- **Customizable Ordering & Layout**:
  - Compiled defaults live in [`src/config.rs`](src/config.rs).
  - Runtime overrides can be placed in `config/progression_book-quests.toml` (see [`config/progression_book-quests.toml.example`](config/progression_book-quests.toml.example)).
- **Multiplayer Teams & Synchronized Quests**:
  - Stored persistently in `<world>/horizon-mod-data/progression_book/teams.toml` via `ServerHost::world_data_files()`.
  - Commands use **`/qteam`** (with alias **`/pbteam`**) to avoid colliding with vanilla Minecraft's scoreboard `/team` command:
    - `/qteam create <name>` — create a team seeded with your current progress
    - `/qteam invite <player>` — invite an online player
    - `/qteam join <name>` — accept an invite (also clickable in the GUI **Teams** panel!)
    - `/qteam leave` — leave your current team (transfers leadership or disbands if empty)
    - `/qteam info` — view team members, shared PP pool, and pending invites
  - Quest unlocks, claims (no duplicate claims across teammates), and Prestige Points sync across every member of the same team.
- **Prestige Commands & Perks Shop**:
  - `/prestige`, `/prestige points`, `/prestige open`, `/prestige perks`
  - Toggleable permanent effects: **Haste I** (3 PP), **Swiftness I** (3 PP), **Night Vision** (2 PP)
  - Repeatable bundles: **Starter Bundle** (2 PP), **Ore Cache** (4 PP), **Skyblock Boost** (3 PP)

## Build & Verify

```bash
cargo test
cargo clippy --all-targets -- -D warnings
flock /tmp/horizon-wasm-build.lock env CARGO_BUILD_JOBS=1 CARGO_PROFILE_HORIZON_WASM_OPT_LEVEL=2 cargo horizon-mod build --wasm
cargo horizon-mod check target/horizon-mod/progression_book.hmod
```

## License

MIT — see [`LICENSE`](LICENSE).
