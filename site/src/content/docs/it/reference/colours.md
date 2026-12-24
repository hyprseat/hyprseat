---
title: Colori
description: Da dove prende i colori l'interfaccia.
---

L'interfaccia prende i colori del tuo desktop. Prova queste fonti in ordine e usa la prima che
trova, a meno che tu ne scelga una in **Impostazioni → Colori** (finché c'è):

| Fonte | Letta da | Dà |
|---|---|---|
| Caelestia | `~/.local/state/caelestia/scheme.json` | lo schema Material 3 completo |
| matugen | `~/.local/state/hyprseat/matugen.json` | lo schema Material 3 completo |
| wallust o pywal | `~/.cache/wal/colors.json` | i 16 colori del terminale |
| Accento del tema GTK | `org.gnome.desktop.interface accent-color` | un accento |
| Bordo delle finestre | `general:col.active_border` di Hyprland | il bordo attivo |
| Palette di Hyprseat | interna | sempre presente |

Su **Automatici** i colori seguono la fonte: cambiano quando cambi sfondo.

## matugen

Aggiungi il template di Hyprseat a `~/.config/matugen/config.toml`:

```toml
[templates.hyprseat]
input_path = "/opt/hyprseat/share/hyprseat/matugen/hyprseat.json"
output_path = "~/.local/state/hyprseat/matugen.json"
```

## I colori delle postazioni

Ogni postazione ha anche uno di 16 colori suoi, mostrato ovunque compaia: il suo numero, i suoi
schermi nella stanza, ciò che mostrano mentre parte. I 16 hanno la stessa luminosità e saturazione,
con le tinte ruotate dell'angolo aureo a partire dall'accento del tuo desktop; il colore 1 è
l'accento stesso, quello del tuo desktop. Ogni schermo, anche quelli delle postazioni, mostra gli
stessi. Un admin sceglie quello di una postazione con `hyprseat colour <postazione> <1-16>`.
