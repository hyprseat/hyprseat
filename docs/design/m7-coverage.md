# M7 — Dal mockup a Hyprseat: cosa c'è, cosa manca

Il mockup approvato il 16/12 (28 tavole) è il
contratto di M7. Ogni controllo e ogni informazione che mostra è qui, con da dove arriva.
M7 è finito quando ogni riga è ✅ e verificata nell'interfaccia vera.

Legenda:
- **API** — c'è già nel daemon (`op` di `daemon/src/api.rs`) o nella CLI;
- **UI** — solo interfaccia: il dato c'è, o lo ricava il bridge/QML (file, `hyprctl`, logind, sysfs);
- **NUOVO** — serve lavoro nel daemon o nel bridge, descritto in «Lavoro nel daemon e nel bridge»;
- **FIX MOCKUP** — il mockup prometteva una cosa falsa o non fattibile: si implementa la versione
  corretta indicata.

## Architettura (dal piano rev. 4, confermata)

- `quickshell/hyprseat/`: config Quickshell, istanza separata `qs -c hyprseat` (pannello, finestra,
  schermata dei passaggi, Mostra).
- `hyprseat-app --bridge`: processo Rust, JSON a righe su stdin/stdout; inoltra le op, gli eventi `watch`,
  e i dati che QML non legge da solo (logind, sysfs, `doctor`, account, versioni). Traduce i
  messaggi del servizio (`i18n::service`).
- Tray in Rust (`gui/src/tray.rs`), dentro il bridge: c'è finché l'interfaccia gira; i clic
  arrivano all'interfaccia come evento `tray` (niente `qs ipc`).
