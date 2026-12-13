# udhcpc: preregistered cost model

- Price one steady 60 s WAN renewal as client wake + bound UDP exchange +
  packet/option walk + child environment + one synchronous hook. At ~2/minute,
  #26 D0 records ~1.3–1.4 CPU-ms/s in *children* (about 40 ms per event);
  zero of 13 observed renewals triggered steering. #23 R4 and #28 wan.py
  price callback work, not the client. We keep the callback. Predicted savings
  in its work, forks and netifd: **zero**. Do not book the other PRs' savings.
- Unknown: parent scan/format/allocation cost and kernel time; measure separately.
  Against patched production-optimized source, compare the same deterministic
  benign exchanges through both main loops with transport and hook execution
  replaced. Expect improvement as the number of TLVs increases (C's list scan
  per option and repeated string construction); no prior claim for the small
  case. Verify output and event counts first. Measure A/A and balanced pairs;
  effects below the larger of measurement noise or 5% are unresolved. Keep
  negative results. Test syscall work structurally; don't convert it to cycles.
- An extra standalone ELF costs flash since BusyBox must remain intact. Measure
  SDK artifact and squashfs delta separately. No claimed change to whole-device
  CPU, memory, availability, power or latency without controlled target trials.
