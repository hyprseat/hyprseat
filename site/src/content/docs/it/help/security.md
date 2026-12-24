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
  ricollegamento software, così niente di aperto prima continua a funzionare). Ciò che inviano la
  sua tastiera e il suo mouse arriva al desktop o alla schermata d'accesso della postazione
  (`EVIOCGRAB`), non alla console di testo del computer
  ([con tre limiti](#cosa-resta-al-sistema)). Un dispositivo spostato a un'altra postazione viene
  revocato (`EVIOCREVOKE`) prima che la nuova lo riceva.
- **Una postazione vede i suoi schermi.** Per il driver della scheda grafica il desktop di una
  postazione potrebbe leggere, e mettere sul proprio schermo, ciò che mostra ogni altro, il tuo
  compreso. Hyprseat carica nel kernel un piccolo programma (BPF) che rifiuta la lettura. Un desktop
  che mette sul suo schermo l'immagine di un altro viene chiuso subito e l'admin di quella
  postazione viene avvisato: l'immagine può comparire lì per un momento, e niente alla postazione
  può leggerla.
- **Niente di interno viene preso.** Tastiere e touchpad integrati, tasti di accensione e
  dispositivi su porte che il firmware dichiara fisse non vengono mai presi: al computer c'è sempre
  una via di ritorno.
- **Il computer resta dell'admin.** Chi usa una postazione non può sospenderlo, spegnerlo o
  riavviarlo, bloccare un admin che lo fa, né cambiarne le console; ciò che lo cambia per tutti (la
  rete, i dischi, software e firmware, l'alimentazione, l'orologio, le smart card) chiede la
  password di un admin. Non arriva nemmeno al Bluetooth: abbinare i dispositivi spetta agli admin,
  e ciò che abbinano arriva a una postazione come Hyprseat lo assegna; uno che è spento, e il suo
  nome, lo vedono solo gli admin finché una postazione non ce l'ha. Hyprseat scrive per questo la
  regola di polkit e la policy del bus di sistema, dalla sua policy.
- **Un servizio stretto.** Accetta un insieme chiuso di operazioni sul suo socket, controlla chi
  chiede (`SO_PEERCRED`) con una policy di root, e non tiene segreti: le password vanno dalla
  schermata d'accesso a PAM e da nessun'altra parte (se il servizio va in crash, non lascia core
  dump), e dei dispositivi Bluetooth abbinati prende il nome e cos'è ognuno, mai le chiavi.
- **La tua configurazione è tua.** Hyprseat non scrive nella configurazione di nessuno; ciò che
  aggiunge a Hyprland lo aggiunge [mentre gira](/hyprseat/it/reference/runtime-pieces/).
- **Audio e archiviazione per utente.** Ogni sessione raggiunge solo il suo audio tramite il
  broker; le chiavette di una postazione sono montate solo per il suo utente.
- **Ogni postazione per sé.** A chi non è admin, il servizio dice di un'altra postazione solo nome,
  numero, colore e se c'è qualcuno: non chi, né i suoi schermi e dispositivi; e nessun setup, perché
  dicono chi siede dove. Vale per ciò che dice Hyprseat: Linux stesso dice comunque a ogni account
  locale chi è entrato e dove (`loginctl`, `who`).

Tutto ciò che rompe una di queste promesse è una vulnerabilità.

## Cosa resta al sistema

Una parte di ciò che un account vede di un altro dipende dal sistema, non da Hyprseat:

- **I kernel senza il modulo di sicurezza di BPF.** Quelli di Arch lo hanno. Su uno che non lo ha
  le postazioni funzionano, ma niente tiene un programma lontano dall'immagine degli altri schermi:
  lo dicono `hyprseat doctor` e la pagina Sistema. Fino ad allora dai una postazione solo a persone
  di cui ti fidi.
- **Quali monitor ci sono.** Una postazione può leggere marca, modello e modalità degli altri
  monitor, non ciò che mostrano.
- **Chi è entrato e dove.** `loginctl`, `who` e `w` mostrano ogni account entrato, a quale
  postazione e da quando.
- **I processi di tutti.** Ogni account vede ogni processo e la sua riga di comando, a meno che
  `/proc` sia montato con `hidepid=`.
- **La console.** Finché lo schermo del computer mostra una console di testo (senza desktop), ciò
  che si scrive a una postazione ne resta fuori, con tre limiti. Un tasto premuto proprio mentre una
  tastiera viene collegata, mentre la postazione si avvia, o mentre qualcuno vi accede o ne esce, può
  ancora arrivarci. Chi carica codice proprio nel desktop della sua postazione (un plugin di
  Hyprland) può annullare questa protezione, e scriverci. Può scriverci anche chi ha un controller
  con qualche tasto normale (volume, tasti multimediali): i suoi programmi lo leggono direttamente, e
  possono fargli inviare qualsiasi tasto. Quindi esci dalle console di testo quando le postazioni
  sono in uso.
- **SysRq.** Lo stesso vale per Alt+R Sist. Tieni `kernel.sysrq` al valore predefinito di systemd
  (16, solo sync) o a 0.
- **La rete locale.** I servizi su `localhost` sono raggiungibili da ogni postazione.
- **Altre regole di polkit.** Una regola in `/etc/polkit-1/rules.d` con un nome che viene prima di
  `50-hyprseat.rules` e che permette qualcosa vince su quella di Hyprseat; è anche il modo in cui
  un admin ridà una cosa a chi usa una postazione.

## Segnalare una vulnerabilità

Segnalala in privato, su GitHub:
[Security → Report a vulnerability](https://github.com/hyprseat/hyprseat/security/advisories/new).
Non aprire una segnalazione pubblica. Di' cosa serve a chi attacca (l'account di un utente delle
postazioni, un utente locale, l'accesso fisico a una porta USB) e cosa ottiene.

Avrai una risposta entro una settimana. Hyprseat è in beta: è supportata solo l'ultima versione, e le
correzioni vanno nella prossima.