- `hyprseat-app` senza GTK: ponte (`--bridge`) e lanciatore (`--page`, `--seat`, `--new-seat`,
  `--panel` chiamano l'IPC dell'interfaccia, avviandola se non gira; `--background` la avvia e
  basta: l'unità utente e il daemon nelle postazioni).
- Pezzi a runtime con `hyprctl` (sintassi Lua o hyprlang a seconda della config dell'utente).

## Pannello con Caelestia

Superficie layer-shell nostra, non dentro Caelestia (i suoi file non si toccano):
- bordo della barra da `hyprctl monitors -j` → `reserved[0]` (oggi 60 px su eDP-1), lato dal
  lato riservato più largo;
- altezza dal cursore al momento di `Activate` (Caelestia chiama `activate()` senza coordinate);
- angoli concavi disegnati da noi fuori dal rettangolo; un pixel sopra il bordo sfumato della
  barra, così tra le due non si vede una riga;
- colori da `~/.local/state/caelestia/scheme.json`, arrotondamento/spessore/trasparenza da
  `~/.config/caelestia/shell.json` (`border.rounding`, `border.thickness`,
  `appearance.transparency`), ricaricati quando cambiano; opaco quanto la barra: `base`, 0,1 in
  meno con lo schema chiaro (come il `Colours.qml` di Caelestia);
- blur con `layer_rule` a runtime sul namespace `hyprseat`, sempre `xray` (sfoca ciò che sta
  sotto i layer, come la barra: senza, la barra sfocata nel pannello faceva una fascia sul bordo)
  e `no_anim` (l'animazione dei layer di Hyprland lo trascinava sopra la barra);
- movimento di Caelestia (i popout della sua barra): la superficie cresce dalla barra e il
  contenuto scorre dentro, tagliato al bordo, 500 ms × la sua scala dei tempi sulla curva
  espressiva `(0.38, 1.21, 0.22, 1)`, uguale all'indietro quando si chiude;
- chiusura con `HyprlandFocusGrab` (clic fuori) ed Esc;
- con Caelestia l'icona non espone il menu dbusmenu (Caelestia lo mostrerebbe come suo popout
  al passaggio del mouse, sopra al pannello): clic sinistro pannello, destro finestra.
  Con le altre barre il menu resta.

## Panoramica

| Elemento | Fonte |
|---|---|
| Icona nella barra (tray), apre/chiude il pannello | ✅ bridge (`tray.rs`), evento `tray`; `tests/ui/tray.sh` |
| Finestra flottante, centrata, bordo primario | ✅ NUOVO: pezzo a runtime `window_rule` |
| Finestra in sola lettura per chi non è admin (occhio nell'intestazione, azioni nascoste) | ✅ API `policy` |
| Chi sei: avatar, ruolo, postazione | ✅ API `status` + `policy` |

## Fondamenta

| Elemento | Fonte |
|---|---|
| Componenti (pulsanti, chip 1–16, stati, switch, seg, volume, campi, menu, conferme, snackbar, avviso servizio fermo) | ✅ UI |
| Colori: sorgenti in ordine Caelestia → matugen → wallust/pywal → accento GTK → bordo Hyprland → Hyprseat | ✅ UI (file; `gsettings`, `hyprctl getoption` via bridge); per matugen il modello `packaging/matugen/hyprseat.json` (installato in `/opt/hyprseat/share/hyprseat/matugen`, da aggiungere a `config.toml`: README) |
| Ricavare lo schema M3 da 1–2 colori (accento, bordo) | ✅ UI (port in JS delle tonalità M3) |
| 16 colori delle postazioni (OKLCH, angolo aureo dal primario) | ✅ UI |
| Numero stabile per postazione (il chip) e colore scelto | ✅ NUOVO: metadati della postazione |
| Animazioni ricche/misurate; meno movimento se il sistema lo chiede | ✅ UI |

## Pannello rapido

Utente a una postazione:

| Elemento | Fonte |
|---|---|
| Intestazione: chip, nome postazione, «giulia · Samsung TV», apri finestra | ✅ API `status`, `outputs` |
| Chiavette: nome, dimensione, Apri, Espelli → «Puoi staccarla» → Riapri | ✅ API `media`, `eject`, `mount`; NUOVO: dimensione/uso; stato «espulsa» finché è collegata |
| Chiavetta in uso: nomi dei file aperti, Riprova, Espelli comunque | ✅ NUOVO: file aperti; API `eject --force` |
| Volume e uscita (Samsung TV / DualSense) | ✅ UI (Quickshell `Pipewire` nella sessione della postazione) |
| Su questa postazione: dispositivi, «Controller Xbox, scollegato» | ✅ API `status`/`devices`; NUOVO: nome e tipo dei dispositivi rivendicati ma scollegati |
| Condiviso con te (Blue Yeti, dalla Principale) | ✅ API `devices.shared`, `media` |
| Blocca / Esci | ✅ API (`desktop::lock`, `desktop::sign_out`) |
| Servizio fermo: avviso, Riprova, Cosa fare; Blocca/Esci restano | ✅ UI (il bridge segnala il socket assente) |

Admin:

| Elemento | Fonte |
|---|---|
| Setup: pillole, applica con attesa, quello in uso | ✅ API `setups`, `setup-apply` |
| Postazioni: utente · schermo, icona di stato solo se non attiva, Mostra, Riavvia, Ferma… | ✅ API `status`, `show`, `stop`+`start` (Riavvia = stessi parametri) |
| I tuoi schermi: Presta / Riprendi | ✅ API (`desktop::lend`, `reclaim`) |
| Schermata di accesso presta gli schermi (switch) | ✅ API `login-screen` |
| Nuova postazione | ✅ UI (procedura) |
| Attaccato alla barra di Caelestia / flottante sotto l'icona con altre barre | ✅ UI (vedi sopra) |

## Finestra: Postazioni

| Elemento | Fonte |
|---|---|
| Fascia Principale: schermi tuoi, schermo prestato e libero con Riprendi, Apri | ✅ API `outputs` + `hyprctl monitors` |
| Schede/elenco (automatico oltre 6), fino a 16 | ✅ UI |
| Stato: Attiva, Bloccata, Schermata di accesso, Schermo spento, In avvio, Errore | ✅ `status.state` (API); bloccata = logind `LockedHint`; schermo spento = `dpms` del connettore in sysfs (bridge); **in più** lo stato `waiting` dell'API: «Aspetta il suo schermo» (manca nel mockup) |
| Persona: «Entrata alle 20:41», «Schermo bloccato da 12 minuti» | ✅ logind `Timestamp` della sessione; minuti da quando il bridge vede `LockedHint` |
| Dispositivi (tag), scollegati in giallo, condivisi, unità in sola lettura | ✅ API `status`, `devices`, `media`; NUOVO: nomi degli scollegati |
| Apri / Mostra / Riavvia / Ferma | ✅ API |
| Vuoto: «Ancora nessuna postazione», cosa c'è già e cosa manca, Crea la prima | ✅ API `outputs`, `devices` |
| Fermate di recente: Riavvia com'era, Dimentica | ✅ UI (`recent.rs` di oggi, portato nel bridge) |

## Finestra: una postazione

| Elemento | Fonte |
|---|---|
| Intestazione: avviata alle…, «nel setup Serata»; Mostra / Riavvia / Ferma | ✅ API `status`, `setups.current`; logind |
| Chi + «Cambia persona…» (riavvia con un altro utente) | ✅ API `stop`+`start` |
| Schermi, audio «Con lo schermo / Sulla Principale» | ✅ API `outputs`, `audio` |
| «Aggiungi uno schermo libero» | ✅ API `stop`+`start` con un'uscita in più (la UI dice che riavvia) |
| Chiavette, Espelli… | ✅ API `media`, `eject` |
| Dispositivi ad albero (hub), scollegati, Aggiungi…, Trova premendo un tasto | ✅ API `devices`, `assign`, `identify`; NUOVO: scollegati |
| Condivisi con la postazione, Smetti | ✅ API `share` |
| Dettagli tecnici: seat logind, sessione, compositor, schermi in lease e scheda, log | ✅ API `status`, `outputs.card`; logind |

## Finestra: Schermi

| Elemento | Fonte |
|---|---|
| Mappa proporzionale colorata per postazione, libero tratteggiato | ✅ API `outputs.mode`, `seat` |
| Nome del produttore leggibile (SAM → Samsung) | ✅ UI (`/usr/share/hwdata/pnp.ids`) |
| Icona portatile / monitor / TV / proiettore | ✅ eDP = portatile; NUOVO: dimensione fisica dall'EDID (0 = proiettore, > 80 cm = TV) |
| Dettaglio: chi lo usa, Presta/Riprendi, audio, Mostra, Mostra su tutti | ✅ API |
| Uscite senza schermo (elenco) | ✅ API `outputs.connected` |

## Finestra: Dispositivi

| Elemento | Fonte |
|---|---|
| Per postazione / per porta (bus USB 1/2/3, Interni), ricerca | ✅ API `devices` |
| Filtri per tipo con conteggi (tastiere, mouse e touchpad, controller, audio, webcam, hub) | ✅ NUOVO: `kind` in `api::Device` |
| Resta qui (interni), Condiviso con…, Tutto l'hub, Scollegato | ✅ API `selectable`, `shared`, `hub`; NUOVO: scollegati |
| Porta rivendicata senza niente collegato, Tutta la porta, Libera | ✅ API `status.devices`, `unassign` |
| Sposta (menu postazioni), condividi, Dimentica | ✅ API `assign`, `share`, `unassign` |
| Trova premendo un tasto (anche dispositivi già di una postazione) | ✅ NUOVO: `identify` con `held: true` |

## Finestra: Unità

| Elemento | Fonte |
|---|---|
| Nome, tipo, dimensione, uso, porta | ✅ API `media`; NUOVO: `size`, `used` (statvfs) |
| Chi la tiene: postazione, persona, percorso, permesso | ✅ API `media.doors` + `status` |
| File aperti per ognuno | ✅ NUOVO: file aperti per porta (`/proc/*/fd` sotto il mount) |
| Espelli per me / per <postazione> / Espelli comunque… | ✅ API `eject` (le proprie porte); NUOVO: un admin chiude la porta di un altro utente |
| Condividi… / Condivisioni… / Smetti di condividere | ✅ API `share` |
| Espulsa: «Puoi staccarla», Riapri | ✅ NUOVO: stato espulsa finché collegata; API `mount` |

## Finestra: Setup

| Elemento | Fonte |
|---|---|
| Schede: nome, In uso, quando parte, postazioni con persone, condivisioni, audio | ✅ API `setups` |
| Applica (spento se in uso), Salva ciò che gira ora | ✅ API `setup-apply`, `setup-save` |
| Modifica: nome, Parte, Postazioni, Insieme a; Elimina/Annulla/Salva | ✅ NUOVO: `setup-edit` (definizione completa, anche senza che giri; rinomina) |

## Finestra: Persone

| Elemento | Fonte |
|---|---|
| Aggiungi per nome utente con ruolo; account senza ruolo suggeriti | ✅ API `policy-edit`; UI (account locali con uid ≥ 1000 e shell valida) |
| Gruppi: Admin, Utenti delle postazioni, Prestano gli schermi, Schermata di accesso | ✅ API `policy` |
| In sessione / non in sessione, postazione | ✅ API `status` |
| Lucchetto: unico admin, account di sistema | ✅ UI + il daemon rifiuta di togliere l'ultimo admin (da verificare) |
| «Chi siede a una postazione non può»: spegnere/sospendere | ✅ API (regola polkit `50-hyprseat.rules`: verificato) |
| … prendersi dispositivi o schermi, vedere unità e audio altrui, entrare con altri account | ✅ API (verificato: `assign`/`share`/`audio` solo admin, `media` solo le proprie porte, PAM) |

## Finestra: Sistema

| Elemento | Fonte |
|---|---|
| Controlli del sistema con dettaglio, avvisi con azione | ✅ NUOVO: `hyprseat doctor --json`; più il controllo «nessuna tastiera o mouse libero» |
| Ricontrolla, Copia il rapporto | ✅ NUOVO: lo stesso `doctor --json` |
| Versioni: Hyprseat, Hyprland + patch, Aquamarine + patch, Quickshell | ✅ NUOVO: nel `doctor --json` (patch contate al build) |
| Rimetti a posto | ✅ API `recover` |
| Log: comando, Apri in un terminale | ✅ UI (`xdg-terminal-exec` o `$TERMINAL`) |

## Finestra: Impostazioni

| Elemento | Fonte |
|---|---|
| Colori automatici/scelti, elenco sorgenti con stato e anteprima | ✅ UI |
| Animazioni, Dimensione, Lingua | ✅ UI (`~/.config/hyprseat/app.json`, come oggi) |
| Pannello: dove si apre, attaccato a Caelestia, volume, dispositivi | ✅ UI |
| Integrazione Hyprland: 4 pezzi con switch, comandi mostrati, scorciatoie Libera/Occupata, Cambia | ✅ NUOVO: pezzi a runtime + `hyprseat pieces`; conflitti da `hyprctl binds -j` |
| Per tutto il computer: schermata dei passaggi, schermata di accesso presta, avvisi alle postazioni | ✅ NUOVO: impostazioni globali nel daemon; API `login-screen` |
| Hyprseat x.y, licenza **BSD-3-Clause**, Guida, Sorgente, Segnala un problema | ✅ UI |

## Flussi: Nuova postazione

| Elemento | Fonte |
|---|---|
| 1 Schermi: liberi e della Principale si scelgono, gli altri no; Mostra i nomi | ✅ API `outputs`, `show`, `lend` |
| 2 Dispositivi: premi un tasto / muovi il mouse, tutta la porta, scegli da elenco, cuffie e altro | ✅ API `identify` (esclude i già trovati), `devices` |
| 3 Chi: schermata di accesso (consigliata) o una persona che entra subito; chi è già seduto altrove | ✅ API `start --user`, `status` |
| 4 Nome (proposto), colore tra i 16, audio, setup | ✅ NUOVO: metadati (colore), `setup-edit`; audio: **FIX MOCKUP** «Nessuno» non esiste → «Con lo schermo / Alla Principale» |
| 5 Riepilogo con Cambia e comando equivalente | ✅ UI |
| 6 Avvio: passi veri con i tempi; si può chiudere | ✅ API `start` + eventi `seats` (`starting` → `running`); NUOVO: fase «accesso pronto» se ottenibile, altrimenti `running` |

## Flussi: dialoghi

| Elemento | Fonte |
|---|---|
| Condividi un'unità con più postazioni, sola lettura o lettura e scrittura | ✅ API `share` con `:ro`. **FIX MOCKUP**: «Chi scrive la usa da solo» è falso (più scrittori sono ammessi) → «Se più postazioni scrivono, non aprite lo stesso file insieme» |
| Espelli con file aperti: elenco, Avvisa giulia (aspetta che chiuda), Espelli comunque | ✅ NUOVO: file aperti + `eject` con avviso e attesa |
| Trova premendo un tasto: dispositivo, porta, di chi è, Sposta, Vai al dispositivo | ✅ NUOVO: `identify` con `held: true` |
| Ferma: Chiedi a giulia di uscire (un minuto) / Ferma subito; cosa succede dopo | ✅ NUOVO: `stop` con `grace`; API `stop` |
| Presta: finestre e workspace che si spostano, «tornano dov'erano» | ✅ UI (`hyprctl workspaces`); `lend` li ricorda in `lent.json`, `reclaim` li riporta |
| Cerca (Ctrl K): postazioni, schermi, dispositivi, persone, azioni | ✅ UI |

## Sullo schermo delle postazioni

| Elemento | Fonte |
|---|---|
| Schermata con nome e colore quando parte (con persona / per l'accesso) | ✅ NUOVO: schermata nel compositor della postazione finché greeter o desktop non disegnano |
| … quando si chiude («Ciao, giulia») | ✅ NUOVO: schermata prima di chiudere la sessione |
| Mostra: riquadro sopra quello che c'è, 5 s, anello | ✅ API `show` (+ nuovo disegno in `show.rs`/overlay) |
| Avvisi: unità da staccare, admin vuole espellere, postazione che si ferma, dispositivo arriva/parte, unità condivisa | ✅ NUOVO: eventi per persona + notifiche dal pannello della postazione |

## Primo avvio

| Elemento | Fonte |
|---|---|
| Controlli con dettaglio; servizio spento: comando esatto, Copia, Ricontrolla, Avanti spento | ✅ NUOVO: `doctor --json` |
| Colori trovati, Usa quelli di Hyprseat; aggiunte a Hyprland | ✅ UI + pezzi |
| Persone: account del computer da scegliere, ultimo accesso | ✅ API `policy-edit`; UI (`lastlog2`) |
| «Crea un account nuovo…» | ✅ **FIX MOCKUP**: su Hyprland non c'è uno strumento comune → il comando (`sudo useradd -m <nome>`, `sudo passwd <nome>`) con Copia |
| Pronto: schermo, tastiera o mouse, persona; Crea la prima postazione | ✅ API |
| Salta, lo faccio dopo; non si ripresenta | ✅ UI (`app.json`) |

**Fatto** (`window/pages/WelcomePage.qml`): si apre da sé la prima volta che un admin apre la
finestra, una volta sola. Differenze:
- Controlli: quelli che servono alla prima postazione, più ogni altro che non va; il servizio spento
  torna verde da sé quando risponde, oltre a Ricontrolla.
- Aspetto: i colori della fonte trovata (non solo Caelestia); «Icona e pannello all'accesso» spento e
  spiegato quando l'unità utente non c'è.
- Persone: aggiungere e togliere un account è subito una regola (`policy-edit`), non alla fine.
- Pronto: gli schermi liberi prima di quelli da prestare; «Nessuno scelto» propone anche la
  schermata di accesso.

## Lavoro nel daemon e nel bridge (NUOVO)

1. **Fatto.** `api::Device.kinds` (il primo è quello da mostrare): keyboard, pointer, touchpad, controller, audio, webcam, hub, storage, other.
2. **Fatto.** Dispositivi rivendicati ma scollegati (`present: false`): nome e tipo ricordati in `/var/lib/hyprseat/memory.json`; una porta vuota, con «port» e ciò che c'era.
3. **Fatto.** `api::Output.size_mm` dall'EDID.
4. **Fatto.** `api::Media`: `size`, `used`, `ejected`; `eject` rifiutato risponde `open` (file e programma).
5. **Fatto.** `eject {user, wait}`: un admin chiude la porta di un altro; con `wait` avvisa e aspetta (10 min al più).
6. **Fatto.** `identify {held}`: anche i dispositivi di postazioni e condivisioni, con `seat` e `shared`.
7. **Fatto.** `stop {grace}`: avviso a chi è dentro, poi stop; `sign-out` lo anticipa, `stop` senza `grace` lo fa subito; `status.stopping`.
8. **Fatto.** Daemon: op `notices` ed evento `notices` (unplug, eject-request, stopping, device-added/removed, shared). Interfaccia: `services/Notices.qml` le manda come notifiche del desktop della postazione (`notify-send`); lo stop ha «Esci adesso»; spente da Impostazioni → Avvisi alle postazioni.
9. **Fatto.** Numero e colore in `status` (in `memory.json`); `seat-colour` per sceglierlo (nella nuova postazione).
10. **Fatto.** `setup-edit`: rinomina, quando parte, quali postazioni, condivisioni e audio tenere.
11. **Fatto.** `settings {transition, notices}`: chiunque legge, gli admin cambiano; con gli avvisi spenti, `stop --grace` aspetta comunque.
12. **Fatto.** `hyprseat doctor --json`: controlli con `id`, stato e dettaglio; versioni (Hyprseat, Hyprland e Aquamarine con le patch, Quickshell); «nessuna tastiera o mouse libero».
13. **Fatto.** `hyprseat-app --bridge` (JSON a righe; nell'app, che ha le traduzioni dei messaggi del servizio): op dell'API e proprie (doctor, accounts, recent, forget, lend, reclaim, lock, sign-out, look); eventi di `watch` con i dati, `sessions` (logind: bloccata, ora d'ingresso), `dpms` (finché l'interfaccia si vede: `look`), `service`. Evento `settings` nel daemon.
14. **Fatto.** Pezzi a runtime + `hyprseat pieces`. Li mette la shell (`services/Pieces.qml`):
    `hyprctl eval` (Hyprland 0.57 usa sempre il gestore Lua, anche con un `.conf` esplicito) o
    `hyprctl keyword` sugli Hyprland che non hanno `eval`; di nuovo a ogni `configreloaded`; uno
    spento sparisce subito (`set_enabled(false)`, `remove()`). Scorciatoie libere da `hyprctl binds -j`.
    `hyprseat pieces [--conf]` li stampa come sono accesi (Lua o hyprland.conf), per chi li vuole
    nella sua config. Doctor (in una sessione Hyprland): `pieces` («Integrazione con Hyprland»:
    l'interfaccia gira, le scorciatoie sono in `hyprctl binds`; «N scorciatoie, N regole») e
    `panel` («Pannello e icona»: Quickshell, l'interfaccia installata, l'unità abilitata).
    `hyprseat-panel.service` (e il daemon, in ogni postazione) avvia l'interfaccia Quickshell
    (`hyprseat-app --background`); `install.sh` la mette in `/etc/xdg/quickshell/hyprseat`.
    L'app GTK e `tests/gui` non ci sono più.
15. **Fatto** (da provare su un computer vero). `hyprseat-overlay --splash start|login|stop`:
    dopo ogni `bring_up` (desktop, schermata di accesso, login da essa) il daemon la avvia nella
    sessione della postazione; `start`/`login` finiscono da soli quando una finestra o un layer
    d'altri compare (IPC di Hyprland), al più 20 s. Le op che fermano (`stop`, la fine della grazia,
    i setup) mostrano «Ciao, …» 1,5 s prima; lo spegnimento del daemon no. «Esci» dal pannello: lo
    stesso saluto in QML (`window/Bye.qml`), poi `sign-out`. Spento con `settings transition off`.
    Le parole dal catalogo dell'app, nella lingua del sistema. «Mostra» (`show`) ora è la scheda
    del mockup: numero, colore, modello e connettore.
    Colori uguali ovunque: `settings.hue`, la tinta della palette della Principale, che
    l'interfaccia di un admin sulla Principale scrive; le altre la usano (`Theme.seatColours`), il
    daemon ne calcola i colori dello splash (`show::seat_colour`, come `colour.js`).
16. **Fatto.** `reclaim` non li riportava: Hyprland lascia i workspace dove sono andati e dà allo
    schermo un workspace nuovo e vuoto (provato nel Hyprland di prova). Ora `lend` ricorda in
    `lent.json` i workspace dello schermo (quello mostrato per ultimo) e `reclaim` li sposta di
    nuovo lì (`hl.dsp.workspace.move`), rimostra quello che mostrava e lascia il fuoco dov'era.
    L'ultimo admin: il daemon lo rifiuta («that would leave the policy without an admin», test
    e2e), e Persone lo dice sulla riga senza offrire di toglierlo.
17. **Fatto.** `media.doors[].open`: i file che i programmi di quell'utente hanno aperti lì ora (Unità: «2 file aperti: …», «Nessun file aperto»).

## Dove l'interfaccia vera si scosta dal mockup, e perché

- Ferma, «Dopo»: i dispositivi della postazione tornano alla Principale (il daemon li rilascia allo
  stop), non restano a lei: l'hub «che resta a tv» del mockup era falso.
- Condividi: c'è anche la riga Principale (`seat0`), perché la condivisione dà il dispositivo solo
  a chi è in `with`.
- Scheda della postazione, unità: dimensione e spazio usato al posto di «2 file in uso» (i file
  aperti sono nella pagina Unità e nell'espulsione).
- Postazioni fermate di recente: «Fermata … da X» solo quando l'ha fermata chi guarda (il bridge
  sa solo le proprie).
- Unità espulsa: «espulsa da nico», senza l'ora (il daemon non la tiene).
- Unità: «Apri» solo dove chi guarda ha la sua porta (`/run/media/<lui>/…`); la chiavetta di
  giulia non si apre dalla finestra di nico, come invece la tavola mostrava.
- Schermata di passaggio: l'alone del numero è fermo, a metà del suo respiro; farlo respirare
  vorrebbe ridipingere lo schermo intero a ogni passo.
- Mostra, sugli schermi delle postazioni: il biglietto senza velo sul resto dello schermo (una
  superficie piccola, ridisegnata mentre l'anello si svuota); sui tuoi schermi il velo c'è.
- Dispositivi: le azioni stanno in una colonna di larghezza fissa nella vista per porta, così i
  proprietari sono allineati.
- Unità: anche le chiavette della Principale che Hyprseat non monta (le apre il desktop), con
  Condividi e Sposta; in Dispositivi le unità ci sono anch'esse, con il filtro «Unità» (16/12:
  una chiavetta collegata non compariva da nessuna parte).
- Schermi: la Principale tiene almeno uno schermo, contato fra quelli che il suo compositor
  disegna davvero (non le uscite «accese» di un'altra scheda, come la VKMS dei test); lo schermo del
  portatile si presta se ce n'è un altro (16/12). Il servizio rifiuta lo stesso, senza contare
  le uscite headless.
- Scorciatoie: mentre si preme, i modificatori tenuti compaiono subito («Ctrl Alt …», «Ora il
  tasto»); un tasto senza modificatori lo dice invece di restare muto.
- Dispositivi, più di un nome (16/12): dal kernel, per tutti (API `devices.about`): batteria e
  ricarica, velocità e corrente chiesta (al passaggio sulla porta), cosa offre (foto, file, internet
  via cavo: icone, il nome al passaggio) e il chip di un iPhone dal suo seriale (che non viene dato). Da `usbmuxd` se c'è (il
  bridge, `phones`, senza abbinamento): nome, modello e versione di un dispositivo Apple; il nome
  solo a un admin o alla postazione dove è collegato; di nuovo appena usbmuxd dice che uno è arrivato,
  andato o autorizzato (Autorizza sul telefono). Ricarica lenta, normale, rapida: tre icone.
- Mostra: premuto di nuovo, l'anello riparte pieno con i cinque secondi; sugli schermi delle
  postazioni la scheda nuova prende il posto di quella vecchia. Hyprland non sfoca più il layer di
  Mostra (sfocava l'ombra della scheda in un riquadro spostato in basso).
- Setup: il pannello «Modifica» offre le postazioni, condivisioni e audio del setup stesso (l'API
  ne tiene o ne toglie, non ne aggiunge); «Salva ciò che gira ora» offre quelli che girano ora.
- Sistema: le righe «Integrazione con Hyprland» e «Pannello e icona» arrivano con i pezzi a
  runtime (punto 14), che aggiungono i loro controlli al doctor.
- Impostazioni, scorciatoie: «Cambia» apre un dialogo in cui si preme la combinazione; dice
  subito se Hyprland la usa già.
- Nuova postazione:
  - è un dialogo sopra la pagina in cui si è (`Nav.open("new-seat", output)` lo apre);
  - passo 2: «hai premuto un tasto» al posto di «hai premuto Invio» (Hyprseat non legge i tasti
    premuti); niente «Simula», che era solo del mockup; «Scegli da un elenco» e «Cuffie,
    controller, webcam…» aprono l'elenco dei dispositivi liberi lì sotto;
  - passo 3: «Un account che non è nell'elenco…» (solo admin) scrive un nome; all'avvio quella
    persona diventa utente delle postazioni, come in Persone;
  - passo 4: il nome proposto è quello che la postazione aveva l'ultima volta su quello schermo,
    se c'è; altrimenti la marca dello schermo (dove sta lo schermo nessuno lo sa); l'audio si
    sceglie solo se lo schermo ha le casse;
  - il colore si dà prima dell'avvio (`seat-colour` vale anche per una postazione non ancora
    partita), così la schermata dei passaggi lo ha già;
  - passo 6: i tempi sono misurati dall'interfaccia; «Schermata di accesso pronta» arriva con lo
    stato `greeter` (o, se non arriva, dopo 15 secondi di `running`); l'avvio continua anche a
    dialogo chiuso (`services/NewSeat.qml`); se fallisce: il motivo, «Indietro» e «Riprova»;
  - Invio va al passo dopo.
- Pannello:
  - «Esci» chiede una seconda pressione («Esci davvero», 4 secondi): chiude tutte le finestre;
  - attaccato solo alla barra di Caelestia sul lato sinistro (l'unico che Caelestia ha); con
    altre barre è flottante accanto alla barra, dove sta il puntatore (cioè dove si è cliccata
    l'icona), o nell'angolo più vicino se così dicono le impostazioni o se non c'è barra;
  - «Altro» di una postazione apre Riavvia / Ferma… sotto la riga, non un menu sovrapposto;
  - volume e uscita: i nodi PipeWire della sessione; un'uscita HDMI prende il nome dello schermo
    quando PipeWire ne dà il modello, o, a una postazione con un solo schermo, quando è la sola
    uscita HDMI/DisplayPort che il broker le mostra (le sue casse). Nel banco di prova:
    `SHOT_PIPEWIRE=1` (`tests/ui/pipewire.conf`).
- Tutti i dialoghi: Tab e Maiusc+Tab girano tra i controlli del dialogo, non escono sulla pagina
  sotto.
- Splash: in basso a destra il modello dell'EDID dello schermo («QE55Q60…»), non il nome
  dell'interfaccia («Samsung TV»), che il daemon non ricava; senza modello, il connettore.
- Lo stato «Errore» del mockup è «Non risponde» (`status.state` "error"): il daemon chiede ogni 3 s
  la versione all'IPC di Hyprland di ogni postazione accesa; tre volte senza risposta (circa 10 s)
  è "error", finché non risponde di nuovo. Sotto chi c'è: «Non risponde: riavviala, o fermala».

## Correzioni da riportare nel mockup stesso

- Nuova postazione, audio: «Nessuno» → «Alla Principale».
- Condividi: il testo sui più scrittori.
- Primo avvio: «Crea un account nuovo…» → comando da copiare.
- Postazioni: lo stato «Aspetta il suo schermo» (`waiting`).
