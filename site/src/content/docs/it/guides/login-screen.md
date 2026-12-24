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

Vale da quando SDDM o il computer si riavvia: `sudo systemctl restart sddm` lo fa subito, e chiude
le sessioni aperte. Se esci e basta, vale dalla seconda uscita: SDDM sceglie come avviare la sua
schermata d'accesso prima di rileggere la configurazione. Lo stesso vale per `off`.

SDDM dev'essere il gestore degli accessi del computer. Con un altro (GDM, greetd, ly) `on` viene
rifiutato, e dice come usare SDDM dal prossimo avvio del computer. Se un altro prende il posto di
SDDM mentre è attiva, la schermata d'accesso non presta niente: lo dicono `hyprseat login-screen`,
`hyprseat doctor` e le Impostazioni.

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

L'Hyprland di Hyprseat è compilato con le librerie del sistema, e i pacchetti dipendono dalle
versioni esatte con cui sono stati compilati. Quando un aggiornamento ne porta una nuova (per esempio
di `hyprutils`), pacman rifiuta tutto l'aggiornamento:
[due comandi lo fanno passare](/hyprseat/it/help/troubleshooting/#pacman-rifiuta-laggiornamento-del-sistema).

Sotto un'installazione dai sorgenti nulla ferma l'aggiornamento: `hyprseat doctor` dice quale
libreria manca, e il compositor va
[compilato di nuovo](/hyprseat/it/start/install/#aggiornare-dai-sorgenti). Finché Hyprseat non è
ricompilato la schermata d'accesso compare comunque, sull'Hyprland del sistema o su weston se uno dei
due è installato, senza prestare gli schermi alle postazioni. La sessione **Hyprland (Hyprseat)** fa lo
stesso: il tuo desktop parte sull'Hyprland del sistema, se è installato, con la tua configurazione, e
non presta niente.
