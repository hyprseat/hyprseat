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

`apply` stops other seats and ends other shares and sound sent elsewhere.

## Starting by itself

`--starts` says when a setup starts:

| Value | Starts |
|---|---|
| `manual` | only by hand (the default) |
| `login` | when you sign in (one setup at most) |
| `outputs` | when all its screens are connected |

Starting by itself never stops anything that runs.

## Changing one

```sh
hyprseat setup edit evening --rename weekend --starts outputs
hyprseat setup edit evening --seat tv --no-shares --no-audio
```

`edit` keeps the seats, shares and sound named and drops the others, without running it.

Setups are kept in `/var/lib/hyprseat/setups.json`.
