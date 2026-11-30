# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

One person playing solo or offline games on a Windows PC, with Refresh open on a
second monitor and glanced at while playing. The job: find a value in a running
game's memory, keep it, change it, and drive it with keys.

## Product Purpose

A clean Cheat Engine style memory scanner. Success is getting from "I want to
change my position" to a working, reusable value with as little busywork as
possible.

## Positioning

Narrowing a scan can be driven by the movement keys themselves (auto scan, with
an optional "walk for me"), and saved values can be bound to keys. The main
feature is the pointer finder: right-click, restart the game, say which value
follows you. No files to name or compare.

## Operating Context

Desktop window (Tauri), default 960x820, beside a game. Attach to a process,
first scan, narrow with next scans or auto scan, move results to the address
list, edit or freeze them, bind them to keys. Keys and auto scan act only while
the game is focused. Among Us practice mode (fully offline) is the test game.

## Capabilities and Constraints

- Scan results, with column sorting up to 200,000 results and a "Clean list"
  filter by range. Result lists can hold millions of rows, shown 200 per page.
- Address list: name, group, freeze, multi-select editing, drag and drop from
  results, copy and paste, right-click menu.
- Pointer finder: automatic search, automatic reconnect after a restart, checks
  narrowed by clicking the value that moves, saved per game.
- Auto scan with movement presets, scan hotkeys, keybind groups with a toggle key.
- Scan options: writable memory only, aligned, include mapped files.
- Svelte 5 front end, strict content security policy: no network fonts or
  remote assets; anything used must ship with the app.
- User mode only. No kernel driver, no code injected into games, no hiding from
  anti-cheat. Intended for solo and offline play.
- Planned: hex viewer, Unity helper, "what writes this".

## Brand Commitments

Name: Refresh. The user liked the modern look of CrxMem
(github.com/ZxPwdz/CrxMem) as a starting point; a new look and layout is now
wanted. No Cheat Engine code or assets.

## Product Principles

- Fewer steps and fewer confusing menus than Cheat Engine.
- What is running or writing to the game is always visible.
- Never act on the game unless the user asked and the game is the target.
