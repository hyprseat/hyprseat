---
title: Risoluzione dei problemi
description: Schermi neri, postazioni in attesa, dispositivi che non rispondono, e come tornare indietro.
---

Comincia da:

```sh
hyprseat doctor     # cosa serve a una postazione e cosa manca; non cambia nulla
hyprseat status     # le postazioni e il loro stato
hyprseat outputs    # gli schermi e chi li tiene
```

## Una postazione non mostra nulla ("waiting")

Una postazione aspetta senza immagine quando nessuno le presta uno schermo.

- **Il tuo desktop non presta.** Devi essere entrato in **Hyprland (Hyprseat)**, col servizio
  utente attivo: `systemctl --user status hyprseat-provide`. `hyprseat doctor` dice
  "this session provides its outputs" quando c'è.
- **Nessuno è entrato nella postazione principale.** Prima che tu entri e dopo che esci, solo
  [la schermata d'accesso](/hyprseat/it/guides/login-screen/) può prestare gli schermi, se è attiva.
- **Lo schermo è spento o staccato.** La postazione lo prende appena viene collegato.

## Uno schermo resta nero dopo che una postazione si ferma

È voluto: lo schermo di una postazione fermata resta libero per la prossima, non torna sul tuo
desktop. Lo rimetti con:

```sh
hyprseat reclaim HDMI-A-1
```

## Uno schermo non si può prestare

- È l'ultimo schermo del tuo desktop: quello resta sempre tuo.
- Lo tiene già una postazione: `hyprseat outputs`.

## Un dispositivo non funziona da nessuna parte

Dopo un crash del servizio, un dispositivo può restare isolato senza che nessuna postazione lo
tenga, o una porta può restare spenta dopo un ricollegamento:

```sh
hyprseat recover
```

ridà ciò che nessuna postazione tiene.

## Un dispositivo non si può dare

- **È integrato**: il firmware dichiara la sua porta fissa o cablata. Tastiere e touchpad integrati
  sono la via per rientrare, quindi restano sempre. Se è davvero una porta esterna che il firmware
  descrive male, collega il dispositivo tramite un hub: le porte di un hub sono rimovibili.
- **"the firmware does not say whether its port is removable"**: capita spesso sui PC fissi. Se è
  davvero una porta esterna, root la permette in `/etc/hyprseat/policy.conf`: `allow-port = 5-1`.
- **È l'ultima tastiera o l'ultimo mouse del tuo desktop**: resta, è la via per rientrare.
  Collegane un altro per la postazione.

## Una postazione dice "Non risponde"

Il suo compositor è bloccato. Ferma la postazione (`hyprseat stop <postazione>`) e riavviala; il
log del desktop del suo utente sta in `/run/user/<uid>/hypr/*/hyprland.log`.

## Dopo una sospensione

Ogni postazione ripristina da sola i suoi schermi, poco dopo il risveglio del computer (aspetta
prima che il tuo desktop riprenda la scheda video). `journalctl -u hyprseatd` mostra
"back from a suspend". Se uno schermo resta nero, ferma e riavvia la postazione; se è il tuo
desktop a fare i capricci, esci e rientra.

## Dopo un aggiornamento

Ciò che gira tiene la versione con cui è partito. `hyprseat doctor` dice cosa gira ancora con una
versione più vecchia, e come riavviarlo:

- il servizio: `sudo systemctl restart hyprseatd`, quando nessuna postazione è accesa (le
  postazioni finiscono con lui);
- l'interfaccia: `systemctl --user restart hyprseat-panel`;
- lo Hyprland del tuo desktop: esci e rientra.

Una ricompilazione che non ha cambiato nulla in un programma non conta.

## La schermata d'accesso non compare

Da una console di testo (Ctrl+Alt+F3), accedi e ridai a SDDM la sua schermata d'accesso:

```sh
sudo rm /etc/sddm.conf.d/hyprseat.conf && sudo systemctl restart sddm
```

## Il tuo desktop fa i capricci

La sessione **Hyprland** normale è ancora in SDDM, intatta: sceglila per entrare senza il
compositor di Hyprseat. Lì di Hyprseat gira solo il servizio, che tiene i dispositivi delle
postazioni finché non le fermi.

## Segnalare un problema

[Apri una segnalazione](https://github.com/hyprseat/hyprseat/issues/new/choose) con:

```sh
hyprseat doctor --json                 # versioni e controlli
journalctl -u hyprseatd -b --no-pager  # il servizio, dall'avvio
```

Leggili prima: contengono i nomi dei tuoi dispositivi e dei tuoi schermi.
