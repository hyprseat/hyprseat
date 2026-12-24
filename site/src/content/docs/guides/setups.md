---
title: Setups
description: Saving what runs, and bringing it back by hand or by itself.
---

A **setup** is what runs now (seats, shares, sound sent elsewhere), saved under a name.

```sh
hyprseat setup save evening                       # everything that runs now
hyprseat setup save evening --seat tv --share 3-8:046d:0aaf   # only those
hyprseat setups                                   # the saved ones; * marks the one running
hyprseat setup apply evening                      # make what runs what it says
hyprseat setup delete evening
```

`apply` makes what runs what the setup says:

- a seat that is not in the setup stops;
- one of its seats that has other screens now, or was started for another person, stops and starts
  again as saved;
- one that differs only in its devices gets or gives them, and keeps running;
- shares and sound sent elsewhere that are not in the setup end.

Whoever is signed in at a seat that stops sees a notice, with a minute to save (`--grace 300`: five).
The command says first which seats stop; the app asks before it stops one with somebody in it. A seat
[another admin](/hyprseat/start/concepts/#the-policy) started stays as it is, and `apply` says so.

![The Setups page: three setups, with their seats, their shares and when each starts](../../../assets/shots/en/setups.webp)

## Starting by itself

`--starts` says when a setup starts:

| Value | Starts |
|---|---|
| `manual` | only by hand (the default) |
| `login` | when you sign in (one setup at most) |
| `outputs` | when all its screens are connected |

Starting by itself never stops anything that runs. A seat whose screen is still off is waited for, up
to two minutes; then a notice says which seat did not start, and why. A seat starts although its
keyboard, or the hub it hangs from, is not on yet.

## Changing one

```sh
hyprseat setup edit evening --rename weekend --starts outputs
hyprseat setup edit evening --seat tv --no-shares --no-audio
```

`edit` keeps the seats, shares and sound named and drops the others, without running it. A seat
named that is not in the setup but runs now joins it, as it runs: it is what **Put it in a setup
too** does, in the app's New seat.

Setups are kept in `/var/lib/hyprseat/setups.json`.
