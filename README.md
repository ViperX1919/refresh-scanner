# Refresh

A clean memory scanner for solo and offline games, built around finding pointers.
User mode only: no kernel driver, no code injected into the game.

## Status

| Step | State |
|---|---|
| Scanner, address list, edit and freeze | done |
| Pointer finder | done, not yet tried on a real game |
| Hex viewer | next |
| Unity / IL2CPP helper | planned |
| "What writes this" debugger | planned |

## Run

    target\release\refresh.exe

## Finding a pointer

A saved address stops working when the game restarts. A pointer does not.

1. Find the value, then right-click it (in the results or the saved list) and
   choose **Find a stable pointer**. The search starts straight away.
2. Close and reopen the game. Refresh reconnects by itself, and the header shows
   **Check pointer**.
3. Move around. In the list of values, the one that changes lights up: press
   **This is it**. The saved value now uses the best pointer, with up to four
   backups that outvote it if it breaks.
4. Do one more restart to be sure. "Solid" means it survived two.

**Pick a pointer** lists the ones left, best first (game code, fewest jumps,
smallest offsets), with the recommended one ticked. **Add to list** saves your
choice as a value of its own.

X usually sits just before Y, so one pointer gives both: press **Add X too** in
the finder, or right-click a saved value and choose **Add the value just before**
(or **after**).

If the value is not in that list, find it with a normal scan, right-click it and
choose **This is <name> (finish pointer)**. **Undo last check** takes back a wrong
choice. Leaving and rejoining a match also narrows the search, but only a restart
proves a pointer.

There is nothing to name or save. Each search is kept with the game's saved list
and removed when you remove the value.

## Using it

* **Auto scan:** pick X or Y position, press Start, switch to the game. Hold the
  movement keys for increased or decreased and let go for unchanged.
  Tick "Walk for me" to have the app press the keys in short alternating steps.
* **Hotkeys:** F6 increased, F7 decreased, F8 unchanged, F9 changed. Rebindable.
* **Saved list:** drag results in. Shift or Ctrl click to select several; a new
  value, group or freeze applies to all of them. Delete removes them.
* Ctrl+C copies the selected rows and Ctrl+V adds them to the saved list again,
  even if already there. Text copied from elsewhere is written as the value of
  the selected rows. Right-click for the same actions.
* **Keybinds** (header, or right-click an address): hold a key in the game to
  raise or lower saved values, or press one to set them. Keys come in groups with
  a toggle key. They work only while the game is focused, the game still receives
  them, and every group starts off.
* Right-click scan results and choose **Ignore** (or press Del) to drop them until
  the next new scan. Clicking any empty space unselects; in the
  saved list, clicking one selected row switches to just that one.
* Click a column header to sort. **Clean list** removes results outside a range.
* A warning triangle marks a value far from the others.

## Develop

Needs Rust (MSVC), Node and WebView2.

    cd app
    npm install
    npm run tauri dev          # run with live reload
    npm run tauri build        # release exe in target\release

    cargo build -p testbed     # fake game used by the tests
    cargo test
    # the pointer finder against a 1.1 GB testbed
    cargo test --release -p engine --test testbed -- --ignored --nocapture

`target\debug\testbed.exe` can also be run by hand to try the app against it.
`testbed.exe 1100` makes it carry that many MB of linked objects.
It accepts `move 1 0`, `health 50`, `gold 10`, `respawn` and `exit`.

## Where things are stored

Saved address lists (`data\games\<exe>\table.json`), pointer searches
(`pointer-<n>.json` beside them) and temporary scan files (`data\scans`) stay in
the project folder.
