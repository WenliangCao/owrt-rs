# ujail timing sensitivity protocol (supplement to plan.md)

The original case-contiguous schedule produced three failed cross-case
calibration checks in six trials; all six remain reportable. In one fixed
build the C mount first/last four measured batches differed by 375,103 µs,
more than the 13,006.5 µs difference between C mount and caps medians. A
nonstationary guest can separate different workloads in time.

Before running this sensitivity study, fix these choices:

- Keep the original three workloads, binary identities of the C and native
  jailers, warm-up, calibration and per-case CRRC sequence, 8 launches per
  measured batch, median estimator, 15% and 3× repeat-noise floors. Keep the
  strict positive control C mount wall median > C caps wall median. A failed
  run is inconclusive, never silently discarded or retried by the program.
- Change only the cross-case order. For row j = 0..23 visit cases in order
  (j + i) mod 3, i = 0..2, where the cases are caps, mount, aliases. Every
  case is first, middle and last exactly eight times. Verify the 72-row
  schedule in addition to the per-case rows, with a negative control that
  cannot change any per-case estimate.
- Run two complete five-VM observations: first on the fixed products with
  the new bench driver, then including rebuild and packaging. Report both
  independent of outcome, with no speed claim, no pooling across schedules,
  no choice of thresholds after observing results and no change to the
  deployment gates. Keep --contiguous to re-run the original design.
- Full-system TCG does not measure Cortex-A53 performance. The controls
  address whether this experiment is interpretable, not hardware acceptance.
