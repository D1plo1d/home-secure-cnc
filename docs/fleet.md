# One queue for thousands of printers

What is added on any printer is made by all of them, whether they are three or ten
thousand. Up to sixteen devices are a *group*, which agrees on everything by more than half
([`shop.md`](shop.md), "Printers with a device each"). That does not grow: each talks to
every other, and all have the whole queue. So a large shop is many groups, and **groups give
each other work**.

Nobody has to know of groups. Home Secure's page "Work together" has a button that adds all
printers, and puts them into groups of twelve, so that cameras can be added. Groups that share
work are a *team*: cells whose numbers have the same upper six bits (`docs/protocols/cluster.md`
of Home Secure). A team has room for 1,024 groups, and a fleet for 64 teams.

## Lots

A group whose machines have had nothing to do for three seconds asks three others, picked at
random, what they have. It takes the oldest work that it is offered: a *lot*, some copies of one
part. A lot goes into the group's own queue, and its files are fetched from the group that gave
it. A group offers half of what it has left, and gives on what it was given itself, so work
spreads by doubling. No device knows of more than its own group makes.

**Nothing is made twice**, though the two groups never vote together:

1. `Idle` says what the machines can make, and `Offer` what there is for them.
2. The group that wants it writes the lot into its own records as *not settled*, and
   begins nothing. Then it says `Take`.
3. The group that gives it writes who has how many into the record that counts what is
   left of the part, in one step. Then it says `Taken`.
4. The first group writes down that it is settled. Only now can a machine begin.

Each step can be repeated any number of times, by any device of either group, so nothing hangs
on one device or one packet. If there is nothing left after all, `Taken` says so, and the lot is
dropped.

**Nothing runs out by itself.** Nobody can know whether a group that has gone quiet is still
printing. Its lot stays its own until it says how it came out, or a person says "Take back". That is
for printers that are gone for good: what they had begun is then made twice.

How many are made goes back along the way that the lot came. The group where a package was
added has the whole count.

## Who gets what

- **Work that no machine of the group can make** is called out to the devices that others are linked
  with, and passed on by each once (`Search`), so that a single suitable printer among thousands is
  found.
- **Work that is only waiting** is told of to a group at random now and then, which helps when
  all others gave up asking for a while.
- A group is first offered what fits the filament that its machines have. Only when there is
  nothing of that kind for a while is it offered what needs another filament.
- Files that the app sliced for certain printers can be made by others of the same model that can do
  exactly the same.
- Of what the three groups offer, the oldest is taken. So the order is *about* first come, first
  served; "Make it first" holds within a group.

## What it costs

A simulation with the code that the printers have, and stand-ins for the printers and the network
(`crates/hs-shop/tests/fleet.rs`): 10,000 printers in 625 groups, and 12,000 copies of one part
added on one of them.

| After it was added | |
|---|---|
| half of the printers are printing | 50 s |
| 90 % | 68 s |
| 99 % | 104 s |
| all | 5.6 min |
| all 12,000 are made, with prints of 10 to 30 minutes | 58 min |

Exactly 12,000 prints were begun. Until all were printing, each printer had sent 154 bytes to other
groups on average, and 1.7 bytes a second while there was nothing to do. The time to fetch the
file is not in this.

22,500 random histories of a few groups, with packets lost, late and said twice, restarts and
whole groups cut off, ended with exactly as many prints begun as were asked for, and none lost.

A group asks less and less often while there is nothing, once a minute at least.

## Limits

- **Never tried on chips.** What was tried with whole devices, over real encrypted
  connections, is three simulated printers in three groups, in Chrome
  (`tools/shop-sim/fleet.mjs`).
- The app shows the group of the printer that is open, and how many prints were given to others.
  There is no page that shows all groups.
- A group's records have room for about fifty packages. What was given to it counts too.
- A part's record names at most eight groups that have lots of it. The rest goes through those.
- A new package can take some minutes to reach the last idle groups, as each asks at most once a
  minute after a long time without work.
