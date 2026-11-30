---
name: Refresh
world: night orienteering map
colors:
  ground: "#12211b"
  deep: "#0b1611"
  panel: "#0e1b15"
  raised: "#1a2e24"
  line: "#2c4437"
  line-strong: "#4a6355"
  text: "#e9efe2"
  dim: "#9fb3a4"
  course: "#e45cc0"
  on-course: "#1c0716"
  live: "#f2c33a"
  water: "#7fd0f5"
  contour: "#b97a3e"
  good: "#8ad46f"
  bad: "#ff8575"
typography:
  ui: "Bahnschrift, 'Segoe UI', system-ui, sans-serif"
  data: "Consolas, 'Cascadia Mono', monospace"
  size: 14px
rounded:
  control: 3px
  dialog: 6px
---

# Design

Finding a value is an orienteering course. Tokens live in `app/src/app.css`.

## Colour has jobs

- **Course magenta:** the primary action, progress and the active tab. Nothing decorative.
- **Live yellow:** the selected rows, keybinds that are on, focus rings.
- **Water blue:** frozen values.
- **Contour brown:** the faint background lines and the rule under table headings.
- **Green:** static (module) addresses and a running game. **Red:** changed values, errors.
- Saved groups each take one map colour as a dot.

## Layout

Header; scan trail on the left; scan bar, next-step line, tool tabs and results in
the middle; saved values on the right from 1180px wide, otherwise underneath. In a
narrow saved column, address and type move into the row tooltip.

## Signature

The scan trail: a start triangle for the first scan, a numbered control for each
pass that changed the count, joined by the course line, and a double ring once ten
or fewer addresses remain. The current count is the largest type on screen.

## Pointer finder

One dialog, three things in order: how proven the pointer is (large), the one
next step, and the values it might be. The value that is moving is yellow and
only its button is magenta. An unfinished search stays reachable from a header
button, magenta when the game has been restarted and it is ready to check.

## Rules

- One line always says the next step.
- New scan sits apart from Next scan.
- Increased, decreased, unchanged and changed always use the same shapes (`Icon.svelte`).
- Icons are drawn SVG, never Unicode glyphs.
- Square-cornered, flat surfaces; shadows only on menus and dialogs.
- No remote fonts or assets: Bahnschrift ships with Windows.
