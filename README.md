# Refresh

A clean memory scanner for solo and offline games, built around finding pointers.
User mode only: no kernel driver, no code injected into the game.

## Status

| Step | State |
|---|---|
| Scanner, address list, edit and freeze | done |
| Pointer finder wizard | next |
| Hex viewer | planned |
| Unity / IL2CPP helper | planned |
| "What writes this" debugger | planned |

## Run

    target\release\refresh.exe

## Using it

* **Auto scan:** pick X or Y position, press Start, switch to the game. Hold the
  movement keys for increased or decreased and let go for unchanged.
* **Hotkeys:** F6 increased, F7 decreased, F8 unchanged, F9 changed. Rebindable.
* **Address list:** drag results in. Shift or Ctrl click to select several; a new
  value, group or freeze applies to all of them. Delete removes them.
* A warning triangle marks a value far from the others.

## Develop

Needs Rust (MSVC), Node and WebView2.

    cd app
    npm install
    npm run tauri dev          # run with live reload
    npm run tauri build        # release exe in target\release

    cargo build -p testbed     # fake game used by the tests
    cargo test

`target\debug\testbed.exe` can also be run by hand to try the app against it.
It accepts `move 1 0`, `health 50`, `gold 10`, `respawn` and `exit`.

## Where things are stored

Saved address lists (`data\games\<exe>\table.json`) and temporary scan files
(`data\scans`) stay in the project folder.
