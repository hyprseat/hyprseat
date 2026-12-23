---
title: Dispositivi
description: Dare e condividere dispositivi, chiavette USB, audio e webcam.
---

Vedi [Concetti](/hyprseat/it/start/concepts/#dispositivi-i-claim) per cos'è un claim.

## Trovare il dispositivo

```sh
hyprseat devices     # porte, hub e dispositivi, cos'è ognuno, chi lo tiene
hyprseat identify    # premi un tasto o muovi un mouse: nomina quel dispositivo
```

`devices` elenca anche un dispositivo di una postazione che è staccato, col nome che aveva, e ciò
che il kernel dice di ognuno (batteria, velocità, l'energia che chiede). I numeri di serie non
vengono mostrati.

## Dare e riprendere

```sh
hyprseat assign 3-7:1532:0098 tv   # spostalo ora a una postazione accesa, anche se è in uso
hyprseat unassign 3-7:1532:0098    # ridallo a te
```

Un dispositivo spostato a un'altra postazione viene prima revocato: chi lo teneva aperto smette di
riceverne.

Il tuo desktop tiene sempre una tastiera e un mouse, come tiene uno schermo: gli ultimi restano, sono
la via per rientrare. Tastiere e touchpad integrati non si spostano mai. Su un PC fisso, dove non ce
n'è uno integrato, collega una tastiera e un mouse per ogni postazione.

## Tastiere e mouse Bluetooth

Anche una tastiera o un mouse Bluetooth già associato dal tuo desktop (dalle sue impostazioni, o
con `bluetoothctl`) può andare a una postazione. Si indica col suo indirizzo, `bt:<indirizzo>`, ed è
elencato mentre è connesso, con la batteria quando la dice:

```sh
hyprseat devices                      # bt:a4:c1:38:0e:5f:21 ... keyboard
hyprseat assign bt:a4:c1:38:0e:5f:21 tv
hyprseat start tv --output HDMI-A-1 --device bt:a4:c1:38:0e:5f:21 --device bt:f0:1d:bc:22:7a:40
```

Resta della postazione quando si spegne e si riconnette, da qualunque adattatore. L'associazione
resta tua: Hyprseat non associa, non connette e non dimentica mai un dispositivo. Spostarlo non fa
cadere la connessione: il kernel crea il dispositivo da capo, così chi lo teneva aperto smette di
riceverne. Se è l'ultima tastiera o l'ultimo mouse del tuo desktop, resta, come uno USB.

## Condividere

```sh
hyprseat share 3-8:046d:0aaf tv seat0     # cuffie: nell'audio di tv e nel tuo
hyprseat share 4-5.3:0951:1666 tv:ro      # una chiavetta: tv può solo leggerla
hyprseat unshare 3-8:046d:0aaf
```

Un dispositivo condiviso va alle postazioni nominate, insieme, e a nessun altro (`seat0` è il tuo
desktop):

- una **scheda audio** o un **microfono** compare nell'audio di ognuna, col nome seguito da "(shared)";
- una **webcam** si apre a ognuna;
- una **chiavetta** viene montata per ogni utente (`:ro`: in sola lettura per quella postazione).

L'input non si condivide mai: una tastiera o un mouse appartengono a una postazione alla volta.

## Chiavette USB

Una chiavetta data a una postazione viene montata solo per il suo utente, in
`/run/media/<utente>/<etichetta>`. Una chiavetta condivisa ha una porta d'accesso per ogni utente,
con i file mostrati come suoi.

```sh
hyprseat media                 # i filesystem montati per postazioni e condivisioni
hyprseat eject 4-5.3:0951:1666 # chiudi la tua parte; dice quando si può staccare
hyprseat eject /run/media/$USER/STICK/note.txt   # va bene anche un percorso al suo interno
hyprseat mount 4-5.3:0951:1666 # riaprila
```

`eject` rifiuta finché un tuo programma ha qualcosa aperto lì, e lo nomina; `--force` chiude lo
stesso (ciò che non era salvato si perde). Un admin può chiudere la parte di un altro con
`--user <utente>`; con `--wait` gli viene detto quali suoi file sono aperti, e viene espulsa da
sola quando li chiude.

In un file manager, un'azione personalizzata `hyprseat eject %f` espelle la chiavetta su cui sta
un file.

### Chiavette cifrate

Una chiavetta cifrata con LUKS (come la fanno Dischi di GNOME o `cryptsetup luksFormat`) compare
**bloccata** in Unità. **Sblocca…** chiede la sua passphrase, e poi si apre come ogni chiavetta. Si
blocca di nuovo quando viene espulsa, quando la postazione si ferma, quando passa a un'altra
postazione o viene staccata: chi la riceve dopo scrive di nuovo la passphrase.

```sh
hyprseat unlock 4-5.3:0951:1666   # chiede la passphrase, senza mostrarla mentre scrivi
```

La passphrase va al servizio e da lì a `cryptsetup`, sul suo standard input: mai in una riga di
comando o in un log. La sbloccano gli admin e chi ha la chiavetta.

### Formattare

**Formatta…** in Unità, oppure `hyprseat format`, cancella una chiavetta e ci crea un filesystem
nuovo:

| | |
|---|---|
| exFAT (di default) | si apre su Windows, macOS, Linux, TV e fotocamere; file di qualsiasi dimensione |
| FAT32 | si apre quasi ovunque, anche su dispositivi vecchi; file fino a 4 GB |
| ext4 | solo Linux: tiene proprietari e permessi |

```sh
hyprseat format 4-5.3:0951:1666 --fs exfat --label FOTO   # chiede di scrivere yes; --yes lo salta
```

Rifiuta finché qualcosa è aperto lì. L'utente di una postazione formatta la chiavetta della sua
postazione; una condivisa, un admin. exFAT vuole `exfatprogs`, FAT32 `dosfstools`.

## Audio

L'audio di ogni schermo (HDMI, DisplayPort) **segue il suo monitor**: la postazione che lo tiene,
o gli admin quando nessuna lo tiene.

```sh
hyprseat audio                      # dove va l'audio di ogni schermo
hyprseat audio HDMI-A-1 desk        # mandalo a un'altra postazione, finché quella resta accesa
hyprseat audio HDMI-A-1 follow      # torna a seguire il suo monitor
```

Una postazione senza audio proprio sente solo ciò che le viene dato o condiviso; lo stesso per un
microfono.

Su un portatile, uno schermo sulle porte della grafica integrata (spesso quelle USB-C) ha l'audio
nella stessa scheda audio degli altoparlanti e del microfono. Quella scheda resta tua: Hyprseat fa
suonare l'audio della postazione solo sull'uscita di quello schermo, e solo mentre l'utente di una
postazione lo sente. Nel frattempo l'uscita di quello schermo compare ancora nelle tue impostazioni
audio; se la scegli lì non suona finché suona la postazione (suona chi comincia prima).
