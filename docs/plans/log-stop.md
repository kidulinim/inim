# Logger stop: lost wakeup and racing flush — fork patch 0018

Found by the F-6 CI run 48976767152 (commit 8a5b622): the build job failed
on `f7-surface-check` D3 (regular image) — *another process listens on
i2cp.unixsocket*: the router wrote the F-8 refusal to stderr and to its log,
stopped before NetDB, and then never exited (`rc=None` after 40 s). The 98
other checks passed; the fork patches were the same 17 as in the green build
of run 48956980581.

## Problem

Two races in upstream `Log::Stop ()` (i2pd 2.61.0), both hit when `Stop ()`
follows `Start ()` closely. In a running router the logger stops once, after
hours; a router that refuses to start (F-8, patch 0015) stops it microseconds
after starting it.

- **Lost wakeup.** `Log::Run` checks `m_IsRunning`, then waits on the queue
  without a condition (`Queue::Wait ()`); `Queue::WakeUp ()` notifies without
  the queue mutex. A `Stop ()` between the check and the wait is lost and
  `Stop ()` joins the logging thread forever. A hung router's stacks
  (gdb): main thread in `Log::Stop` → `std::thread::join`, logging thread in
  `Queue::Wait` → `pthread_cond_wait`. Locally the D3 scenario hung in 2 of 40
  runs (regular image, `0001–0017`).
- **Racing flush.** `Stop ()` flushes `m_LogStream` (or calls `closelog ()`)
  in the calling thread while the logging thread may still write to the
  stream or replace it in `Reopen ()`: segmentation faults and lost lines in a
  fast Start/Stop loop.

## Fix (patch 0018)

- `Queue::WaitUntil (stop)`: waits until an element is queued or `stop ()` is
  true, both checked under the queue mutex; `WakeUp ()` notifies under the
  same mutex.
- `Log::Run` waits with `WaitUntil ([this]() { return !m_IsRunning; })`;
  `m_IsRunning` is `std::atomic<bool>` (was `volatile bool`).
- `Stop ()` joins the logging thread first, then flushes or closes the
  destination. The final write is the logging thread's own drain (F-7).

## Criteria (fixed before the first run)

| # | Check |
|---|---|
| L1 | `tests/test-log-stop` (both images): 150 000 `Start ()`/`Stop ()` cycles, 1–4 lines queued right before each `Stop ()`; every `Stop ()` returns (a watchdog fails the test if one does not return within 10 s) |
| L2 | Every line queued before a `Stop ()` is in the log file (375 000 lines, the last cycle's included) |
| L3 | `f7-surface-check` D1–D8 in both images unchanged and passing (D3 included); V2 requires `test-log-stop: all checks passed` twice, one per image |

### Mutations (local, before the first run)

| # | Mutation | Result |
|---|---|---|
| ML1 | upstream wait: `if (m_IsRunning) m_Queue.Wait ();` | killed 5 of 5 runs (watchdog: hang at cycle 5 789 … 36 851) |
| ML2 | `WakeUp ()` without the mutex | survives 5 of 5: the remaining window is a few instructions inside the condition variable's wait; the mutex is the standard rule for a condition changed outside it, kept on that ground |
| ML3 | upstream order: flush before join | killed 5 of 5 runs (segmentation fault) |

The test cannot force the old window; with the upstream wait it hung about
once in 3·10⁴ cycles here, so 150 000 cycles catch it in practically every
run, and the fixed code never hung.

## Results

Run of record: [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875), commit `9cc50cf`: `test-log-stop: all checks passed (3 checks)` twice (one per image) in build; regular and hooks images clean.

## Results (local, 2026-12-12)

- D3 scenario, 100 runs with `0001–0018` (regular image): 0 hangs, exit in
  0.02–0.06 s (before: 2 hangs in 40 runs, exit otherwise in 0.02 s).
- `test-log-stop` passes in both images, 7–10 s; all other unit tests pass in
  both images; `f7-surface-check` 99 (regular) and 96 (hooks) checks pass;
  `f7-build-check` passes in both images.
- The 18 patches applied with `git am` on a fresh checkout of `635b013a` give
  the working tree (`11ae045a`).
- Stand regression: see [f6-results.md](f6-results.md), "Patch 0018".
