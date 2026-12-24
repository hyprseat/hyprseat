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

`apply` rende ciò che gira com'è scritto nel setup:

- una postazione che non è nel setup si ferma;
- una del setup che ora ha altri schermi, o è stata avviata per un'altra persona, si ferma e riparte
  com'è salvata;
- una che differisce solo nei dispositivi li riceve o li cede, e resta accesa;
- le condivisioni e l'audio mandato altrove che non sono nel setup finiscono.

Chi sta usando una postazione che si ferma vede un avviso, con un minuto per salvare (`--grace 300`:
cinque). Il comando dice prima quali postazioni si fermano; l'app chiede, prima di fermarne una in
uso. Una postazione avviata da [un altro admin](/hyprseat/it/start/concepts/#la-policy) resta com'è,
e `apply` lo dice.

![La pagina Setup: tre setup, con le loro postazioni, le condivisioni e quando parte ognuno](../../../../assets/shots/it/setups.webp)

## Partire da solo

`--starts` dice quando parte un setup:

| Valore | Parte |
|---|---|
| `manual` | solo a mano (il predefinito) |
| `login` | quando accedi (al massimo un setup) |
| `outputs` | quando tutti i suoi schermi sono collegati |

Partire da solo non ferma mai niente di ciò che gira. Una postazione con lo schermo ancora spento
viene aspettata, fino a due minuti; poi un avviso dice quale non è partita, e perché. Una postazione
parte anche se la sua tastiera, o l'hub a cui è attaccata, non è ancora accesa.

## Modificarne uno

```sh
hyprseat setup edit sera --rename weekend --starts outputs
hyprseat setup edit sera --seat tv --no-shares --no-audio
```

`edit` tiene le postazioni, le condivisioni e l'audio nominati e toglie gli altri, senza avviarlo.
Una postazione nominata che non è nel setup ma gira ora ci entra, com'è ora: è ciò che fa **Mettila
anche in un setup**, in Nuova postazione nell'app.

I setup stanno in `/var/lib/hyprseat/setups.json`.
