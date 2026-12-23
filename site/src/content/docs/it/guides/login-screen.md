---
title: La schermata d'accesso
description: Far prestare gli schermi alle postazioni dalla schermata d'accesso del computer.
---

Di solito gli schermi delle postazioni li presta il tuo desktop: prima che tu entri, o dopo che
esci, nessuno li presta e le postazioni aspettano senza immagine.

Con **la schermata d'accesso presta gli schermi** attiva, la schermata d'accesso del computer
(quella di SDDM) gira sul compositor di Hyprseat e presta lei gli schermi, così le postazioni li
tengono anche quando nessuno è entrato nella postazione principale.

```sh
sudo hyprseat login-screen on    # o dall'app: Impostazioni → La schermata di accesso presta gli schermi
sudo hyprseat login-screen off
```

Vale dalla prossima volta che parte la schermata d'accesso: dopo un'uscita, o con
`sudo systemctl restart sddm` (che chiude le sessioni aperte).

## Cosa cambia

- Scrive `/etc/sddm.conf.d/hyprseat.conf`, un drop-in che imposta il compositor Wayland di SDDM a
  `/opt/hyprseat/bin/hyprseat-login-compositor`. La configurazione di SDDM non viene toccata.
- Aggiunge l'account di SDDM (`sddm`) alla policy come `lender`.

`off` toglie entrambe le cose.

## Se la schermata d'accesso non compare

Da una console di testo (Ctrl+Alt+F3), accedi e:

```sh
sudo rm /etc/sddm.conf.d/hyprseat.conf && sudo systemctl restart sddm
```

Torna la schermata d'accesso di SDDM. Cancella il file, o spostalo fuori da `/etc/sddm.conf.d`:
SDDM legge tutti i file che ci sono, qualunque sia il nome, quindi un `hyprseat.conf.bak` lasciato
lì accanto viene letto lo stesso.

## Dopo un aggiornamento del sistema

L'Hyprland di Hyprseat è compilato con le librerie del sistema. Quando un aggiornamento porta una
nuova versione maggiore di una di queste (per esempio `libdisplay-info`), i pacchetti dalla 0.3.2
dipendono dalla versione esatta con cui sono stati compilati, e pacman lo dice invece di
aggiornare: ricompila `hyprseat-compositor-git` insieme all'aggiornamento. Se l'aggiornamento è
passato lo stesso, `hyprseat doctor` dice quale libreria manca, e finché Hyprseat non è
ricompilato la schermata d'accesso compare comunque, sull'Hyprland del sistema (o sul weston di
SDDM), senza prestare gli schermi alle postazioni. La sessione **Hyprland (Hyprseat)** fa lo stesso:
il tuo desktop parte sull'Hyprland del sistema, con la tua configurazione, e non presta niente.
