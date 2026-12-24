---
title: Postazioni
description: Avviare e fermare postazioni, più schermi, cosa mostrano i loro schermi.
---

## Avviare

```sh
hyprseat start <postazione> --output <output>... --device <claim>... [--user <utente>]
```

Senza `--user` la postazione mostra la schermata d'accesso; con, fa entrare direttamente
quell'utente (un utente delle postazioni, mai root o admin). Gli schermi devono essere liberi:
prestati dal tuo desktop (`hyprseat lend`, o **Schermi → Presta** nell'app) e non tenuti da
un'altra postazione.

Una postazione con **più schermi** gira su quelli collegati e prende gli altri quando vengono
collegati. I suoi schermi possono stare su schede video diverse: su un portatile con due (Intel
e NVIDIA) le porte sono divise tra le due, e una postazione può averne una per parte. Disegna una
scheda, quella con più schermi della postazione, e le altre mostrano la sua immagine con una copia
(`hyprseat outputs` mostra quale porta sta su quale scheda).

Nell'app **Nuova postazione** fa lo stesso [in cinque passi](/hyprseat/it/start/quick-start/#dallapp), e
ogni postazione ha una pagina sua:

![La pagina della postazione tv: chi c'è, il suo schermo e il suo audio, i suoi dispositivi, la sua chiavetta](../../../../assets/shots/it/seat.webp)

## Mentre parte e si chiude

Invece del nero, gli schermi di una postazione mostrano numero, nome e colore mentre il suo desktop
parte e si chiude, e alla schermata d'accesso. Gli admin possono spegnerlo: **Impostazioni → Schermata con il
nome nei passaggi**, o `hyprseat settings transition off`.

![Lo schermo di una postazione mentre parte: il numero 2 nel suo colore, tv, Sta partendo, giulia](../../../../assets/shots/it/starting.webp)

`hyprseat show <output>` mette per qualche secondo su uno schermo il nome della postazione che lo
tiene: quale schermo è quale. Uno schermo libero, che nessuno usa ancora, lo accende un momento con
il suo nome (admin): qual è il proiettore prima di darlo a una postazione. **Mostra** in Schermi, e
**Mostra su tutti**, fanno lo stesso.

## Fermare

```sh
hyprseat stop tv              # subito
hyprseat stop --grace 120 tv  # chi è dentro ha 120 s per salvare
```

Con `--grace`, gli schermi della postazione mostrano il tempo che resta, con **Esci adesso**; la
postazione si ferma quando esce o allo scadere del tempo. Uno `stop` semplice nel frattempo la
ferma subito. Il conto alla rovescia si può spegnere: `hyprseat settings countdown off`.

Quando una postazione si ferma, i suoi dispositivi tornano a te e i suoi schermi restano liberi per
la prossima.

Solo l'admin che ha avviato una postazione, o root, può fermarla: per quella di un altro admin serve
`sudo hyprseat stop tv` ([chi può fare cosa](/hyprseat/it/start/concepts/#la-policy)).

## A una postazione

```sh
hyprseat lock       # blocca lo schermo (hyprlock, o logind)
hyprseat sign-out   # chiude il desktop; la postazione torna alla schermata d'accesso
```

Il pannello della postazione li ha entrambi come pulsanti.

Una sessione qui ha ciò che ha una aperta dalla schermata d'accesso del computer: ciò che la shell
della persona imposta all'accesso (`/etc/profile`, `~/.profile` e simili: `PATH`, `umask`, `ulimit`) e
la sua lingua. Chi vuole una lingua diversa da quella del computer la scrive in
`~/.config/locale.conf` (`LANG=fr_FR.UTF-8`, una di quelle che elenca `locale -a`).

### Chi non ha un desktop suo

Chi non ha una configurazione di Hyprland (`~/.config/hypr/hyprland.lua`) riceve il desktop di
Hyprseat, essenziale di proposito, con il layout di tastiera del computer:

| Tasti | Cosa |
|---|---|
| <kbd>Super</kbd> <kbd>Spazio</kbd> | le app: scrivi per trovarne una, <kbd>Invio</kbd> la avvia (si apre anche all'accesso) |
| <kbd>Super</kbd> <kbd>Invio</kbd> | un terminale: quello scelto in **Impostazioni → Terminale** (`hyprseat settings terminal foot`), altrimenti il primo installato |
| <kbd>Super</kbd> <kbd>B</kbd> | il suo browser (quello predefinito per i link web), altrimenti il primo installato |
| <kbd>Super</kbd> <kbd>Q</kbd> / <kbd>F</kbd> / <kbd>V</kbd> | chiude la finestra / schermo intero / mobile |
| <kbd>Super</kbd> <kbd>1</kbd>…<kbd>0</kbd>, con <kbd>Shift</kbd> | va a uno spazio di lavoro / ci sposta la finestra |
| <kbd>Super</kbd> <kbd>L</kbd> | blocca lo schermo (`hyprseat lock`: con hyprlock installato) |
| <kbd>Super</kbd> <kbd>Shift</kbd> <kbd>E</kbd> | esce |

![Le app del desktop di Hyprseat, con le sue scorciatoie sotto](../../../../assets/shots/it/launcher.webp)

Per avere un desktop suo, scrive `~/.config/hypr/hyprland.lua`: dall'accesso successivo viene usato
quello, e quello di Hyprseat non viene più toccato. La configurazione d'esempio di Hyprland non
viene mai scritta nella sua home.

A chi tiene le password nel portafogli di KDE serve anche nel suo una riga del desktop di Hyprseat: con
quella il portafogli si apre con l'accesso (`kwallet-pam` deve essere installato, e il portafogli avere
la stessa password).

```lua
hl.on("hyprland.start", function() hl.exec_cmd("/usr/lib/pam_kwallet_init") end)
```

## Dove vanno i suoi schermi

Una postazione con più schermi li ha affiancati come li mette lo Hyprland del suo desktop. Per
disporli tu, apri **Disposizione…** nella scheda Schermi della pagina della postazione: trascinali
dove stanno sulla scrivania e scegli per ognuno scala, rotazione (dov'è il suo bordo in basso: uno
schermo in verticale, uno capovolto), risoluzione e frequenza, poi **Applica**. Hyprseat la tiene
per quella postazione e la applica alla sua schermata d'accesso, ogni volta che qualcuno vi accede,
quando uno schermo viene ricollegato e quando la sua configurazione di Hyprland viene ricaricata. Lo stesso da terminale:

```sh
hyprseat layout studio                                        # cosa è tenuto, e gli schermi ora
hyprseat layout studio DP-2 --at 0x0 --mode 2560x1440@144
hyprseat layout studio DP-3 --at 2560x-240 --rotate 90 --scale 1.25
hyprseat layout studio DP-3 --forget                          # lo dispone di nuovo Hyprland
```

![La disposizione della postazione studio: uno schermo al centro, uno in verticale alla sua destra, uno scollegato](../../../../assets/shots/it/layout.webp)

Possono cambiarla gli admin e chi ha fatto l'accesso alla postazione. Uno schermo che la
configurazione Hyprland dell'utente dispone da sé (una regola `hl.monitor` che lo nomina) è suo:
Hyprseat non lo tocca, e la pagina lo mostra bloccato. Una regola per tutti gli schermi
(`output = ""`) non conta. Serve lo Hyprland che installa Hyprseat; un altro riceve tutta la
disposizione.

## Tastiera

Alla schermata d'accesso e nel [desktop di Hyprseat](#chi-non-ha-un-desktop-suo) una postazione
scrive con il layout di tastiera del computer (`localectl`). Per un ospite con un'altra tastiera,
dai alla postazione il suo: **Layout della tastiera…** sotto i suoi dispositivi, oppure

```sh
hyprseat keyboard tv us intl     # un layout di XKB e, se vuoi, una sua variante
hyprseat keyboard tv --forget    # torna a quello del computer
```

Vale subito, e ogni volta che la postazione riparte. Chi ha una configurazione di Hyprland sua tiene
la tastiera che dice quella. Lo cambiano gli admin e chi è entrato nella postazione.

## Numero e colore

Ogni postazione ha un numero e uno di 16 colori, che restano tra un avvio e l'altro. Un admin
cambia il colore con `hyprseat colour <postazione> <1-16>`.

## Sospensione, blocco, cambio di console

- Sospendere il computer spetta all'admin. Ogni postazione torna a funzionare dopo il risveglio.
- Bloccare il tuo schermo non tocca le postazioni.
- Passare a una console di testo ferma l'immagine delle postazioni finché non torni (il kernel le
  lascia disegnare solo mentre il tuo desktop tiene la scheda video); poi riprendono.
