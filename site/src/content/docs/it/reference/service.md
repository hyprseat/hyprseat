---
title: Il servizio
description: hyprseatd, le sue opzioni e i suoi file.
---

`hyprseatd` gira come root, da `hyprseatd.service`. È l'unica parte privilegiata di Hyprseat:

- isola i dispositivi USB che una postazione prende (regole udev e un ricollegamento software
  della loro porta), e le sue tastiere e i suoi mouse Bluetooth (per indirizzo, col driver
  ricollegato: la connessione resta);
- fa girare sotto supervisione il compositor di ogni postazione, con gli schermi prestati come
  lease DRM e l'input come descrittori di file;
- avvia la schermata d'accesso e la sessione logind di chi entra (servizio PAM `hyprseat-login`);
- monta l'archiviazione delle postazioni;
- dà a ogni postazione il suo audio tramite un PipeWire di sistema (account `hyprseat-audio`).

I client (`hyprseat`, `hyprseat-app`) gli parlano su `/run/hyprseat/api.sock`. Sa chi sono dal
socket (`SO_PEERCRED`) e applica la policy. Root e gli admin vedono tutto; gli altri vedono per
intero le proprie postazioni, e delle altre solo nome, numero, colore e stato (in `status` una
postazione così è `"hidden": true`, senza utente, schermi né dispositivi). Ricevono gli schermi e i
dispositivi delle proprie postazioni e quelli che nessuna postazione tiene, e nessun setup. Quando
parte ridà ciò che nessuna postazione tiene, dallo stato reale del sistema; i setup che partono da
soli riportano le loro postazioni.

`man hyprseatd` dice lo stesso, in inglese.

## Opzioni

I valori predefiniti sono quelli di un'installazione; le opzioni servono ai test e ad altre
disposizioni.

| Opzione | Predefinito |
|---|---|
| `--socket <percorso>` | `/run/hyprseat/api.sock` |
| `--policy <percorso>` | `/etc/hyprseat/policy.conf` (di root, scrivibile solo da root, altrimenti rifiutata) |
| `--run-dir <dir>` | `/run/hyprseat`; i filesystem di postazioni e condivisioni sono montati in `<dir>/media`, solo di root |
| `--user-media <dir>` | `/run/media`, dove li trovano i loro utenti |
| `--hyprland <percorso>` | `/opt/hyprseat/bin/Hyprland`, il compositor delle postazioni |
| `--session-helper <percorso>`, `--pam-confdir <dir>`, `--greeter <percorso>` | ciò che apre la sessione PAM di un utente, la configurazione PAM, la schermata d'accesso (`sddm-greeter-qt6`) |
| `--polkit-rules <percorso>\|none` | `/etc/polkit-1/rules.d/50-hyprseat.rules`, scritta dalla policy |
| `--bus-policy <percorso>\|none` | `/etc/dbus-1/system.d/hyprseat.conf`, scritta dalla policy |
| `--audio <utente>\|none` | `hyprseat-audio`, se esiste |
| `--setups <percorso>\|none` | `/var/lib/hyprseat/setups.json` |
| `--memory <percorso>\|none` | `/var/lib/hyprseat/memory.json`: dispositivi visti, numeri e colori delle postazioni, le impostazioni del computer |
| `--overlay <percorso>`, `--panel <percorso>\|none` | il nome di una postazione sui suoi schermi; il pannello a una postazione |
| `--login-screen <percorso>\|none`, `--login-screen-user <nome>`, `--login-screen-compositor <percorso>` | il drop-in di SDDM (`/etc/sddm.conf.d/hyprseat.conf`), l'account di SDDM (`sddm`), `hyprseat-login-compositor` |

## File

| Percorso | |
|---|---|
| `/etc/hyprseat/policy.conf` | la policy: `admin`, `user`, `greeter`, `lender`, e `allow-port` per le porte di cui il firmware non dice nulla |
| `/run/udev/rules.d/72-seat-hyprseat-*.rules` | l'isolamento dei dispositivi di ogni postazione, mentre gira |
| `/var/lib/hyprseat/setups.json`, `/var/lib/hyprseat/memory.json` | i setup salvati; ciò che il servizio ricorda tra un avvio e l'altro |
| `/etc/pam.d/hyprseat`, `/etc/pam.d/hyprseat-login` | i servizi PAM delle sessioni e degli accessi delle postazioni |
| `/etc/sysusers.d/hyprseat.conf` | gli account `hyprseat-audio` e `hyprseat-greeter` |
| `/etc/polkit-1/rules.d/50-hyprseat.rules` | chi usa una postazione non può sospendere, spegnere o riavviare; ciò che cambia il computer per tutti chiede un admin |
| `/etc/dbus-1/system.d/hyprseat.conf` | chi usa una postazione non arriva a BlueZ (abbinare spetta agli admin) |

## Log

```sh
journalctl -u hyprseatd          # il servizio: postazioni che partono e si chiudono, coi loro tempi
```

Il desktop di una postazione scrive il suo log dove lo scrive l'Hyprland del suo utente:
`/run/user/<uid>/hypr/*/hyprland.log`.

## API

I client parlano col servizio in JSON su `/run/hyprseat/api.sock`, un socket `SOCK_SEQPACKET`: un
oggetto per messaggio, al massimo 64 KiB, con i file descriptor accanto. Una richiesta è
`{"v": 1, "op": "<op>", <i suoi campi>}`; la risposta è `{"ok": true, …}`, oppure
`{"ok": false, "error": {"kind": "refused"|"failed"|"protocol", "message": …}}`. `hyprseat` e
l'interfaccia sono suoi client; [`docs/design/hyprseatd.md`](https://github.com/hyprseat/hyprseat/blob/main/docs/design/hyprseatd.md)
(in inglese) elenca le op e chi può chiamarle.

La versione 1 cresce soltanto:

- op e campi si aggiungono, non si tolgono, non si rinominano e non cambiano significato;
- un client ignora i campi di una risposta o di un evento che non conosce: li ha mandati un
  servizio più nuovo;
- il servizio rifiuta un campo di una richiesta che non conosce, come errore di protocollo: un
  client più nuovo scopre così che il servizio è più vecchio, invece di vedersi ignorare una parte
  della richiesta;
- `{"v": 1, "op": "hello"}` dice la versione dell'API e quella del servizio. Un cambiamento che
  rompe queste regole sarebbe la versione 2.

## Protocollo

Il compositor delle postazioni riceve scheda video e input dal servizio con un piccolo protocollo,
documentato in [`docs/protocol/aq-supervisor-v1.md`](https://github.com/hyprseat/hyprseat/blob/main/docs/protocol/aq-supervisor-v1.md)
(in inglese).
