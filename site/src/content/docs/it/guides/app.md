---
title: L'app
description: La finestra, il pannello rapido, l'icona nel tray e le notifiche.
---

L'interfaccia di Hyprseat è una configurazione Quickshell, nei colori del tuo desktop. Gira accanto
alla tua shell (Caelestia, Waybar, qualsiasi) e non ne cambia nulla.

## Aprirla

| Come | Apre |
|---|---|
| `hyprseat-app` | la finestra |
| `hyprseat-app --page devices`, `--seat tv`, `--new-seat` | la finestra, su quella pagina, quella postazione o i passi di Nuova postazione |
| `hyprseat-app --panel` | il pannello rapido |
| `hyprseat-app --background` | solo l'icona nel tray e le notifiche (ciò che avvia il servizio utente) |
| l'icona nel tray | un clic apre il pannello |
| **Super+Alt+P** · **Super+Alt+H** | il pannello · la finestra ([modificabili](/hyprseat/it/reference/runtime-pieces/)) |

L'icona compare in ogni barra con un tray di sistema (uno StatusNotifierItem: Waybar, Caelestia,
KDE…). Il servizio utente `hyprseat-panel` la avvia con la tua sessione.

## La finestra

![La pagina Postazioni: gli schermi disegnati dove stanno, ognuno nel colore della sua postazione, e una riga per ogni postazione](../../../../assets/shots/it/seats.webp)

| Pagina | Cosa mostra |
|---|---|
| **Postazioni** | la stanza: i tuoi schermi dove stanno, nel colore della postazione che li ha, quelli liberi tratteggiati. Sotto, ogni postazione con chi c'è, i suoi dispositivi e il suo stato; la freccia apre la sua pagina, per fermarla, riavviarla o cambiarla. Oltre le otto postazioni parte come elenco: **Stanza** ed **Elenco** scambiano. |
| **Schermi** | ogni monitor, su quale scheda, e chi lo tiene; presta, riprendi, mostra il nome della postazione. |
| **Dispositivi** | i dispositivi USB, gli hub e le porte, e le tastiere e i mouse Bluetooth, anche spenti; dai, condividi, riprendi. |
| **Unità** | chiavette e dischi USB montati per postazioni e condivisioni; espelli. |
| **Setup** | i setup salvati: applica, modifica, elimina; quando parte ognuno. |
| **Persone** | admin e utenti delle postazioni. |
| **Sistema** | cosa controlla `hyprseat doctor`, e le versioni in uso. |
| **Impostazioni** | [le tue e quelle del computer](/hyprseat/it/reference/settings/). |

La prima volta che si apre, accompagna in ciò che serve: la sessione con le patch, il servizio, i
pezzi che aggiunge a Hyprland, l'icona all'accesso.

Anche chi usa una postazione può aprire la finestra: ci trova **Postazioni**, **Unità**, la
**Guida** e le sue **Impostazioni**. Lì apre, espelle e sblocca le sue chiavette, formatta quella
della postazione (una condivisa la formatta un admin), dispone gli schermi della postazione
(**Disposizione…**) e ne sceglie il layout di tastiera (**Layout della tastiera…**). Tutto il resto
spetta agli admin. Delle altre postazioni vede se sono libere o occupate, non chi c'è.

## Il pannello

Un piccolo pannello accanto alla barra, per ciò che usi spesso. Accanto alla barra di Caelestia esce
dalla barra, nei suoi colori, come i pannelli di Caelestia. Alla Principale un admin ci trova:

- **Setup**: un clic [ne applica uno](/hyprseat/it/guides/setups/);
- **Postazioni**: chi c'è in ognuna, e il suo menu: mostrarne il nome sui suoi schermi, **Riavvia**,
  **Ferma…**;
- **I tuoi schermi**: **Presta** uno schermo alle postazioni, **Riprendi** uno che è libero;
- **Schermata di accesso**: se [presta gli schermi](/hyprseat/it/guides/login-screen/);
- **Nuova postazione…**.

Non ha né chiavette né volume. Le chiavette date a una postazione o condivise sono nella finestra, in
**Unità** (la apre il pulsante in alto); a quelle del tuo desktop e al volume pensa il tuo desktop,
come sempre.

![Il pannello alla Principale: i setup, le postazioni e gli schermi da prestare o riprendere](../../../../assets/shots/it/panel.webp)

## A una postazione

Anche chi entra in una postazione ha un pannello, avviato dal servizio nel suo desktop, con ciò che
è suo:

- **Unità**: le sue chiavette, da aprire o da staccare dopo **Espelli**;
- il volume, e quale uscita suona quando ce n'è più d'una;
- **Su questa postazione**: la tastiera, il mouse e gli altri suoi dispositivi; **Condiviso con
  te**: ciò che usano anche altri;
- **Blocca** ed **Esci**.

![Il pannello alla postazione tv: una chiavetta da espellere, i dispositivi che ci sono, ciò che è condiviso, Blocca ed Esci](../../../../assets/shots/it/at-a-seat.webp)

## Notifiche

Ciò che il servizio deve dirti compare tra le notifiche del desktop: una chiavetta che puoi
staccare, un admin che vuole espellerne una tua, una postazione che sta per fermarsi, un
dispositivo arrivato o andato, un disco condiviso con te. `hyprseat notices` elenca quelle degli
ultimi dieci minuti. A un admin viene detto anche di una postazione che non si è avviata da sola, con
il perché, e di un programma a una delle sue postazioni che ha mostrato l'immagine di un altro schermo
(vedi [Sicurezza](/hyprseat/it/help/security/)): sul suo desktop subito o, se non c'è, la prossima
volta che parte nell'arco di un giorno.
