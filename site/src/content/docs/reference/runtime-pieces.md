---
title: Runtime pieces
description: What Hyprseat adds to Hyprland while it runs, and how to turn each off or keep it yourself.
---

Hyprseat never writes into anyone's configuration. What it adds to Hyprland is added **while the
interface runs**, through `hyprctl` (Lua with `hyprctl eval` on Hyprland 0.57 and newer, or
`hyprctl keyword` on a `hyprland.conf` setup), when the interface starts and again each time
Hyprland reloads its configuration. A piece turned off goes away at once.

The same holds at a seat: the seat user's own configuration is untouched; the panel there adds the
same pieces to their Hyprland.

## The pieces

| Piece | Adds | Setting |
|---|---|---|
| Floating, centred window | a window rule: the Hyprseat window opens floating and centred, over the others, not in the tiling | `piece_window` |
| Blur behind the panel | a layer rule: blur behind the panel, as your bar's panels | `piece_blur` |
| Shortcuts | **Super+Alt+P** opens the panel, **Super+Alt+H** the window | `piece_keys`, `key_panel`, `key_window` |
| Icon and panel at sign-in | the user unit `hyprseat-panel.service`, on for everyone | the unit itself: off, it is masked for you alone (`systemctl --user mask`) |

Always added, not a choice: no Hyprland animation on the panel and on the seat's name screens (they
move by themselves; the panel comes out from under the bar), and their blur is of what is under
every layer (`xray`), as the bar's own.

Shortcuts are only offered on combinations you do not use already: the Settings page shows whether
one is free.

## As they are sent

`hyprseat pieces` prints them as your settings have them on:

```lua
hl.layer_rule({ match = { namespace = "^hyprseat-(panel|show)$" }, no_anim = true, xray = true })
hl.window_rule({ match = { class = "^org.quickshell$", title = "^Hyprseat$" }, float = true, center = true })
hl.layer_rule({ match = { namespace = "^hyprseat-panel$" }, blur = true, ignore_alpha = 0.3 })
hl.bind("SUPER + ALT + P", hl.dsp.exec_cmd("qs -p /etc/xdg/quickshell/hyprseat ipc call hyprseat panel"), { description = "Hyprseat: open the panel" })
hl.bind("SUPER + ALT + H", hl.dsp.exec_cmd("qs -p /etc/xdg/quickshell/hyprseat ipc call hyprseat window seats"), { description = "Hyprseat: open the window" })
```

`hyprseat pieces --conf` prints them for `hyprland.conf`:

```ini
layerrule = match:namespace ^(hyprseat-(panel|show))$, no_anim on, xray on
windowrule = match:class ^(org.quickshell)$, match:title ^(Hyprseat)$, float on, center on
layerrule = match:namespace ^(hyprseat-panel)$, blur on, ignore_alpha 0.3
bindd = SUPER ALT, P, Hyprseat: open the panel, exec, qs -p /etc/xdg/quickshell/hyprseat ipc call hyprseat panel
bindd = SUPER ALT, H, Hyprseat: open the window, exec, qs -p /etc/xdg/quickshell/hyprseat ipc call hyprseat window seats
```

## Keeping them yourself

To have them without the interface running, or to change them: turn the piece off in Settings,
and put its line, as you like it, in your own configuration. With the piece off, Hyprseat no longer
adds it, and yours is the only one.

## With your configuration

- Your rules and binds stay as they are; Hyprseat's are added after them.
- A reload of your configuration (`hyprctl reload`) drops what was added; the interface adds it
  again at once.
- `hyprseat doctor` says how many shortcuts and rules are added now, and whether the icon and the
  panel start at sign-in.
