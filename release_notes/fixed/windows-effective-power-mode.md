gpui_platform_windows: Report the Windows effective power mode and its changes.
Only Battery Saver reports `LowPower`, so "Best power efficiency" doesn't
throttle frames. When only battery saver status is available, report `Unknown`
instead of `HighPower` while battery saver is off.
