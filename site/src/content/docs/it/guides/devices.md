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
vengono mostrati. `identify` sente anche una tastiera o un mouse Bluetooth che accendi mentre aspetta.

Nell'app sono nella pagina **Dispositivi**, per postazione o per porta, e **Trova premendo un tasto** è
`identify`:

![La pagina Dispositivi: quelli della Principale, quelli che restano e quelli che si possono spostare](../../../../assets/shots/it/devices.webp)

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
con `bluetoothctl`) può andare a una postazione, anche prima che tu lo accenda. Se l'hai associato
con `bluetoothctl`, rendilo anche fidato (`trust <indirizzo>`): altrimenti può non connettersi da
solo quando lo accendi. Si indica col suo indirizzo, `bt:<indirizzo>`, ed è elencato con la batteria
quando la dice:

```sh
hyprseat devices                      # bt:a4:c1:38:0e:5f:21 ... keyboard
hyprseat assign bt:a4:c1:38:0e:5f:21 tv
hyprseat start tv --output HDMI-A-1 --device bt:a4:c1:38:0e:5f:21 --device bt:f0:1d:bc:22:7a:40
```

Uno che non è connesso è elencato come `off` (spento); finché una postazione non ce l'ha, lo vedono
solo gli admin. Dato a una postazione, ci va quando lo accendi. Hyprseat trova quelli associati nei
file di BlueZ: di ognuno prende il nome e cos'è, mai le chiavi dell'associazione.

Resta della postazione quando si spegne e si riconnette, da qualunque adattatore. L'associazione
resta tua: Hyprseat non associa, non connette e non dimentica mai un dispositivo. Un dispositivo di
una postazione che non è più associato, o che lo era con un adattatore che il computer non ha più, è
elencato come `unpaired` (non associato): associalo di nuovo e torna alla sua postazione, o toglilo
alla postazione con `unassign`.

Spostarlo non fa cadere la connessione: il kernel crea il dispositivo da capo, così chi lo teneva
aperto smette di riceverne. Se è l'ultima tastiera o l'ultimo mouse del tuo desktop, resta, come uno
USB, anche mentre è spento.

## Condividere

```sh
hyprseat share 3-8:046d:0aaf tv seat0     # cuffie: nell'audio di tv e nel tuo
hyprseat share 4-5.3:0951:1666 tv:ro      # una chiavetta: tv può solo leggerla
hyprseat unshare 3-8:046d:0aaf
```

Un dispositivo condiviso va alle postazioni nominate, insieme, e a nessun altro (`seat0` è il tuo
desktop):

- una **scheda audio** o un **microfono** compare nell'audio di ognuna, col nome seguito da "(shared)";
- una **webcam** si apre a ognuna, una alla volta: mentre una la usa, le altre la trovano occupata;
- una **chiavetta** viene montata per ogni utente (`:ro`: in sola lettura per quella postazione).

Un hub si condivide con tutto quello che c'è sopra: in Unità, **Condivisioni…** e **Smetti di
condividere** su una chiavetta che sta lì riguardano l'hub.

L'input non si condivide mai: una tastiera o un mouse appartengono a una postazione alla volta. Quelli
su un hub che condividi non scrivono per nessuno finché è condiviso: un hub con gli ultimi del tuo
desktop non si può condividere.

![Condividere un paio di cuffie: quali postazioni le usano](../../../../assets/shots/it/share.webp)

## Chiavette USB

Una chiavetta data a una postazione viene montata solo per il suo utente, in
`/run/media/<utente>/<etichetta>`. Una chiavetta condivisa ha una porta d'accesso per ogni utente,
con i file mostrati come suoi.

```sh
hyprseat media                 # cosa è aperto per postazioni e condivisioni, e cosa non si apre
hyprseat eject 4-5.3:0951:1666 # chiudi la tua parte; dice quando si può staccare
hyprseat eject /run/media/$USER/STICK/note.txt   # va bene anche un percorso al suo interno
hyprseat mount 4-5.3:0951:1666 # riaprila
```

![La pagina Unità: una chiavetta con due file aperti, un disco condiviso, una chiavetta che si può staccare](../../../../assets/shots/it/drives.webp)

`eject` rifiuta finché un tuo programma ha qualcosa aperto lì, e lo nomina; `--force` chiude lo
stesso (ciò che non era salvato si perde). Un admin può chiudere la parte di un altro con
`--user <utente>`; con `--wait` gli viene detto quali suoi file sono aperti, e viene espulsa da
sola quando li chiude.

In un file manager, un'azione personalizzata `hyprseat eject %f` espelle la chiavetta su cui sta
un file.

Una scheda nel suo lettore qui è come una chiavetta: espellila prima di toglierla. Se non lo fai, i
suoi file si chiudono e ciò che non era ancora scritto sulla scheda si perde; la scheda che metti dopo
non ne viene toccata, e si apre da sola.

### Una chiavetta che non si apre

Unità, e `hyprseat media`, dicono perché:

