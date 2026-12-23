---
name: Hyprseat
description: One computer, a seat for each person; an interface that stays calm until something needs doing.
colors:
  # the built-in palette (Theme.builtin); Caelestia's scheme or a Material one replaces it role by role
  surface-bg: "#0a0c11"
  surface-0: "#0f1218"
  surface-1: "#141821"
  surface-2: "#1a1f2a"
  surface-3: "#212734"
  on-surface: "#e8ecf5"
  on-surface-variant: "#a4adbf"
  outline: "#6e7890"
  outline-variant: "#39404f"
  primary: "#86cbff"
  on-primary: "#00344f"
  secondary-container: "#2a384a"
  on-secondary-container: "#c9d6e8"
  error: "#ff8590"
  error-container: "#7d1f2b"
  on-error-container: "#ffd9dc"
  warning: "#f3c66d"
  warning-container: "#5a4300"
  on-warning-container: "#ffe3a8"
typography:
  t1:
    fontFamily: "Rubik, sans-serif"
    fontSize: "28px"
    fontWeight: 600
    letterSpacing: "-0.02em"
  t2:
    fontFamily: "Rubik, sans-serif"
    fontSize: "18px"
    fontWeight: 600
    letterSpacing: "-0.01em"
  t3:
    fontFamily: "Rubik, sans-serif"
    fontSize: "15px"
    fontWeight: 600
  body:
    fontFamily: "Rubik, sans-serif"
    fontSize: "14px"
    fontWeight: 400
  sub:
    fontFamily: "Rubik, sans-serif"
    fontSize: "12.5px"
    fontWeight: 400
  h:
    fontFamily: "Rubik, sans-serif"
    fontSize: "12.5px"
    fontWeight: 600
  mono:
    fontFamily: "JetBrains Mono, monospace"
    fontSize: "11.5px"
    fontWeight: 400
rounded:
  rs: "10px"
  rm: "18px"
  rl: "28px"
  pill: "9999px"
spacing:
  gap1: "4px"
  gap2: "8px"
  gap3: "12px"
  gap4: "16px"
  gap5: "24px"
  gap6: "32px"
  gap7: "48px"
components:
  button-fill:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.on-primary}"
    rounded: "{rounded.pill}"
    height: "40px"
  button-tonal:
    backgroundColor: "{colors.secondary-container}"
    textColor: "{colors.on-secondary-container}"
    rounded: "{rounded.pill}"
    height: "40px"
  button-ghost:
    textColor: "{colors.on-surface-variant}"
    rounded: "{rounded.pill}"
    height: "40px"
  button-danger:
    backgroundColor: "{colors.error-container}"
    textColor: "{colors.on-error-container}"
    rounded: "{rounded.pill}"
    height: "40px"
  button-disabled:
    textColor: "{colors.outline}"
    rounded: "{rounded.pill}"
  exception-warn:
    backgroundColor: "{colors.warning-container}"
    textColor: "{colors.on-warning-container}"
    rounded: "{rounded.rs}"
    height: "28px"
  exception-err:
    backgroundColor: "{colors.error-container}"
    textColor: "{colors.on-error-container}"
    rounded: "{rounded.rs}"
    height: "28px"
---

# Design System: Hyprseat

## Overview

Hyprseat is a household tool: who sits where, on which screen, with which keyboard. The
interface is quiet by default. Grey text says how things are; colour appears only when
something needs a person. The tokens live in `quickshell/hyprseat/services/Theme.qml`
(`rs`, `rm`, `rl`, `gap1`–`gap7`, `type`) and every size goes through `Theme.px()`, so the
interface scales with the size setting.

## Colors

The palette is a set of Material roles. Caelestia's scheme supplies them when it is there,
then a Material scheme, and Hyprseat's own palette (above) when nothing else is.

