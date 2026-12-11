# BadWire
BadWire is a **simple GUI for simulating network problems** with `tc-netem`.

## Features
- Clean, compact GTK 3 interface with a system tray icon
- Full control over `netem` parameters:
    - Delay & jitter (automatic unit handling)
    - Delay distribution: `normal`, `pareto`, `paretonormal` (requires jitter)
    - Packet loss with selectable loss models:
        - `random` — independent per-packet loss (the default)
        - `gemodel` — Gilbert–Elliot burst-loss model (p, r, 1-h, 1-k)
        - `state` — 4-state Markov model (P13, P31, P32, P23)
    - Corruption, duplication, and reordering — all with configurable correlation
    - Queue `limit` (in packets)
    - `rate` bandwidth limiting (kbit / mbit / gbit)
- Built-in presets: Mobile Network (Default), Wi‑Fi, Congested Wi‑Fi, 5G, Good 4G LTE, Weak Signal (Cell Edge), 3G, 2G, Subway, Bad Connection, Packet Loss 100%
- Save, delete, and reset your own presets; import/export presets as JSON
- Live preview of the exact `tc` command that will be executed
- Copy the active configuration to the clipboard
- Optional auto-stop timer (roll the emulation back after N seconds)
- Instant on/off switching for any network interface
- English and Russian interface (additional locales can be dropped into `locales/`)
- Keyboard shortcuts: `Ctrl+S` — save preset, `Ctrl+Enter` — start/stop, `F1` — help
- Stale `netem` qdiscs left by a previous crashed session are cleaned up on startup
- Runs as a normal user: `tc` is executed through a PolicyKit-authorized root helper with a strict argument whitelist

## Screenshot

![badwire.png](screenshots/badwire.png)

## Usage
- Launch **BadWire** from your application menu or run `badwire` in a terminal.
- Select a network interface from the drop‑down list.
- Adjust parameters manually or pick a preset. The **Advanced options** expander
  exposes the loss model, delay distribution, queue limit, and rate limit.
- The gray *Will run:* line previews the exact `tc` command before you apply it.
- Press **Start** – a password prompt appears if required by PolicyKit.
- Press **Stop** to restore normal network behaviour, or enable **Auto-stop**
  to roll the changes back automatically after a set number of seconds.
- Closing the window automatically removes all active rules.
- Keyboard shortcuts: `Ctrl+S` save preset, `Ctrl+Enter` start/stop, `F1` help.

## Installation

Runtime dependencies: `iproute2` (provides `tc`) and `polkit`.

### Debian / Ubuntu

Install the **latest** release in a single command (the link always points at the newest release, no version in the URL; dependencies are pulled automatically):
~~~ bash
curl -LO https://github.com/mrak77/badwire/releases/latest/download/badwire_amd64.deb && sudo apt-get install -y ./badwire_amd64.deb
~~~

Prefer `dpkg`? Same idea, with a dependency fix-up:
~~~ bash
curl -LO https://github.com/mrak77/badwire/releases/latest/download/badwire_amd64.deb && sudo dpkg -i badwire_amd64.deb && sudo apt-get install -f -y
~~~

### Arch

Fetch the **current** PKGBUILD from the default branch (kept in sync by the release workflow, no version in the URL), then build and install:
~~~ bash
curl -O https://raw.githubusercontent.com/mrak77/badwire/main/PKGBUILD && makepkg -si
~~~

### From Source
Build dependencies: rustc, cargo, and GTK 3 development files
(`libgtk-3-dev` on Debian/Ubuntu, `gtk3` on Arch).
~~~bash
git clone https://github.com/mrak77/badwire.git
cd badwire
cargo build --release
./target/release/badwire
~~~
You can build everything (.tar.gz, .deb, and update PKGBUILD) with script: scripts/build-all.sh

## AI Disclosure
This project used AI-assisted development.
- **In building**: AI was used for code generation, refactoring, and test creation.
- **In execution**: The project does not use AI at runtime.

## License
GPL-3.0. [LICENSE](LICENSE).

