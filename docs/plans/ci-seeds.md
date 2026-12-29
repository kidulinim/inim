# CI: tests with a number

Decision of 2026-12-29 (the experts; the owner had asked for green runs). Five
of the eight runs of job `core` before it were red, each at another test. Every
test makes keys of its own, and with other keys other things happen: a few tests
that fail once in twenty or once in a hundred runs are enough for that, and
nobody could have such a run again.

## What a number does

`crates/ci/seeded.c` is a small library that is preloaded into a test program.
The program is not changed.

| | |
|---|---|
| random bytes | made of the number, of the test's full name, of the place in the program that asks for them (the names of twelve functions, from there back) and of the how-manieth time it does. A thread that a test starts goes by the test and by the how-manieth thread it is |
| wall clock | stands still at a second of 2026-12-29 that the number chooses; in threads that a test starts it is the real one |
| monotonic clock | the real one: waiting takes as long as it takes |
| threads of OpenMLS | one. It makes the keys of a commit in several, out of one stream of random bytes, so with three members and more it was chance who got which |
| `mlock`, `munlock` | do nothing. SQLCipher calls them for every piece of memory, more than half of the time of a test |
| programs that a test starts | get nothing of this: `inimd` runs as it does for its owner |

Tests of `inimd`, `inim`, `inim-mcp` and `inim-transport` as processes keep the
real clock, since they compare it with that of the process. What those processes
do is as random as before.

So a test does the same whichever tests run beside it, and alone, and on another
machine: names stay as they are where addresses do not. It took two things more
than bytes from a number. What all tests of a program share is made by
the test that needs it first: with bytes that go by the place that asks, that test
goes on as it would have without. And where what is shared is itself random (the
empty databases of `inim-node`'s simulated network, the profile that `inimd`'s unit
tests copy) it is made in a thread whose name begins with `once `, and such a thread
goes by its name. Whoever adds something of that kind does the same.

Two tests are known that still do not always do the same in their program, though
they do alone: `v1_fault_campaign` and `v1b_fault_campaign_one_side`, which begin
at the same moment as two others.

What stays random besides: time. `inimd` counts how long an agent keeps the node
busy, and on a busy machine that comes out differently now and then. The engine
puts work off after half a second; on the simulated network that half second never
ends, and where it is to end a test says so (`slow_engine`: rows in `delivery`,
`faults` and `outbox`). On a busy machine other rows went that way too, now and
then. They do not any more; if that is wanted, half of what the night runs can be
given clocks that step.

## Job `core`: always the same number

`INIM_SEED` in `build-core.yml`, written into `result.txt` as `seed`; check C10
sees that every program had it (`seeds.txt`). The same commit does the same each
time, but for what stays random (above), and a test that is red there is red
again on any machine:

    python3 crates/ci/hunt.py build
    python3 crates/ci/hunt.py again inim-node/hello::hl1_hello_after_a_start 1

The number is changed on purpose only, in a change of its own, and never to make
a run green.

INIM's own crates are built with `opt-level = 1` for these tests, with
`debug-assertions` and `overflow-checks` as before; `ci_the_checks_are_on` fails
without them. What is shipped is built in the step `release`, as before, and the
parts of the stand are not touched by any of this.

The step `Tests` took 33 minutes so on a machine with two processors. Before, it
had taken 104 on CI's four (run 52448860439).

## `hunt.yml`: other numbers, every night

At 02:13 UTC four runners take every test again and again, each time with a
number that has not been used yet: an hour one test at a time, and an hour whole
programs with four tests at once, as `core` runs them. `ci-evidence` has the
record, `runs/<sha>/hunt/…/summary.txt`: what ran how often, and what failed with
which number. A program that takes more than 700 MB is a failure too.

A red night holds nobody up, but what it found is mended before the next new
patch. By hand: `workflow_dispatch`, or `hunt.py run` on any machine.

**Before a patch is handed over** its author runs `hunt.py` on the tree as it
will be: an hour by single tests and an hour with `--whole`. Every test of the
tree is run, not only those that the patch seems to touch.

## What the first day found

| What | How often | Now |
|---|---|---|
| `inimd` without a router took a whole processor and 400 MB a second from the moment its profile was locked, and kept the keys of the contacts (`inim-transport`, since WP3). Tests beside it ran out of time | whenever something waited for the router | TU16, TU17; tests of `inimd` look at its memory |
| the lock of a profile that was let go is still held while another thread starts a program: `profile_in_use` | 33 of 20 000 tries beside three threads that start programs, for 4 ms at most | the node that goes lets it go itself, and does not leave that to the end of the file (DS8) |
| SQLCipher says that it is ready before it is: of several threads that open their first database at once some are refused the key | 2 of 400 starts | one thread makes it ready (`storage::ready`); 0 of 400 |
| `inimd` answered `internal` to what it had not begun with when it ended, and `inim events --follow` took that for the end | 1 of 18 under load | no answer, the connection ends (`el12_no_answer_from_one_that_ends`) |
| `hl1_hello_after_a_start` | 5 of 90 numbers, and with each of them every time | mended by its author the same night |
| `sy2_not_told_too_soon` | 1 of about 80 runs | mended by its author, with P5.6 |
| `sf1_sf2_lines`, `el10_read_the_lists_again`, `mc9_once`: races in the tests themselves ([p6-results.md](p6-results.md), 2026-12-29) | now and then, under load | mended |
| `a_silent_session_outlasts_a_contact_asleep` (`inim-stream`): `quinn-proto` 0.11.19 stops its timer for acknowledgements when it sends one of the handshake, so the guest said nothing until its eleventh packet, and the session ended if the network went before that (found by moq-dev too: https://github.com/moq-dev/moq/pull/9709) | 49 of 200 numbers since `b32653e7`, and with each of them every time; not with number 1 | the guest says something once when the handshake is over, and what came is acknowledged with it (`what_came_during_the_handshake_is_acknowledged`); 0 of 1500 |
| `sy3_a_split_and_the_way_back`: in a quiet group a member who had been brought back was listed as apart for good by one whom nobody asked | once, in a whole program under load; 1 of 243 numbers | one who was brought back and is still listed is asked again (`sy3_back_without_a_word`), with P5.6 |
