# Watchdog RAM probe

Build and load this project through the ROM loader. It runs from RAM and never
writes flash or the filesystem. The 2-second watchdog is fed every half-second
for four seconds. Expect eight `WDT_FEED` records, then `WDT_EXPIRE_NEXT`, followed
by the installed application's boot output after roughly two seconds.

The timeout uses the nominal oscillator rate; this is an expiry/feed functional
check, not a calibrated timing measurement. A watchdog reset should return to
the installed first stage. Check normal boot and BOOT recovery separately.
Do not select a persistent boot mode for this destructive-to-RAM execution test.
