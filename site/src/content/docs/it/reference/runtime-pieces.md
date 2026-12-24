---
title: Pezzi a runtime
description: Cosa aggiunge Hyprseat a Hyprland mentre gira, e come spegnere o tenere ogni pezzo.
---

Hyprseat non scrive mai nella configurazione di nessuno. Ciò che aggiunge a Hyprland lo aggiunge
**mentre l'interfaccia gira**, tramite `hyprctl` (Lua con `hyprctl eval` da Hyprland 0.57, o
`hyprctl keyword` con un `hyprland.conf`), quando l'interfaccia parte e di nuovo a ogni ricarica
della configurazione di Hyprland. Un pezzo spento sparisce subito.

Lo stesso vale a una postazione: la configurazione del suo utente resta intatta; il pannello lì
aggiunge gli stessi pezzi al suo Hyprland.

## I pezzi

| Pezzo | Aggiunge | Impostazione |
|---|---|---|
| Finestra flottante e centrata | una regola: la finestra di Hyprseat si apre flottante e centrata, sopra le altre, fuori dal tiling | `piece_window` |
| Sfocatura dietro al pannello | una regola dei layer: sfocatura dietro al pannello, come i pannelli della barra | `piece_blur` |
| Scorciatoie | **Super+Alt+P** apre il pannello, **Super+Alt+H** la finestra | `piece_keys`, `key_panel`, `key_window` |
| Icona e pannello all'accesso | l'unità utente `hyprseat-panel.service`, accesa per tutti | l'unità stessa: spenta, è mascherata solo per te (`systemctl --user mask`) |

Sempre aggiunte, non a scelta: nessuna animazione di Hyprland sul pannello e sulle schermate col
nome delle postazioni (si muovono da sole; il pannello esce da sotto la barra), e la loro sfocatura
è di ciò che sta sotto tutti i layer (`xray`), come quella della barra.

Le scorciatoie si offrono solo su combinazioni che non usi già: la pagina Impostazioni dice se una
è libera.

## Come vengono mandati

`hyprseat pieces` li stampa come le tue impostazioni li hanno accesi:

```lua
hl.layer_rule({ match = { namespace = "^hyprseat-(panel|show)$" }, no_anim = true, xray = true })
hl.window_rule({ match = { class = "^org.quickshell$", title = "^Hyprseat$" }, float = true, center = true })
hl.layer_rule({ match = { namespace = "^hyprseat-panel$" }, blur = true, ignore_alpha = 0.3 })
hl.bind("SUPER + ALT + P", hl.dsp.exec_cmd("qs -p /etc/xdg/quickshell/hyprseat ipc call hyprseat panel"), { description = "Hyprseat: open the panel" })
hl.bind("SUPER + ALT + H", hl.dsp.exec_cmd("qs -p /etc/xdg/quickshell/hyprseat ipc call hyprseat window seats"), { description = "Hyprseat: open the window" })
```

`hyprseat pieces --conf` li stampa per `hyprland.conf`:

```ini
layerrule = match:namespace ^(hyprseat-(panel|show))$, no_anim on, xray on
windowrule = match:class ^(org.quickshell)$, match:title ^(Hyprseat)$, float on, center on
layerrule = match:namespace ^(hyprseat-panel)$, blur on, ignore_alpha 0.3
bindd = SUPER ALT, P, Hyprseat: open the panel, exec, qs -p /etc/xdg/quickshell/hyprseat ipc call hyprseat panel
bindd = SUPER ALT, H, Hyprseat: open the window, exec, qs -p /etc/xdg/quickshell/hyprseat ipc call hyprseat window seats
```

## Tenerli tu

Per averli senza l'interfaccia, o per cambiarli: spegni il pezzo nelle Impostazioni e metti la sua
riga, come ti piace, nella tua configurazione. Col pezzo spento Hyprseat non lo aggiunge più, e il
tuo è l'unico.

## Con la tua configurazione

- Le tue regole e scorciatoie restano come sono; quelle di Hyprseat si aggiungono dopo.
- Una ricarica della configurazione (`hyprctl reload`) toglie ciò che era stato aggiunto;
  l'interfaccia lo riaggiunge subito.
- `hyprseat doctor` dice quante scorciatoie e regole sono aggiunte ora, e se icona e pannello
  partono all'accesso.
