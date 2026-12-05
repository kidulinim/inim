# PROJECT-STATUS — versioned acceptance-criteria register

**Register version:** 0 (skeleton, NOT AUDITED)
**Spec baseline:** v0.11 (2026-12-03)
**Last audit:** none — baseline audit pending

> This file is the canonical acceptance-criteria register the README calculates the completion percentage from. Until this register is fully enumerated and audited (rules below), the published completion is `N/A`. Do not mark any criterion `COMPLETE` without linked, inspectable evidence. Do not invent criteria IDs, evidence links, dates or results.

## Register format

Each criterion row must contain:

| Field | Rule |
|---|---|
| ID | Stable, never reused (e.g. `AC-P1-E1-C1`) |
| Spec reference | Section/appendix of v0.11 the requirement comes from |
| Acceptance statement | Short, testable |
| Mapping | Phase and/or experiment |
| Status | One of: COMPLETE / IMPLEMENTED — VERIFICATION PENDING / IN PROGRESS / BLOCKED / NOT STARTED / NOT VERIFIED / FAILED / N/A |
| Evidence | URL(s) to commit/CI/report — mandatory for COMPLETE |
| Completed | Date, only if COMPLETE |
| Reviewer | Sign-off reference where applicable |

Counting rules (from README):

- `X` counts only `COMPLETE` criteria with evidence.
- `N/A` is removed from `Y` only with a dated audit note.
- A requirement listed in both a phase gate and an experiment is one criterion, not two.
- Never shrinks `Y` to raise the percentage.
- Percentage = `floor(100 × X / Y)`; show numerator, denominator and audit date.

## Current tally (as of 2026-12-05)

- Verified complete: 0 / 0 = **N/A — denominator not yet enumerated**
- Implemented, verification pending: **N/A — baseline register audit required**
- In progress: Phase 1 / E-1 work is ongoing (see README)
- Blocked / Not started / Failed: **N/A — baseline register audit required**

## Status of this register

**NOT AUDITED.** The finite criterion list through Phase 12 has not yet been enumerated and reviewed. The baseline audit must:

1. Enumerate every acceptance criterion from spec v0.11 (phases §13, experiments Appendix C, gates §15.x, Appendix B rows) exactly once.
2. Assign stable IDs and map each to its phase/experiment.
3. Verify current status against repository evidence only (no inferred pass).
4. Then publish numerator/denominator here and in the README.

## Audit log

| Date | Register version | Change | Reviewer |
|---|---|---|---|
| 2026-12-05 | 0 | Skeleton created; register NOT AUDITED; percentage N/A | pending owner review |
