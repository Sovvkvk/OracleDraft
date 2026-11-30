# OracleDraft

A desktop **Dota 2 Captain's Mode (24-step) Ban/Pick assistant** built with **Tauri v2**, **React**, **TypeScript**, **Rust**, and **SQLite**.

OracleDraft combines public hero statistics, matchup & synergy matrices, role-position inference (Pos 1–5), player hero pools, and a Rust-powered **Monte Carlo Tree Search (MCTS)** engine to evaluate lineups and recommend picks and bans in real time.

## Screenshot

![OracleDraft BP Draft workspace](docs/images/oracledraft-main.png)

---

## Features

- **24-Step Captain's Mode Workspace (`BP Draft`)**
  - Supports **Radiant First** and **Dire First** draft sequences with step-by-step pick/ban tracking and live timeline display.
- **MCTS Pick & Ban Recommendations**
  - Runs local MCTS simulations in Rust (`10,000` iterations per step) factoring in hero meta strength, enemy counters (`vs`), ally synergies (`with`), lineup role-fit across Positions 1–5, and bound player pools.
- **Live Lineup Evaluation**
  - Displays real-time Radiant/Dire win probability estimates and per-team utility breakdowns (`Base`, `vs`, `with`, `Player`, `Pos`).
- **Rank Bracket Filtering (`Rank Bucket`)**
  - Filter hero statistics across 8 rank tiers (`1`–`8`, Herald through Immortal; defaults to Divine & Immortal).
- **Player Scouting & Role Binding**
  - Search players via OpenDota by nickname or account ID, infer preferred positions (`1–5`) or lock roles manually, and open a dedicated **Player Detail** window showing recent matches, hero pool stats, favorite allies, and difficult opponents.
- **Counter Analysis Side Panel (`Counter Panel`)**
  - Toggleable companion window displaying smoothed counter win rates for any selected hero under the active rank filter.
- **Out-of-the-Box SQLite Database & In-App Updater (`Database`)**
  - Ships with a pre-seeded SQLite hero database so you can start drafting immediately after installation, plus an in-app updater powered by OpenDota and STRATZ.

---

## Download & Usage (Windows)

1. Download the latest Windows installer (`OracleDraft_1.0.0_x64-setup.exe` or `OracleDraft_1.0.0_x64_en-US.msi`) from the [Releases](https://github.com/Sovvkvk/OracleDraft/releases) page.
2. Run the installer and launch **OracleDraft**.
   - On first launch, the bundled baseline database is copied into your local app data directory automatically.
3. *(Optional)* **Updating hero & meta statistics**:
   - Click **Database** in the top-left toolbar.
   - Sign in at [stratz.com/api](https://stratz.com/api) to obtain your personal STRATZ GraphQL API token.
   - Paste the token into the **STRATZ token** field and click **Run All Updates** to refresh hero positions, matchups, synergies, rank stats, and OpenDota static benchmarks.

---

## Development & Building from Source

### Prerequisites

- [Node.js](https://nodejs.org/) (LTS recommended)
- [Rust](https://www.rust-lang.org/tools/install) (Edition 2021+)
- [Tauri v2 System Prerequisites](https://v2.tauri.app/start/prerequisites/) (on Windows: Microsoft Edge WebView2 and Visual Studio C++ Build Tools)

### Run in Development Mode

```bash
git clone https://github.com/Sovvkvk/OracleDraft.git
cd OracleDraft/oracle-draft-desktop
npm install
npm run tauri dev
```

### Run Tests & Frontend Check

From the repository root (`OracleDraft`):

```bash
# Frontend TypeScript & Vite build check
npm --prefix oracle-draft-desktop run build

# Rust unit tests
cargo test --manifest-path oracle-draft-desktop/src-tauri/Cargo.toml
```

### Build Windows Installers

From the repository root (`OracleDraft`):

```bash
npm --prefix oracle-draft-desktop run tauri build
```

Generated installers are written to `oracle-draft-desktop/target-tauri/release/bundle/`.

---

## Tech Stack

- **Desktop Runtime**: [Tauri v2](https://v2.tauri.app/)
- **Frontend**: React 19, TypeScript, Vite
- **Backend**: Rust (`reqwest`, `rusqlite` with bundled SQLite, `serde`)
- **Data Sources**: [OpenDota API](https://docs.opendota.com/) & [STRATZ GraphQL API](https://stratz.com/api)

---

## Disclaimer

OracleDraft is an unofficial, free, open-source community tool and is **not affiliated with, endorsed by, or associated with Valve Corporation, OpenDota, or STRATZ**.
Dota 2, hero names, and hero icons/images are trademarks and copyrights of Valve Corporation.

## License

Licensed under the [MIT License](LICENSE).
