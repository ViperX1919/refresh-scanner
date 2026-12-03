# Refresh

**Find a pointer that survives restarts in a few minutes, without saving or comparing a single scan file.**

Refresh is a clean memory scanner for solo and offline Windows games. Right-click
a value, restart the game, and click the number that moves when you do. That is
the whole pointer workflow.

![The pointer finder after a restart: the value that moved is highlighted](docs/pointer-finder.png)

*160,013 possible pointers, and one thing to do: press **This is it** on the value
that follows you. (Shown against the included test program.)*

## Why

A value you find in a scan usually moves the next time the game starts. The fix is
a *pointer*: a path from a fixed place in the game to your value. Finding a good
one normally means saving pointer scans, naming files, restarting, rescanning and
comparing them by hand.

Refresh does that bookkeeping for you:

- **No files to name or keep track of.** Every search is saved per game on its own.
- **It reconnects by itself** when you restart the game.
- **You answer one question:** which of these values is yours?
- **It tells you the next step** at every stage, and how proven the pointer is.
- **It saves backups**, so one pointer going wrong gets outvoted by the others.

## Find a pointer

1. Scan for your value as usual, then right-click it and choose
   **Find a stable pointer**. The search starts straight away, and usually takes
   well under a minute.
2. Close the game and open it again. Refresh reconnects, and the header shows
   **Check pointer**.
3. Move around. The value that changes lights up: press **This is it**. Your saved
   value now uses the pointer.
4. Restart once more. After two restarts it is marked **Solid**, and you are done.

Also:

- **Pick a pointer** lists the ones left, best first (game code, fewest jumps,
  smallest offsets), with the recommended one already ticked.
- **Add X too:** X usually sits just before Y, so one pointer gives you both.
- **Value not listed?** Find it with a normal scan, right-click it and choose
  **This is <name> (finish pointer)**.
- **Picked the wrong one?** **Undo last check** takes it back.

Leaving and rejoining a level narrows the search a little, but only restarting
the game proves a pointer.

## Everything else

![The scanner, with the scan trail on the left and saved values on the right](docs/scanner.png)

- **Scanning:** 1, 2, 4 and 8 byte numbers, float, double, text and byte patterns;
  exact, between, unknown, changed, unchanged, increased and decreased.
- **Auto scan:** for positions, just play. Hold the movement keys and it scans for
  increased and decreased; let go and it scans for unchanged. It can even walk for
  you.
- **Clean list:** cut out junk and anything outside a range. Right-click to ignore
  individual results.
- **Saved list:** edit many values at once, freeze them, group them, copy and
  paste them.
- **Keybinds:** hold a key in the game to raise or lower saved values (move left
  and right with A and D, for instance), with a key that switches the set on and
  off.
- **Fly:** move wherever you are looking, with a key to switch it on and off.
  **Auto find** gets your camera angle for it by moving the mouse while you
  watch. In Unity (Mono) games it then follows the game's own objects straight
  to your position; elsewhere it walks and scans for it.
- **Hotkeys:** F6 increased, F7 decreased, F8 unchanged, F9 changed. Rebindable.

## Solo and offline games only

Refresh is meant for single-player and offline play. It works entirely in user
mode: **no kernel driver, no code injected into the game, and no attempt to hide
from anti-cheat.** Do not use it in online games: it is unfair to other players,
likely against the game's terms, and can get your account banned.

## Build it

There is no download yet, so build from source. You need Windows 10 or 11,
[Rust](https://rustup.rs) (MSVC toolchain), [Node.js](https://nodejs.org) and the
WebView2 runtime (already part of Windows 11).

```powershell
git clone https://github.com/ViperX1919/refresh-scanner
cd refresh-scanner/app
npm install
npm run tauri build
```

The program is then at `target\release\refresh.exe`. If a game runs as
administrator, run Refresh as administrator too. It has been built and tested with
64-bit programs.

Your saved lists and pointer searches stay in a `data` folder inside the project
(or beside the exe if you move it).

## Develop

```powershell
cd app
npm run tauri dev                 # run with live reload
```

```powershell
cargo build -p testbed            # a small fake game the tests use
cargo test -p engine
# the pointer finder against a 1.1 GB testbed
cargo build --release -p testbed
cargo test --release -p engine --test testbed -- --ignored --nocapture
```

| Folder | What is in it |
|---|---|
| `crates/engine` | Scanner, pointer finder, saved list, keybinds (Rust) |
| `app` | The window (Tauri 2 and Svelte 5) |
| `crates/testbed` | The fake game: `testbed.exe 1100` carries 1100 MB of linked objects, and it accepts `move 1 0`, `health 50`, `gold 10`, `respawn` and `exit` |

## Roadmap

- Hex memory viewer
- Unity / IL2CPP helper (class and field names for addresses)
- "What writes to this address?"

## Credits

The idea of a cleaner, more modern scanner was inspired by
[CrxMem](https://github.com/ZxPwdz/CrxMem). Refresh shares no code with it or with
Cheat Engine.

## Licence

Free to copy, change and use, including in your own projects, as long as you give
credit: keep the copyright notice naming ViperX1919. See [LICENSE](LICENSE) (MIT).
