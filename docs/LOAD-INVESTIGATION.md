# Obtuse APC load and runtime investigation

## Observations

Passive sampling on 2026-12-04 captured 36 paired readings over 350.0 seconds
with the system online and no NUT errors. GPU power was 41.90–43.22 W (mean
42.28 W) and GPU utilization was 0–3%. Observed whole-host CPU utilization was
3.75–8.64% from /proc/stat. CPU power measurements were unavailable to the
collector. Input voltage varied between 119 and 120 V. NUT reported 7% load,
5,468 s (91.1 min) runtime, 100% charge and 13.6 V battery voltage throughout.
The earlier owner observation was approximately 87 minutes. The reporting was
static in this observation window, with only small naturally occurring load
variation. The sample cannot establish quantization, offset, nonlinearity,
absolute scale or response under a larger load change.

The UPS is rated at 550 VA and 330 W. If the 7% value were percent of rated
real power, it would correspond to 23.1 W, below the GPU reading alone.
Even a simple 7% of 550 VA gives 38.5 VA. GPU telemetry is an internal DC
estimate. Meter measurements of total UPS output, including real and apparent
power, are needed to assess the reported quantity. Owner confirms the server
is on a battery-backed outlet and has survived utility outages. The owner
reports a Duracell replacement within approximately three years, with the
exact installation date unknown. The exposed 2015 date and `battery.date:
not set` provide no evidence about the replacement pack's age or capacity.
[APC BE550G datasheet](https://media.distributordatasolutions.com/xml_apc/2025q2/documents/638d656f4dcd5a73e8781f0658bb89ffc087f91e.pdf#page=1)

## Driver paths and interpretation

Installed packages were Ubuntu `nut-client` and `nut-server`
`2.8.1-3.1ubuntu2`. Driver data was APC HID 0.100, internal usbhid-ups 0.52,
libusb 1.0.27, USB 051d:0002, firmware reported as `904.W1 .D`. The tagged
APC mapping offers `UPS.Output.PercentLoad` formatted to one decimal place
and `UPS.PowerConverter.PercentLoad` formatted as an integer. The observed
integer is consistent with the latter path. Identifying the actual path
requires the device's report descriptor and raw HID fields. Neither mapping
applies an APC-specific load conversion.

Generic HID processing decodes integer fields, uses descriptor logical
and physical ranges and applies a unit exponent with HID unit-table
adjustment. A report descriptor or data signedness/range error could affect
interpretation. The passive NUT protocol omits actual bit locations, unit,
exponent, logical and physical endpoints, so this capture cannot demonstrate
a descriptor defect. No kernel HID report descriptor for this unit was
available in the inspected sysfs path while the USB driver ran.
[NUT 2.8.1 APC mapping](https://github.com/networkupstools/nut/blob/v2.8.1/drivers/apc-hid.c) ·
[NUT 2.8.1 HID conversion](https://github.com/networkupstools/nut/blob/v2.8.1/drivers/libhid.c)

The driver reported `pollinterval=2` and `pollfreq=30`. Quick status
polling and less frequent full polling are distinct, and `LIST VAR` returns
the upsd snapshot. Both mapped load and runtime paths are ordinary, non-quick
variables in the APC table. The capture covered more than eleven 30-second
periods, with input voltage changing, so the whole data stream was active.
It remains possible for the load field to be cached or quantized by the UPS.
The device exposed no output voltage or alternative real-power metric in
NUT. The sampled runtime comes from HID `RunTimeToEmpty` (Battery or
PowerSummary), with no runtime computation from load in this specific
mapping. Both values could reflect a common firmware estimate internally.
Battery capacity, state of charge, age and learned calibration can affect a
runtime estimate. The passive evidence does not establish which is
responsible. No confirmed source tied this firmware revision to a matching
scaling defect in this model.
[NUT 2.8.1 usbhid-ups driver](https://github.com/networkupstools/nut/blob/v2.8.1/drivers/usbhid-ups.c) ·
[Schneider Electric runtime guidance](https://www.se.com/th/en/faqs/FA343240/)

## Collector and later controlled correlation

```sh
umask 077
./tools/correlate.py --ups apc550 --interval 10 --samples 36 > observed.jsonl
```

The collector keeps a read-only NUT TCP connection. It samples existing GPU
telemetry, CPU utilization and readable powercap energy counters. GPU/CPU
sampling is observation only. Account for the powercap sampling interval and
counter wrap when calculating watts. The captured readings support leaving
both UPS load and runtime advisory.

A controlled trial requires separate owner approval and prior electrical
review of the known grounding fault and unexplained audible alarm. Have a
qualified electrician inspect and resolve the wiring fault before load
plateaus or outage testing. [APC site wiring fault guidance](https://www.se.com/in/en/faqs/FA158817/)
Use a rated true-RMS AC power meter on the protected output with overlapping
W, VA and power-factor readings. Start with utility present and a stable,
low load. Record a clean baseline, use only authorized safe load plateaus
well below both UPS continuous ratings, hold each plateau multiple 30 s driver
cycles and return to baseline between plateaus. Stop on an audible or wiring
alarm, overload, low battery, unexpected transfer, communication loss,
voltage instability, abnormal temperature, or reaching the agreed W/VA
limits. Preserve sample timing, plateaus, and the load connection layout.

Compare rising and falling plateaus against both real and apparent power.
Look for update delays and repeated steps to distinguish stale and quantized
behavior, and compare the intercept, slope and residuals to identify a
candidate scale or offset. If the discrepancy persists, arrange a separate
maintenance capture of the single active driver's USB HID report descriptor
and reports, or use a vendor-supported observation method. Correlate raw HID
integers with NUT output and meter readings before proposing a correction.
A separate approved runtime test with a verified load, known battery
condition and a safe stop threshold would be needed to validate actual
backup duration. No utility disruption, USB contention, self-test, forced
workload, calibration, driver change or firmware change was performed.
