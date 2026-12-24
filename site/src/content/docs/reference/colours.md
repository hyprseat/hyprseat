---
title: Colours
description: Where the interface takes its colours from.
---

The interface takes the colours of your desktop. It tries these sources in order and uses the first
it finds, unless you pick one in **Settings → Colours** (as long as it is there):

| Source | Read from | Gives |
|---|---|---|
| Caelestia | `~/.local/state/caelestia/scheme.json` | the whole Material 3 scheme |
| matugen | `~/.local/state/hyprseat/matugen.json` | the whole Material 3 scheme |
| wallust or pywal | `~/.cache/wal/colors.json` | the terminal's 16 colours |
| GTK theme accent | `org.gnome.desktop.interface accent-color` | one accent |
| Window border | Hyprland's `general:col.active_border` | the active border |
| Hyprseat's palette | built in | always there |

On **Automatic** the colours follow the source: they change when you change wallpaper.

## matugen

Add Hyprseat's template to `~/.config/matugen/config.toml`:

```toml
[templates.hyprseat]
input_path = "/opt/hyprseat/share/hyprseat/matugen/hyprseat.json"
output_path = "~/.local/state/hyprseat/matugen.json"
```

## The seats' colours

Each seat also has one of 16 colours of its own, shown wherever the seat appears: its number, its
screens in the room, what they show while it starts. The 16 share one lightness and chroma, their
hues turned by the golden angle from your desktop's accent; colour 1 is the accent itself, your
desktop's. Every screen, the seats' too, shows the same ones. An admin picks a seat's with
`hyprseat colour <seat> <1-16>`.
