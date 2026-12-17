---
title: Setup
description: Salvare ciò che gira e farlo tornare a mano o da sé.
---

Un **setup** è ciò che gira ora (postazioni, condivisioni, audio mandato altrove),
salvato con un nome.

```sh
hyprseat setup save sera                       # tutto ciò che gira ora
hyprseat setup save sera --seat tv --share 3-8:046d:0aaf   # solo questi
hyprseat setups                                # quelli salvati; * segna quello in uso
hyprseat setup apply sera                      # rendi ciò che gira com'è scritto
hyprseat setup delete sera
```

`apply` ferma le altre postazioni e chiude le altre condivisioni e l'audio mandato altrove.

## Partire da solo

`--starts` dice quando parte un setup:

| Valore | Parte |
|---|---|
| `manual` | solo a mano (il predefinito) |
| `login` | quando accedi (al massimo un setup) |
| `outputs` | quando tutti i suoi schermi sono collegati |

Partire da solo non ferma mai niente di ciò che gira.

## Modificarne uno

```sh
hyprseat setup edit sera --rename weekend --starts outputs
hyprseat setup edit sera --seat tv --no-shares --no-audio
```

`edit` tiene le postazioni, le condivisioni e l'audio nominati e toglie gli altri, senza avviarlo.

I setup stanno in `/var/lib/hyprseat/setups.json`.
