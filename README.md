# BadWire
BadWire is a **simple GUI for simulating network problems** with `tc-netem`.

## Features
- Clean, compact GTK 3 interface with a system tray icon; the tray menu lets you
  show the window, toggle the simulation on/off, and exit the app (exit removes
  all active rules, same as closing the window); the icon turns green while the
  simulation is active and its tooltip shows the current status
- Full control over `netem` parameters:
    - Delay & jitter (automatic unit handling)
    - Delay distribution: `normal`, `pareto`, `paretonormal` (requires jitter)
    - Packet loss with selectable loss models:
        - `random` — independent per-packet loss (netem's default model)
        - `gemodel` — Gilbert–Elliot burst-loss model (p, r, 1-h, 1-k)
        - `state` — 4-state Markov model (P13, P31, P32, P23)
    - Corruption, duplication, and reordering — all with configurable correlation
    - Queue `limit` (in packets)
    - `rate` bandwidth limiting (kbit / mbit / gbit)
- Per-direction control: every function has **in** / **out** checkboxes — apply it to outgoing traffic (netem on the interface), incoming traffic (via the `ifb` virtual device), or both
- Built-in presets: Mobile Network, Wi‑Fi, Congested Wi‑Fi, 5G, Good 4G LTE, Weak Signal (Cell Edge), 3G, 2G, Subway, Bad Connection, Packet Loss 100%
- Save, delete, and reset your own presets; import/export presets as JSON;
  mark any preset as the startup default and it is selected on launch
- Live preview of the full command sequence Start will run, including the
  IFB/ingress setup for incoming traffic
- Copy the active configuration to the clipboard
- Optional auto-stop timer (roll the emulation back after N seconds) with a
  live countdown in the status bar
- Instant on/off switching for any network interface
- English and Russian interface (additional locales can be dropped into `locales/`)
- Keyboard shortcuts: `Ctrl+S` — save preset, `Ctrl+Enter` — start/stop, `F1` — help
- Stale `netem` qdiscs and `ifb` leftovers from a previous crashed session are cleaned up on startup
- Standard default qdiscs are recognized without repeated prompts; foreign qdiscs are never silently replaced or deleted
- Runs as a normal user: `tc` is executed through a PolicyKit-authorized root helper with a strict argument whitelist
- Update check: on startup the app queries the latest GitHub release and, if a newer
  version exists, shows an update button that opens the release page

## Screenshot

![badwire.png](screenshots/badwire.png)

## Usage
- Launch **BadWire** from your application menu or run `badwire` in a terminal.
- Select a network interface from the drop‑down list.
- Adjust parameters manually or pick a preset. The **Advanced options** expander
  exposes the loss model, delay distribution, queue limit, and rate limit.
- Each function row has **in** / **out** checkboxes — pick the traffic directions
  the function applies to. Incoming traffic is shaped through an `ifb` virtual
  device on physical interfaces; on loopback (`lo`) a single shaper covers both
  directions, so **in** is disabled there.
- The gray line previews the main `tc` command before you apply it; IFB/ingress setup can require additional commands.
- Press **Start** – a password prompt appears if required by PolicyKit.
- Press **Stop** to restore normal network behaviour, or enable **Auto-stop**
  to roll the changes back automatically after a set number of seconds.
- Closing the window automatically removes all active rules.
- Keyboard shortcuts: `Ctrl+S` save preset, `Ctrl+Enter` start/stop, `F1` help.

## Installation

Runtime dependencies: `iproute2` (provides `tc` and `ip`), `kmod` (provides `modprobe`), `polkit`, and `curl` (used for the
update check against GitHub releases; without `curl` the app works normally, the check
is simply skipped).

### Debian / Ubuntu

Install the **latest** release in a single command (the link always points at the newest release, no version in the URL; dependencies are pulled automatically):
~~~ bash
curl -LO https://github.com/mrak77/badwire/releases/latest/download/badwire_amd64.deb && sudo apt-get install -y ./badwire_amd64.deb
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
~~~
The binary executes `tc` through a PolicyKit root helper — install it once:
~~~ bash
sudo install -m 755 packaging/helper/badwire-tc-helper /usr/lib/badwire/badwire-tc-helper
~~~
Then run `./target/release/badwire`. For quick tests without installing the
helper, run the binary with `sudo` — it then executes `tc` directly.

You can build everything (.tar.gz, .deb, and update PKGBUILD) with script: scripts/build-all.sh

## AI Disclosure
This project used AI-assisted development.
- **In building**: AI was used for code generation, refactoring, and test creation.
- **In execution**: The project does not use AI at runtime.

## License
GPL-3.0. [LICENSE](LICENSE).

