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

| Pagina | Cosa mostra |
|---|---|
| **Postazioni** | ogni postazione: i suoi schermi, il suo utente, i suoi dispositivi; avvia, ferma, apri. Schede fino a sei postazioni, poi un elenco (o come scegli nelle Impostazioni). |
| **Schermi** | ogni monitor, su quale scheda, e chi lo tiene; presta, riprendi, mostra il nome della postazione. |
| **Dispositivi** | i dispositivi USB, gli hub e le porte; dai, condividi, riprendi. |
| **Unità** | chiavette e dischi USB montati per postazioni e condivisioni; espelli. |
| **Setup** | i setup salvati: applica, modifica, elimina; quando parte ognuno. |
| **Persone** | admin e utenti delle postazioni. |
| **Sistema** | cosa controlla `hyprseat doctor`, e le versioni in uso. |
| **Impostazioni** | [le tue e quelle del computer](/hyprseat/it/reference/settings/). |

La prima volta che si apre, accompagna in ciò che serve: la sessione con le patch, il servizio, i
pezzi che aggiunge a Hyprland, l'icona all'accesso.

Anche chi usa una postazione può aprire la finestra, in sola lettura. Delle altre postazioni vede
se sono libere o occupate, non chi c'è; la pagina **Setup** è degli admin.

## Il pannello

Un piccolo pannello accanto alla barra, per ciò che usi spesso: le postazioni, chiavette e
condivisioni, l'audio. Accanto alla barra di Caelestia esce dalla barra, nei suoi colori, come i
pannelli di Caelestia. Si apre anche da solo quando arriva una chiavetta USB (si può spegnere nelle
Impostazioni).

## A una postazione

Chi entra in una postazione ha lo stesso pannello, avviato dal servizio nel suo desktop: le sue
chiavette (con Espelli), il suo audio e volume, i dispositivi che ora sono suoi, **Blocca** ed
**Esci**.

## Notifiche

Ciò che il servizio deve dirti compare tra le notifiche del desktop: una chiavetta che puoi
staccare, un admin che vuole espellerne una tua, una postazione che sta per fermarsi, un
dispositivo arrivato o andato, un disco condiviso con te. `hyprseat notices` elenca quelle degli
ultimi dieci minuti.