- **Seat colours.** Sixteen hues at the same lightness and chroma, turned by the golden angle
  from the primary's hue (`colour.js`, `seats()`). A seat keeps its colour for its whole life,
  and its number always travels with it (`SeatChip`), so seats are told apart without telling
  colours apart. In the room, a seat's screen is its colour at 14% over `surface-2`, with a
  2px ring at 60%.
- **Colour for exceptions only.** A seat in use, locked, free or with its screen off reads in
  grey. Only "waiting for its screen", "stopping at …" (warning) and "not responding" (error)
  get a coloured label. A count in the sidebar appears only on System's warning badge.

## Typography

Rubik, and JetBrains Mono for identifiers. Seven styles (`Txt.style`): t1 28/600 for a page
title, t2 18/600 for a dialog or a seat's name in a header, t3 15/600 for a row's name, body
14/400, sub 12.5/400 in the quieter colour, h 12.5/600 for a section heading, and mono 11.5.
Everything is in sentence case: no capitals for headings or labels. (`lbl`, the older
uppercase label, is kept for screens not yet moved over.)

## Layout

Spacing uses only 4, 8, 12, 16, 24, 32 and 48. Rows are 56px under the room and 44px in the
list. A page has one primary action, in its header.

## Shapes

- 10 (`rs`): chips, exception labels, a screen in the room, and a button while pressed.
- 18 (`rm`): rows and fields.
- 28 (`rl`): surfaces such as the room, cards and dialogs.
- Pill: buttons, segmented controls and switches at rest.

## Components

### Buttons

Four looks (`Btn.kind`):

- **Principale** (`fill`): the one action that matters most on a view, such as "Nuova
  postazione" in the Seats header. At most one per view.
- **Tonale** (`tonal`, and the older `out`): an action on a row or in a menu, such as Riprendi,
  Presta or Riavvia.
- **Discreta** (`ghost`, and the older `text`): grey text with no surface. Use it for Annulla,
  for opening something (the row's chevron), for ⋯ menus and for "Nuova postazione…" in the
  panel.
- **Distruttiva** (`danger`, and the older `dout`): filled with the error container. Use it
  only where something ends, such as stopping a seat or forgetting a setup.

A disabled button loses its look but stays readable. It has no fill and no opacity: its text is
`outline` on a 1px dashed `outline` border (a Discreta one has no border). It holds 3:1 or more
against `surface-1` and `surface-2` in every palette (Caelestia 3.83 and 3.59, Material light
3.86 and 3.68, Hyprseat 4.02 and 3.73). Next to it, say why it is disabled.

### Seat chip

The seat's number in its colour: 22px (`s`) in lists and in the room, 28px (`m`), 44px (`l`)
and 56px (`xl`) for a seat's own page.

### The room (signature)

`RoomView` draws the computer's screens to scale where the desktop has them, using Hyprland's x,
y, width and height. A screen that has been lent is drawn where the desktop last had it (the
`Room` service remembers it in `Prefs.room`). A screen the desktop never had goes to the right,
four to a row. Each screen carries its seat's chip, and the seat's largest screen also carries
its name and who sits there. A free lent screen is dashed in `outline` and reads "Libero". A
seat waiting for its screen is dashed in `warning` and reads "scollegato". Picking a screen or a
row lights both and dims the rest to 40%. Past eight seats, the list comes first and the room
becomes a 220px strip of chips.

## Do's and Don'ts

### Do:

- Use one primary button per view; make the rest Tonale or Discreta.
- Say a state in words, in grey. Keep colour for what needs a person.
- Show someone else's seat, to someone who is not an admin, by its number, colour and name, and
  whether it is free or in use. Show nothing more.
- Design for 16 seats and for any number of screens.

### Don't:

- Don't write labels in capitals, or use colour for a state that is fine.
- Don't dim a disabled control with opacity.
- Don't repeat a word a row already says, such as "Schermata di accesso" on every free seat. A
  free seat reads "Libera".
- Don't use counts as decoration in the navigation.
