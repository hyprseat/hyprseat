---
title: Impostazioni
description: Le impostazioni di ognuno, e quelle per tutto il computer.
---

## Le tue

Le **Impostazioni** dell'app sono di ognuno, in `~/.config/hyprseat/app.json` (sotto
`$XDG_CONFIG_HOME`). Ogni finestra aperta segue subito un cambiamento, anche uno scritto a mano nel
file: è l'unico modo per ciò che la tabella dice essere solo nel file.

| Impostazione | Chiave in `app.json` | Valori |
|---|---|---|
| Colori | `colours` | `auto` (la prima fonte trovata) o una fonte: `caelestia`, `matugen`, `wal`, `gtk`, `hyprland`, `hyprseat`. Vedi [Colori](/hyprseat/it/reference/colours/). |
| Animazioni | `motion` | `rich` (ricche) o `calm` (misurate). Si fermano comunque se il sistema chiede meno movimento. |
| Dimensione | `size` | testo, icone e controlli insieme, in percento: **Piccola** è 90, **Normale** 100, **Grande** 115; un altro valore, fino a 200, solo nel file |
| Lingua | `language` | `en`, `it`, o vuota: quella del sistema |
| Icona nel tray | `tray` | `true` / `false`; solo nel file |
| Dove si apre il pannello | `panel_where` | `icon` (vicino all'icona, dal lato della barra) o `corner` (l'angolo più vicino al puntatore) |
| Attaccato alla barra di Caelestia | `panel_attached` | `true` / `false` |
| Volume e uscita audio nel pannello | `panel_volume` | `true` / `false` (a una postazione) |
| Dispositivi della postazione nel pannello | `panel_devices` | `true` / `false` (a una postazione) |
| Pagina Postazioni | `seats_view` | `auto` (la stanza fino a otto postazioni, poi elenco), `room`, `list`: gli ultimi due con **Stanza** ed **Elenco** in alto in quella pagina; di nuovo `auto` solo nel file |
| Finestra flottante e centrata | `piece_window` | `true` / `false`: [pezzi a runtime](/hyprseat/it/reference/runtime-pieces/) |
| Sfocatura dietro al pannello | `piece_blur` | `true` / `false` |
| Scorciatoie | `piece_keys`, `key_panel`, `key_window` | sì/no, e le combinazioni (`SUPER ALT, P`, `SUPER ALT, H`) |
| Icona e pannello all'accesso | nessuna | l'unità utente `hyprseat-panel.service`, accesa per tutti: spenta, è mascherata solo per te |

## Per tutto il computer

Le cambiano gli admin, in **Impostazioni → Per tutto il computer** o con `hyprseat settings`.
Chiunque le può leggere. Il servizio le tiene in `/var/lib/hyprseat/memory.json`.

| Impostazione | Comando | Fa |
|---|---|---|
| Schermata con il nome nei passaggi | `settings transition on\|off` | gli schermi di una postazione mostrano numero, nome e colore mentre il suo desktop parte e si chiude, invece del nero |
| Avvisi alle postazioni | `settings notices on\|off` | gli avvisi del servizio alle postazioni (una chiavetta che si può staccare…); di un programma che ha mostrato [l'immagine di un altro schermo](/hyprseat/it/help/security/) un admin viene avvisato anche con gli avvisi spenti |
| Conto alla rovescia quando una postazione viene chiusa | `settings countdown on\|off` | con `stop --grace`, gli schermi della postazione mostrano il tempo che resta ed **Esci adesso** |
| Terminale | `settings terminal <programma>\|auto` | il terminale del [desktop di Hyprseat](/hyprseat/it/guides/seats/#chi-non-ha-un-desktop-suo) (<kbd>Super</kbd> <kbd>Invio</kbd>); automatico: il primo installato tra foot, kitty, alacritty, ghostty, wezterm, konsole, gnome-terminal, kgx, xfce4-terminal, xterm |
| La schermata di accesso presta gli schermi | `login-screen on\|off` | [la schermata d'accesso](/hyprseat/it/guides/login-screen/) |
