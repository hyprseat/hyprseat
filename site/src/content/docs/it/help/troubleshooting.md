---
title: Risoluzione dei problemi
description: Schermi neri, postazioni in attesa, dispositivi che non rispondono, e come tornare indietro.
---

Comincia da:

```sh
hyprseat doctor     # cosa serve a una postazione e cosa manca; non cambia nulla
hyprseat status     # le postazioni e il loro stato
hyprseat outputs    # gli schermi e chi li tiene
```

## Una postazione non mostra nulla ("waiting")

Una postazione aspetta senza immagine quando nessuno le presta uno schermo.

- **Il tuo desktop non presta.** Devi essere entrato in **Hyprland (Hyprseat)**, col servizio
  utente attivo: `systemctl --user status hyprseat-provide`. `hyprseat doctor` dice
  "this session provides its outputs" quando c'è.
- **Nessuno è entrato nella postazione principale.** Prima che tu entri e dopo che esci, solo
  [la schermata d'accesso](/hyprseat/it/guides/login-screen/) può prestare gli schermi, se è attiva.
- **Lo schermo è spento o staccato.** La postazione lo prende appena viene collegato.

## Uno schermo resta nero dopo che una postazione si ferma

È voluto: lo schermo di una postazione fermata resta libero per la prossima, non torna sul tuo
desktop. Lo rimetti con:

```sh
hyprseat reclaim HDMI-A-1
```

## Uno schermo non si può prestare

- È l'ultimo schermo del tuo desktop: quello resta sempre tuo.
- Lo tiene già una postazione: `hyprseat outputs`.

## Un dispositivo non funziona da nessuna parte

Dopo un crash del servizio, un dispositivo può restare isolato senza che nessuna postazione lo
tenga, o una porta può restare spenta dopo un ricollegamento:

```sh
hyprseat recover
```

ridà ciò che nessuna postazione tiene.

## Un dispositivo non si può dare

- **È integrato**: il firmware dichiara la sua porta fissa o cablata. Tastiere e touchpad integrati
  sono la via per rientrare, quindi restano sempre. Se è davvero una porta esterna che il firmware
  descrive male, collega il dispositivo tramite un hub: le porte di un hub sono rimovibili.
- **"the firmware does not say whether its port is removable"**: capita spesso sui PC fissi. Se è
  davvero una porta esterna, root la permette, con la riga `allow-port = 5-1` (la porta che mostra
  `hyprseat devices`) in `/etc/hyprseat/policy.conf` e poi `sudo systemctl restart hyprseatd`: il
  servizio legge quel file quando parte. Le postazioni
  [restano accese](#cosa-tiene-un-riavvio-del-servizio). Un connettore USB 3 ha due porte: ne basta
  una per tutte e due.
- **È l'ultima tastiera o l'ultimo mouse del tuo desktop**: resta, è la via per rientrare.
  Collegane un altro per la postazione.

## Qualcuno non riesce a entrare in una postazione

Quando non è solo una password sbagliata la schermata d'accesso dice perché, se il suo tema mostra
questi messaggi: tra quelli di SDDM, maldives e quello che ha senza un tema lo fanno, maya per un
secondo, elarun mai; nemmeno Breeze, quello di Plasma. Il log del servizio lo dice sempre, nelle
righe `login of "…" refused` (le parole di Hyprseat in inglese): `journalctl -u hyprseatd`.

- **"Account bloccato a causa di 3 accessi non riusciti"**: dopo tre password sbagliate Arch blocca
  l'account per dieci minuti. Un admin può sbloccarlo subito: `sudo faillock --user <utente> --reset`.
- **"non può usare una postazione"**: un admin lo ammette con `hyprseat policy add user <utente>`, o
  nella pagina **Persone**. L'account di un admin non può sedersi a una postazione: a un admin che lo
  vuole serve anche un account normale.
- **"sta già usando la postazione …"**: è entrato in quella postazione; una persona ne usa una alla
  volta.
- **"va prima cambiata"**: la sua password è scaduta. Un admin gliene dà una nuova con
  `sudo passwd <utente>`.
- **"Questo account non ha una password"**: chiunque davanti a quello schermo potrebbe usarlo. Un admin
  gliene dà una, come sopra. (La schermata d'accesso del computer invece fa entrare un account così.)
- **"L'accesso ha richiesto troppo tempo"**: ha due minuti per tutto ciò che il computer gli chiede, la
  password e quant'altro è configurato (un dito su un lettore, un codice).

## Una postazione si chiude appena parte, o non mostra la schermata d'accesso

Il suo compositor dice perché: quello del desktop nel journal, quello della schermata d'accesso in un
log di root.

```sh
journalctl -t seat-hyprseat-<postazione>                         # il desktop di chi accede
sudo less /run/hyprseat/seat-hyprseat-<postazione>.greeter.log   # la sua schermata d'accesso
```

Ogni avvio riscrive da capo quello della schermata d'accesso: leggilo prima di riavviare la
postazione. `journalctl -u hyprseatd` dice quando la postazione è partita e quando si è chiusa.

## Una postazione dice "Non risponde"

Il suo desktop non risponde da qualche secondo. Può essere solo occupato: aspetta un minuto. Riprende
da solo, con tutto quello che ci è aperto.

Se non riprende, ferma la postazione (`hyprseat stop <postazione>`), che chiude i suoi programmi, e
riavviala. Cos'è successo lo dicono i due log qui sopra e, finché il suo utente è dentro, anche quello
del suo Hyprland, `/run/user/<uid>/hypr/*/hyprland.log`.

## Una postazione dice "the lockscreen app died"

La sua schermata di blocco si è chiusa, e il suo Hyprland tiene bloccato il desktop. Quello che c'è
scritto lì si fa da una console di testo, che una postazione non ha. Lo fa un admin dal suo desktop;
ciò che era aperto alla postazione lo è ancora:

```sh
sudo -u <utente> XDG_RUNTIME_DIR=/run/user/$(id -u <utente>) \
  /opt/hyprseat/bin/hyprctl --instance 0 eval 'hl.clear_crashed_lockscreen()'
```

## Dopo una sospensione

Ogni postazione ripristina da sola i suoi schermi, poco dopo il risveglio del computer (aspetta
prima che il tuo desktop riprenda la scheda video). `journalctl -u hyprseatd` mostra
"back from a suspend". Se uno schermo resta nero, ferma e riavvia la postazione; se è il tuo
desktop a fare i capricci, esci e rientra.

## Dopo un aggiornamento

Ciò che gira tiene la versione con cui è partito. `hyprseat doctor` dice cosa gira ancora con una
versione più vecchia, e come riavviarlo:

- il servizio: `sudo systemctl restart hyprseatd`, in qualsiasi momento: le postazioni restano
  accese, e chi ci lavora tiene la sua sessione (vedi sotto). Solo l'aggiornamento da una versione
  precedente alla 1.0.0-beta.1 le chiude, una volta: il servizio vecchio non sa passarle. Se aggiorni
  dalla 1.0.0-beta.1, prima fai sbloccare le postazioni bloccate dal loro pannello: la loro schermata
  di blocco si chiude col servizio vecchio, e poi
  [deve sbloccarle un admin](#una-postazione-dice-the-lockscreen-app-died);
- l'interfaccia: `systemctl --user restart hyprseat-panel` oppure, con **Icona e pannello
  all'accesso** spento, `qs kill -c hyprseat` e poi riaprila;
- lo Hyprland del tuo desktop: esci e rientra.

Una ricompilazione che non ha cambiato nulla in un programma non conta.

### Cosa tiene un riavvio del servizio

Il nuovo servizio riprende ogni postazione accesa: il desktop del suo utente (bloccato, se lo era),
i suoi schermi, la sua tastiera e il suo mouse, la sua schermata di accesso. `journalctl -u
hyprseatd` scrive "taken over from the daemon before" per ciascuna. Vale anche se il servizio va in
crash: systemd lo riavvia, e lui riprende le postazioni. Ripartono invece:

- i pannelli delle postazioni, un attimo dopo; un programma aperto da un pannello può chiudersi con lui;
- l'audio degli schermi, dopo una breve pausa; quello mandato a un'altra postazione va ancora lì;
- le chiavette delle postazioni: smontate e rimontate (un file aperto resta leggibile);
- i dispositivi condivisi tra postazioni: non più condivisi, tornano a chi li aveva condivisi, audio
  compreso.

Una postazione che il suo proprietario aveva chiesto di fermare, con il conto alla rovescia in
corso, si ferma. `sudo systemctl stop hyprseatd` (come la disinstallazione e lo spegnimento del
computer) chiude ancora prima ogni postazione.

Per tornare a un Hyprseat più vecchio, ferma prima il servizio (`sudo systemctl stop hyprseatd`):
uno più vecchio potrebbe non saper riprendere le postazioni, e le lascerebbe accese senza di lui.

## pacman rifiuta l'aggiornamento del sistema

```text
errore: impossibile eseguire l'operazione richiesta (impossibile soddisfare le dipendenze)
:: l'installazione di hyprutils (0.15.0-1) interrompe la dipendenza 'libhyprutils.so=13-64' richiesta da hyprseat-compositor
```

L'Hyprland di Hyprseat è compilato con le librerie del sistema, e non partirebbe con un'altra versione
di una di loro: i pacchetti dipendono dalle versioni con cui sono stati compilati, così pacman si
ferma prima. Hyprseat si può ricompilare solo quando la libreria nuova c'è. Quindi aggiorna saltando
quel solo controllo, con le parole che ha scritto pacman (un `--assume-installed` per ogni riga), poi
ricompila tutti e due i pacchetti:

```sh
sudo pacman -Syu --assume-installed 'libhyprutils.so=13-64'
yay -S --rebuild hyprseat hyprseat-compositor   # o hyprseat-git hyprseat-compositor-git
```

Tra un comando e l'altro non uscire e non riavviare il computer. Ciò che gira resta acceso, ma nessuno
può entrare in una postazione, e il tuo desktop partirebbe sull'Hyprland normale, se è installato,
senza prestare niente. `hyprseat doctor` dice quando il compositor di Hyprseat parte di nuovo.

Se la ricompilazione non riesce, forse questo Hyprseat non conosce ancora la libreria nuova:
[segnalalo](#segnalare-un-problema), e intanto entra nella sessione **Hyprland** normale.

Mentre yay aggiorna proprio Hyprseat, lo stesso errore può comparire a metà strada, su
`hyprseat-compositor=…`: non c'è niente da fare, yay va avanti e installa insieme i due pacchetti.

## La schermata d'accesso non compare

Da una console di testo (Ctrl+Alt+F3), accedi e ridai a SDDM la sua schermata d'accesso:

```sh
sudo rm /etc/sddm.conf.d/hyprseat.conf && sudo systemctl restart sddm
```

## Il tuo desktop fa i capricci

La sessione **Hyprland** normale è ancora in SDDM, intatta: sceglila per entrare senza il
compositor di Hyprseat. Lì di Hyprseat gira solo il servizio, che tiene i dispositivi delle
postazioni finché non le fermi.

## Segnalare un problema

[Apri una segnalazione](https://github.com/hyprseat/hyprseat/issues/new/choose) e allega il
resoconto:

```sh
hyprseat report    # scrive hyprseat-report.txt
```

Contiene le versioni, ciò che dice `doctor`, le schede grafiche e i loro connettori, l'albero USB e
i dispositivi Bluetooth connessi, quante postazioni e quanti setup ci sono, e le ultime righe del
log del servizio. Nomi degli account, cartelle home, il nome del computer e gli indirizzi hardware
vengono sostituiti, e i numeri di serie non vengono mai letti. Contiene comunque i nomi dei tuoi
dispositivi e dei tuoi schermi: leggilo prima.
