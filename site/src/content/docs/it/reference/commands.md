---
title: Comandi
description: Ogni comando di hyprseat, la riga di comando.
---

```
hyprseat [--socket <percorso>] <comando> [<argomenti>]
hyprseat help [<comando>]
hyprseat --version
```

`hyprseat` gira come qualsiasi utente; il servizio decide cosa può fare ognuno (vedi
[la policy](/hyprseat/it/start/concepts/#la-policy)). Una postazione la ferma, e ne cambia
dispositivi, condivisioni e audio, l'admin che l'ha avviata, o root: per quella di un altro admin,
`sudo hyprseat`. Esce con 0 se riesce, e con 1 e il motivo del servizio sullo standard error.
`man hyprseat` dice lo stesso, in inglese.

Un **claim** è `<porta>:<vendor>:<product>` per un dispositivo (un hub: con tutto ciò che vi è
collegato; un hub USB 3: entrambe le sue metà), o `<porta>` per qualunque cosa sia collegata lì
(`3-7`, `3-10.2`).

## Guardare

| Comando | Fa |
|---|---|
| `status` | le postazioni: nome, stato, schermi, utente, dispositivi |
| `devices` | dispositivi USB, hub e porte, e le tastiere e i mouse Bluetooth connessi ora (`bt:<indirizzo>`): cos'è ognuno (tastiera, puntatore, touchpad, controller, audio, webcam, archiviazione, hub) e chi lo tiene. Un dispositivo di una postazione staccato compare col nome che aveva. Agli admin compare anche una tastiera o un mouse Bluetooth associato che è spento (`off`): può andare a una postazione prima che tu lo accenda. Uno di una postazione che non è più associato è `unpaired`. L'ultimo campo è ciò che dice il kernel: batteria e carica, velocità ed energia, cos'altro offre. I numeri di serie non vengono mostrati. |
| `outputs` | i connettori delle schede video: se c'è un monitor, quale, e la postazione a cui appartiene |
| `identify [--seconds <n>] [--exclude <claim>]... [--held]` | aspetta un tasto, un clic o un movimento su un dispositivo che una postazione potrebbe prendere e che nessuno tiene, e lo nomina; uno Bluetooth spento si può accendere intanto. Non legge cosa premi. `--held` ascolta anche i dispositivi di postazioni e condivisioni, e dice di chi sono. |
| `notices` | cosa ti è stato detto negli ultimi dieci minuti; a un admin anche, per un giorno, di un programma a una delle sue postazioni che ha mostrato [l'immagine di un altro schermo](/hyprseat/it/help/security/) |
| `show <output> [--seconds <n>]` | il nome della postazione che tiene quello schermo, su di esso, per qualche secondo (5 di default); uno schermo libero si accende per quel tempo con il suo nome (admin) |
| `watch` | una riga ogni volta che cambia qualcosa che gli altri comandi riportano, finché non lo interrompi |

## Schermi

| Comando | Fa |
|---|---|
| `lend <output>` | toglie uno schermo dal tuo desktop, per le postazioni (tramite il tuo compositor, come te). L'ultimo schermo del tuo desktop resta. |
| `reclaim <output>` | lo rimette sul tuo desktop, dov'era. Uno schermo usato da una postazione non si riprende: prima ferma la postazione. |
| `provide` | presta gli schermi di questa sessione alle postazioni per tutta la sua durata. Lo fa girare il servizio utente `hyprseat-provide`. |

## Postazioni

| Comando | Fa |
|---|---|
| `start <postazione> --output <output>... --device <claim>... [--user <utente>]` | avvia una postazione su quegli schermi e dispositivi. Senza `--user` mostra la schermata d'accesso. I suoi schermi possono stare su schede video diverse. |
| `stop [--grace <n>] <postazione>` | chiude una postazione: i dispositivi tornano a te, gli schermi restano liberi. Con `--grace`, chi è dentro ha `n` secondi (da 1 a 600) per salvare. L'admin che l'ha avviata, e root. |
| `lock` | a una postazione: blocca il tuo schermo (hyprlock, o logind) |
| `sign-out` | a una postazione: chiude il tuo desktop; la postazione torna alla schermata d'accesso |
| `colour <postazione> <n>` | dà a una postazione uno dei 16 colori. Admin. |
| `layout <postazione> [<schermo> [--mode LxA[@HZ]] [--at XxY] [--scale S] [--rotate 0\|90\|180\|270] \| <schermo> --forget]` | dove vanno gli schermi della postazione sul suo desktop, tenuto e applicato a ogni accesso; uno schermo che la configurazione del suo utente dispone resta suo. Admin, e chi ha fatto l'accesso alla postazione. |

## Dispositivi

| Comando | Fa |
|---|---|
| `assign <claim> <postazione>` | sposta subito un dispositivo a una postazione accesa, anche se qualcuno lo usa |
| `unassign <claim>` | lo ridà a te |
| `share <claim> <postazione>[:ro]...` | condivide un dispositivo con le postazioni nominate, insieme, e nessun altro (`seat0`: la tua sessione; `:ro`: archiviazione in sola lettura). Mai il suo input. |
| `unshare <claim>` | chiude la condivisione: il dispositivo torna a te |

## Archiviazione

| Comando | Fa |
|---|---|
| `media` | i filesystem montati per postazioni e condivisioni, e quelli che non si aprono, [con il perché](/hyprseat/it/guides/devices/#una-chiavetta-che-non-si-apre) (solo i tuoi, se non sei admin) |
| `eject [--force] [--user <utente> [--wait]] <claim>\|<percorso>` | chiude la tua parte di una chiavetta e dice quando si può staccare. Rifiuta finché un tuo programma ha qualcosa aperto lì; `--force` chiude lo stesso. Admin: `--user` per la parte di un altro, `--wait` per espellerla quando chiude i suoi file (entro dieci minuti). |
| `mount <claim>` | riapre ciò che hai espulso, finché il dispositivo è ancora tuo |
| `unlock <claim> [<volume>]` | [sblocca una chiavetta cifrata](/hyprseat/it/guides/devices/#chiavette-cifrate): chiede la passphrase al terminale, altrimenti legge una riga dallo standard input. Se quello che c'è dentro non si apre, dice perché ed esce con 1 |
| `format <claim>\|<percorso> [--fs exfat\|vfat\|ext4] [--label <nome>] [--yes]` | [cancella una chiavetta](/hyprseat/it/guides/devices/#formattare) e ci crea un filesystem nuovo (exFAT di default). Chiede di scrivere yes; `--yes` fuori da un terminale. |

## Audio

| Comando | Fa |
|---|---|
| `audio` | dove va l'audio di ogni schermo. Due monitor che dichiarano lo stesso nome [non ne hanno](/hyprseat/it/guides/devices/#audio). |
| `audio <output> <postazione>\|seat0\|follow` | lo manda a quella postazione finché resta accesa; `follow`: torna a seguire il suo monitor |

## Setup

| Comando | Fa |
|---|---|
| `setups` | i setup salvati; `*` segna quello in uso |
| `setup save <nome> [--seat <postazione>]... [--share <claim>]... [--audio <output>]... [--starts manual\|login\|outputs]` | salva ciò che gira ora (tutto, o solo ciò che è nominato) |
| `setup apply [--grace <secondi>] <nome>` | [rende ciò che gira com'è scritto nel setup](/hyprseat/it/guides/setups/). Chi sta usando una postazione che si ferma ha quel tempo per salvare (da 1 a 600; 60 se non lo dici). |
| `setup edit <nome> [--rename <nome>] [--starts ...] [--seat <postazione>]... [--share <claim>]...\|--no-shares [--audio <output>]...\|--no-audio` | cambia un setup salvato senza avviarlo |
| `setup delete <nome>` | |

## Questo computer

| Comando | Fa |
|---|---|
| `policy` | mostra la policy |
| `policy add\|remove admin\|user\|greeter\|lender <nome>` | la modifica (admin e root); il servizio scrive `/etc/hyprseat/policy.conf` |
| `login-screen [on\|off]` | [la schermata d'accesso presta gli schermi](/hyprseat/it/guides/login-screen/). Admin e root. |
| `keyboard <postazione> [<layout> [<variante>] \| --forget]` | [il layout di tastiera della postazione](/hyprseat/it/guides/seats/#tastiera) alla schermata d'accesso e nel desktop di Hyprseat. Admin, e chi è entrato lì. |
| `settings [transition on\|off] [notices on\|off] [countdown on\|off] [terminal <programma>\|auto]` | [ciò che vale per tutto il computer](/hyprseat/it/reference/settings/#per-tutto-il-computer). Tutti leggono; gli admin cambiano. |
| `recover` | ridà l'input che nessuna postazione tiene (lasciato da un servizio morto) e riabilita le porte che un ricollegamento ha lasciato spente. Admin e root. |
| `doctor [--json]` | cosa serve a una postazione e cosa manca; non cambia nulla. `--json` per i programmi, con le versioni in uso. |
| `report [<file>]` | scrive cosa allegare a una segnalazione di bug (`hyprseat-report.txt` se non dici altro): versioni, `doctor`, schede grafiche e connettori, l'albero USB e i dispositivi Bluetooth connessi (senza numeri di serie), quanti admin, utenti, postazioni e setup, le ultime righe del log del servizio. Nomi degli account, cartelle home, il nome del computer e gli indirizzi hardware vengono sostituiti. Leggilo prima di allegarlo. |
| `pieces [--conf]` | stampa [ciò che l'interfaccia aggiunge a Hyprland](/hyprseat/it/reference/runtime-pieces/), in Lua o (`--conf`) per hyprland.conf |

## Ambiente

| Variabile | |
|---|---|
| `HYPRSEAT_AGENT` | l'agente dei lease che avvia `provide` (`/opt/hyprseat/bin/hyprseat-lease-agent`) |
| `HYPRSEAT_OVERLAY` | cosa avvia `show` per uno schermo tuo |
