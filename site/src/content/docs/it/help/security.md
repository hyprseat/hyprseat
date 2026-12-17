---
title: Sicurezza
description: Cosa promette Hyprseat, e come segnalare una vulnerabilità.
---

Hyprseat fa girare un servizio come root (`hyprseatd`) che dà ad altri utenti schermi, dispositivi
di input, archiviazione e audio, e apre le loro sessioni con PAM. Un difetto lì può far arrivare un
utente alla tastiera, ai file o alla sessione di un altro, o a root.

## Cosa promette Hyprseat

- **Nessun privilegio a chi usa una postazione.** Non è mai root e non riceve gruppi in più; non
  apre mai da sé un nodo di dispositivo. Il suo compositor riceve descrittori dal servizio; gli
  altri nodi gli vengono aperti con ACL, e richiusi quando il dispositivo si sposta.
- **Input isolato.** L'input di una postazione è isolato da ogni altra sessione (regole udev e un
  ricollegamento software, così niente di aperto prima continua a funzionare). Un dispositivo
  spostato a un'altra postazione viene revocato (`EVIOCREVOKE`) prima che la nuova lo riceva.
- **Niente di interno viene preso.** Tastiere e touchpad integrati, tasti di accensione e
  dispositivi su porte che il firmware dichiara fisse non vengono mai presi: al computer c'è sempre
  una via di ritorno.
- **Il computer resta dell'admin.** Chi usa una postazione non può sospenderlo, spegnerlo o
  riavviarlo (polkit e logind).
- **Un servizio stretto.** Accetta un insieme chiuso di operazioni sul suo socket, controlla chi
  chiede (`SO_PEERCRED`) con una policy di root, e non tiene segreti: le password vanno dalla
  schermata d'accesso a PAM e da nessun'altra parte.
- **La tua configurazione è tua.** Hyprseat non scrive nella configurazione di nessuno; ciò che
  aggiunge a Hyprland lo aggiunge [mentre gira](/hyprseat/it/reference/runtime-pieces/).
- **Audio e archiviazione per utente.** Ogni sessione raggiunge solo il suo audio tramite il
  broker; le chiavette di una postazione sono montate solo per il suo utente.

Tutto ciò che rompe una di queste promesse è una vulnerabilità.

## Segnalare una vulnerabilità

Segnalala in privato, su GitHub:
[Security → Report a vulnerability](https://github.com/hyprseat/hyprseat/security/advisories/new).
Non aprire una segnalazione pubblica. Di' cosa serve a chi attacca (l'account di un utente delle
postazioni, un utente locale, l'accesso fisico a una porta USB) e cosa ottiene.

Avrai una risposta entro una settimana. Hyprseat è in alpha e non ha ancora versioni supportate: le
correzioni vanno nella prossima.
