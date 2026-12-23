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

- il servizio: `sudo systemctl restart hyprseatd`, in qualsiasi momento: le postazioni restano
  accese, e chi ci lavora tiene la sua sessione (vedi sotto). Solo l'aggiornamento da una versione
  precedente alla 1.0.0-beta.1 le chiude, una volta: il servizio vecchio non sa passarle;
- l'interfaccia: `systemctl --user restart hyprseat-panel`;
- lo Hyprland del tuo desktop: esci e rientra.

Una ricompilazione che non ha cambiato nulla in un programma non conta.

### Cosa tiene un riavvio del servizio

Il nuovo servizio riprende ogni postazione accesa: il desktop del suo utente, i suoi schermi, la
sua tastiera e il suo mouse, la sua schermata di accesso. `journalctl -u hyprseatd` scrive
"taken over from the daemon before" per ciascuna. Vale anche se il servizio va in crash: systemd lo
riavvia, e lui riprende le postazioni. Ripartono invece:

- i pannelli delle postazioni, un attimo dopo;
- l'audio delle uscite e dei dispositivi condivisi, dopo una breve pausa;
- le chiavette delle postazioni: smontate e rimontate (un file aperto resta leggibile);
- i dispositivi condivisi tra postazioni: non più condivisi, tornano a chi li aveva condivisi.

Una postazione che il suo proprietario aveva chiesto di fermare, con il conto alla rovescia in
corso, si ferma. `sudo systemctl stop hyprseatd` (come la disinstallazione e lo spegnimento del
computer) chiude ancora prima ogni postazione.

Per tornare a un Hyprseat più vecchio, ferma prima il servizio (`sudo systemctl stop hyprseatd`):
uno più vecchio potrebbe non saper riprendere le postazioni, e le lascerebbe accese senza di lui.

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

[Apri una segnalazione](https://github.com/hyprseat/hyprseat/issues/new/choose) e allega il
resoconto:

```sh
hyprseat report    # scrive hyprseat-report.txt
```

Contiene le versioni, ciò che dice `doctor`, le schede grafiche e i loro connettori, l'albero USB e
i dispositivi Bluetooth, quante postazioni e quanti setup ci sono, e le ultime righe del log del
servizio. Nomi degli account, cartelle home, il nome del computer e gli indirizzi hardware vengono
sostituiti, e i numeri di serie non vengono mai letti. Contiene comunque i nomi dei tuoi dispositivi
e dei tuoi schermi: leggilo prima.
