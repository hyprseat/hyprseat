---
title: Concetti
description: Il tuo desktop e le postazioni, lease, claim, la policy e gli account.
---

## Il tuo desktop e le postazioni

**Il tuo desktop** è la sessione Hyprland in cui entri come sempre, quella dell'admin. Hyprseat lo
chiama `seat0`. Possiede la scheda video e ogni dispositivo che nessuno ha dato via.

Una **postazione** è uno o più monitor e qualche dispositivo USB, con un nome (`tv`, `desk`).
Mostra una schermata d'accesso, poi il desktop Hyprland completo di chi entra, con la sua
configurazione, le sue app e i suoi file. Quando esce, la postazione torna alla schermata
d'accesso e tiene i suoi dispositivi. Le postazioni girano insieme, tante quanti sono gli schermi,
ognuna con un numero (da 1 a 16) e un colore che compaiono ovunque si veda la postazione.

Una postazione vive separata dal tuo desktop. Se il tuo desktop va in crash, le postazioni
continuano senza immagine e riprendono i loro schermi quando torna.

## Schermi: i lease

Gli schermi di una postazione sono **prestati** dal tuo desktop, con un lease DRM: il kernel lascia
che il compositor della postazione guidi quel monitor direttamente, sulla stessa scheda video,
senza copie e senza streaming.

- `hyprseat lend <output>` toglie uno schermo dal tuo desktop e lo tiene pronto per le postazioni,
  finché non lo riprendi o esci: se ricarichi la configurazione di Hyprland resta prestato. L'ultimo
  schermo del tuo desktop non viene mai prestato.
- `hyprseat provide`, che gira nella tua sessione come servizio utente `hyprseat-provide`, passa i
  lease al servizio quando una postazione ne ha bisogno.
- Quando una postazione si chiude, il suo schermo **non** torna da sé sul tuo desktop: resta libero
  per la prossima. `hyprseat reclaim <output>` lo rimette.
- Gli schermi di una postazione vengono tutti da una scheda video.

## Dispositivi: i claim

Un **claim** è la parte dell'albero USB che una postazione tiene:

| Claim | Significa |
|---|---|
| `3-7:1532:0098` (`porta:vendor:product`) | quel dispositivo. Un hub: con tutto ciò che è collegato, ora o dopo. |
| `3-10` (`porta`) | qualunque cosa sia collegata a quella porta. |
| `bt:a4:c1:38:0e:5f:21` (`bt:indirizzo`) | quella tastiera o quel mouse Bluetooth, già associato, da qualunque adattatore; può essere spento. |

`hyprseat devices` elenca le porte e cosa c'è sopra. Un dispositivo può essere:

- **assegnato** a una postazione: solo lei lo vede. Staccato e ricollegato sulla stessa porta,
  resta suo.
- **condiviso** con le postazioni che scegli, anche il tuo desktop (`seat0`): cuffie nell'audio di
  ognuna, una webcam aperta a ognuna, una alla volta, una chiavetta montata per ognuna (in sola
  lettura per alcune).

L'input di una postazione non arriva mai a un'altra sessione: il servizio imposta regole udev e
ricollega la porta via software, così niente di aperto prima continua a funzionare.

Mai presi: tastiere e touchpad integrati, tasti di accensione, dispositivi interni e porte che il
firmware dichiara fisse.

## La policy

`/etc/hyprseat/policy.conf`, di root, dice chi può fare cosa:

| Ruolo | Può |
|---|---|
| `admin` | creare postazioni e cambiare quelle che ha avviato, prestare schermi, dare dispositivi, modificare la policy, sospendere e spegnere il computer |
| `user` | sedersi a una postazione (mai root, mai admin) |
| `greeter` | l'account di sistema con cui girano le schermate d'accesso delle postazioni (`hyprseat-greeter`) |
| `lender` | un account la cui sessione può prestare schermi senza essere admin (`sddm`, quando [la schermata d'accesso presta gli schermi](/hyprseat/it/guides/login-screen/)) |

Si modifica con `hyprseat policy add|remove <ruolo> <nome>`, o dalla pagina **Persone** dell'app.
Le porte di cui il firmware non dice nulla si possono permettere a mano, da root: la riga
`allow-port = 5-1` (una che dichiara fissa o cablata resta integrata: un hub collegato lì funziona),
poi `sudo systemctl restart hyprseatd`, perché il servizio legge il file quando parte. Le postazioni
[restano accese](/hyprseat/it/help/troubleshooting/#cosa-tiene-un-riavvio-del-servizio).

Ogni admin vede tutte le postazioni, ma solo chi ne ha avviata una, o root, può fermarla, spostarne
i dispositivi, condividere con lei o mandarle l'audio. Una postazione che un setup ha avviato da sé
è di chi ha salvato il setup. A un altro admin viene detto "seat tv belongs to someone else"
(nell'app "la postazione tv è di qualcun altro"): `sudo hyprseat stop tv` la ferma lo stesso, e poi
la avvia come sua.

Chi usa una postazione non sospende, non spegne e non riavvia mai il computer. Sospendere spetta
all'admin; al ritorno, ogni postazione riprende a funzionare.

Delle postazioni che non sono sue, chi usa una postazione vede solo il nome, il numero e il colore,
e se c'è qualcuno: non chi, né gli schermi e i dispositivi della postazione. I setup, che dicono chi
siede dove, sono degli admin. Questo è ciò che dice Hyprseat; Linux stesso dice comunque a ogni
account locale chi è entrato e dove (`loginctl`, `who`).

## I pezzi

| Pezzo | Gira come | Fa |
|---|---|---|
| `hyprseatd` | root | il servizio: isola i dispositivi, fa girare il compositor di ogni postazione, apre le sessioni con PAM, monta le chiavette, instrada l'audio |
| `hyprseat` | chiunque | la riga di comando |
| `hyprseat-app` | chiunque | l'interfaccia (Quickshell) e la sua icona nel tray |
| `hyprseat provide` | tu | presta gli schermi del tuo desktop |
| Hyprland e Aquamarine con le patch | l'utente di ogni postazione | il compositor di ogni postazione, in `/opt/hyprseat` |
| un PipeWire di sistema | `hyprseat-audio` | il broker dell'audio: dà a ogni sessione solo l'audio che è suo |