| | |
|---|---|
| **Sola lettura** | Non è stata espulsa dove è stata usata l'ultima volta (anche se è stata staccata da una postazione), oppure contiene errori. I suoi file si aprono, ma non ci si scrive niente. Per scriverci di nuovo [controllala](#controllare-una-chiavetta): espellerla adesso non cambia nulla. |
| **Forse va riparata** | Contiene errori che la tengono chiusa. [Controllarla](#controllare-una-chiavetta) può salvare quello che contiene. |
| **Un programma la tiene ancora aperta** | Da prima che venisse espulsa comunque, o che cambiasse posto. Si apre appena quel programma chiude i suoi file, oppure quando la scolleghi e la ricolleghi. |
| **Non ci sono tutti i suoi dischi** | Il suo filesystem sta su più dischi (btrfs). Si apre quando sono tutti collegati alla postazione. |
| **Protetta da scrittura** | Non si apre senza prima scriverci qualcosa. Sposta il suo interruttore di blocco, poi ricollegala. |
| **Riavvia il computer** | La chiavetta è a posto: il sistema del computer è stato aggiornato, e finché non viene riavviato non può aprire un tipo di unità in più. |
| **Un altro tipo di unità** | È fatta per qualcosa che Hyprseat non apre: il disco di un Mac (APFS, HFS+), uno con BitLocker, un disco di un RAID o di LVM. I suoi file possono essere a posto: collegala a un computer che la apre. |
| **Non ci si riconosce niente** | Può essere nuova, cifrata in un modo che Hyprseat non conosce (VeraCrypt), o danneggiata. |

Nessuna di queste è una chiavetta vuota: formattarla cancella quello che contiene.

#### Controllare una chiavetta

Mentre non è a nessuna postazione, e nemmeno aperta sul tuo desktop:

- una di Windows (NTFS, exFAT, FAT): su Windows, clic destro, *Proprietà*, *Strumenti*,
  *Controlla*. Su Linux, per NTFS, `sudo ntfsfix -d /dev/sdb1`: senza `-d` resta segnata, e si apre
  ancora in sola lettura;
- una di Linux (ext4, btrfs…): con il suo strumento, `sudo fsck /dev/sdb1` per ext4.

Un computer Windows con l'*avvio rapido* attivo lascia così un disco ogni volta che si spegne:
riavvialo, invece di spegnerlo, poi espelli il disco.

### Chiavette cifrate

Una chiavetta cifrata con LUKS (come la fanno Dischi di GNOME o `cryptsetup luksFormat`) compare
**bloccata** in Unità. **Sblocca…** chiede la sua passphrase, e poi si apre come ogni chiavetta. Si
blocca di nuovo quando viene espulsa, quando la postazione si ferma, quando passa a un'altra
postazione o viene staccata: chi la riceve dopo scrive di nuovo la passphrase. Se la passphrase è
giusta e quello che c'è dentro non si apre, dice perché, per gli stessi motivi di
[ogni altra](#una-chiavetta-che-non-si-apre), e continua a dirlo accanto a **Sblocca…**.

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

Prima di chiedere dice quale chiavetta è, quanto è grande e che cosa c'è sopra. Cancella solo quella:
se è stata scollegata, o se quando rispondi al suo posto ce n'è un'altra, non cancella niente. Su un
hub indica la chiavetta, non l'hub; in un lettore con più di un alloggiamento lascia solo la scheda da
formattare. Un nome ha al massimo 11 lettere (16 su ext4, dove quelle accentate contano doppio).

Rifiuta finché qualcosa è aperto lì. Finché non è pronta non si può spostare né condividere, e nemmeno
l'hub su cui sta; una postazione che fermi la aspetta, al massimo un minuto. Tolta prima, resta
cancellata e va formattata di nuovo.

L'utente di una postazione formatta la chiavetta della sua postazione; una condivisa, un admin. exFAT
vuole `exfatprogs`, FAT32 `dosfstools`.

## Audio

L'audio di ogni schermo (HDMI, DisplayPort) **segue il suo monitor**: la postazione che lo tiene,
o gli admin quando nessuna lo tiene.

```sh
hyprseat audio                      # dove va l'audio di ogni schermo
hyprseat audio HDMI-A-1 desk        # mandalo a un'altra postazione, finché quella resta accesa
hyprseat audio HDMI-A-1 follow      # torna a seguire il suo monitor
```

Hyprseat trova l'audio di uno schermo dal nome che il suo monitor dichiara. **Due monitor che
dichiarano lo stesso nome**, come due dello stesso modello, non si distinguono finché sono collegati
entrambi: nessuno dei due ha audio, e `hyprseat audio` non li elenca. Dai alla postazione cuffie o
casse sue, o usa un monitor diverso.

Una postazione senza audio proprio sente solo ciò che le viene dato o condiviso; lo stesso per un
microfono.

Dove una postazione ha più uscite suonano per prime le cuffie o le casse collegate lì, poi il suo
schermo, ciò che le è stato mandato, ciò che è condiviso con lei. Il suo utente può sceglierne
un'altra nel pannello, e ognuna tiene il suo volume.

Su un portatile, uno schermo sulle porte della grafica integrata (spesso quelle USB-C) ha l'audio
nella stessa scheda audio degli altoparlanti e del microfono. Quella scheda resta tua: Hyprseat fa
suonare l'audio della postazione solo sull'uscita di quello schermo, e solo mentre l'utente di una
postazione lo sente. Nel frattempo l'uscita di quello schermo compare ancora nelle tue impostazioni
audio; se la scegli lì non suona finché suona la postazione (suona chi comincia prima).
