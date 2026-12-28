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

## One list, from the top down

All printers work off one list. **What is at the top is begun first**, on the next printer that is
free and can make it as it is, wherever in the shop that is and wherever the job was added. Whoever
moves a job to the top, on any printer, has it made next.

Every device has the whole list (`crates/hs-shop/src/line.rs`): of each job its place, how many are
still to be begun, and what a machine needs to make it. It does not have the files. The group that a
job was added in says how it stands (`Listed`), and that is passed on from device to device. What
got lost is found by comparing sums with others about every 20 seconds (`Digest`). A change from
another group goes to the job's own (`JobChange`), which agrees to it and tells everybody.

A machine that is free **begins nothing while there is some of an earlier job that it could make and
that is nobody's yet**. This is how its group gets some (`crates/hs-shop/src/lend.rs`):

- It asks the group of the first job in the list that suits it.
- That group gives it some, or sends it on to a group that has some left. Every group that has some
  of a job tells the job's own how many it has and how many of those are not begun (`Holds`). If the
  numbers do not add up, some are on their way between two groups, and whoever asks is told to wait
  a moment.
- If all are spoken for, it is told which job is next, and to the one that asks after that, the one
  behind that. So a hundred printers that become free at once get a hundred jobs, in order.

What it means and what it does not:

- **A print that has begun is never interrupted** for one that was moved to the top.
- **A job waits for a printer that has its material on**, and those behind it go on meanwhile on
  printers that it does not suit. A printer is only asked to change filament once there has been
  nothing else for it for 20 seconds.
- **For some seconds two printers can begin in the other order.** The last copies of a job take a
  moment to get to their printers, and one that becomes free just then begins with the next job.
  In 300 simulated runs with 80 to 120 printers the longest that this went on was 1.2 seconds in the
  middle one, less than 6 in 99 of 100, and 7 at the most.
- **Whoever is cut off does not hear of a change**, and goes on with what its group has.
- Two jobs that are added in different groups within a second or two can be in the list in
  either order.

The order is not what keeps count. If all that is said about it were wrong, prints would be made in
the wrong order, and still each exactly once: that is what lots are for.

## Lots

What a group gets of a job is a *lot*, some copies of one part. It goes into the group's own queue,
and its files are fetched from the group that gave it. A group gives on what it was given itself, up
to eight lots of a part, so work spreads fast. No device counts more than what its own group makes
and gives.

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

How many are made goes back along the way that the lot came. The group where a job was added has
the whole count.

## All printers

"All printers" in the app shows how many there are, how many are at work, free or resting, and how
many need somebody, and which. Any of them can be found by its name, opened and seen to from there: paused,
given filament, or told that its bed is empty.

No device keeps that. The one that is asked asks those that it is linked with (`Survey`), they ask
others, and every one answers once, to whoever asked it, with everything that came back to it
(`Surveyed`, `crates/hs-shop/src/farm.rs`). Names come a dozen at a time. The app asks every 20
seconds while the page is on the screen, and never otherwise. What is then said to one printer goes
through any device of its group (`Relay`).

## What it costs

A simulation with the code that the printers have, and stand-ins for the printers and the network
(`crates/hs-shop/tests/fleet.rs`): 10,000 printers in 625 groups, and 12,000 copies of one part
added on one of them.

| After it was added | |
|---|---|
| half of the printers are printing | 19 s |
| 90 % | 22 s |
| 99 % | 28 s |
| all | 35 s |

Then 100 copies of something urgent are added on another printer, and moved to the top on a third
while all are at work, with about eight becoming free every second. **All 100 are begun within 18
seconds**, on the next printers that are free. The longest that another one began too early was 3
seconds.

Exactly 12,100 prints were begun. Until all were printing, each printer had sent 1 kB to other groups
on average, and 1.1 bytes a second while there was nothing to do. Counting all printers takes 5
seconds, and 84 bytes from each. The time to fetch the files is not in this.

3,100 random histories of a few groups, with packets lost, late and said twice, restarts and
whole groups cut off, ended with exactly as many prints begun as were asked for, and none lost.

## Limits

- **Never tried on chips.** What was tried with whole devices, over real encrypted
  connections, is three simulated printers in three groups, in Chrome
  (`tools/shop-sim/fleet.mjs`).
- A group's records have room for about fifty packages. What was given to it counts too.
- A part's record names at most fourteen groups that have lots of it: eight, and six more for
  copies that are left over. The rest goes through those.
- The list has room for 1,000 jobs, with the made ones that nobody has taken out yet.
- Of an assembly with more than 64 different parts, the rest are made by the group that it was
  added in alone.
- What did not come out is seen to on a printer of the group that the job was added in.
- Whoever has several thousand printers scans each of them once: there is no way yet to add a
  box of them together.
