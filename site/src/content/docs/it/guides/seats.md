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

## Mentre parte e si chiude

Invece del nero, gli schermi di una postazione mostrano numero, nome e colore mentre il suo desktop
parte e si chiude, e alla schermata d'accesso. Gli admin possono spegnerlo: **Impostazioni → Schermata con il
nome nei passaggi**, o `hyprseat settings transition off`.

`hyprseat show <output>` mette per qualche secondo su uno schermo il nome della postazione che lo
tiene: quale schermo è quale.

## Fermare

```sh
hyprseat stop tv              # subito
hyprseat stop --grace 120 tv  # chi è dentro ha 120 s per salvare
```

Con `--grace`, gli schermi della postazione mostrano il tempo che resta, con **Esci davvero**; la
postazione si ferma quando esce o allo scadere del tempo. Uno `stop` semplice nel frattempo la
ferma subito. Il conto alla rovescia si può spegnere: `hyprseat settings countdown off`.

Quando una postazione si ferma, i suoi dispositivi tornano a te e i suoi schermi restano liberi per
la prossima.

## A una postazione

```sh
hyprseat lock       # blocca lo schermo (hyprlock, o logind)
hyprseat sign-out   # chiude il desktop; la postazione torna alla schermata d'accesso
```

Il pannello della postazione li ha entrambi come pulsanti.

## Numero e colore

Ogni postazione ha un numero e uno di 16 colori, che restano tra un avvio e l'altro. Un admin
cambia il colore con `hyprseat colour <postazione> <1-16>`, o dalla pagina della postazione.

## Sospensione, blocco, cambio di console

- Sospendere il computer spetta all'admin. Ogni postazione torna a funzionare dopo il risveglio.
- Bloccare il tuo schermo non tocca le postazioni.
- Passare a una console di testo ferma l'immagine delle postazioni finché non torni (il kernel le
  lascia disegnare solo mentre il tuo desktop tiene la scheda video); poi riprendono.
