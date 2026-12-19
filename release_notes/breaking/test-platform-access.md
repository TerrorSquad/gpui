gpui: `TestAppContext` exposes its simulated platform through `platform()`.
[Use `TestPlatform` and `TestWindow`](#migration) for low-level simulation and
inspection instead of forwarding methods on the app context.

## Migrate test platform and window calls

For platform-wide operations such as clipboard access, dialogs, display
changes, system notifications, and restart expectations, insert `platform()`
before the existing method name. For example, replace `cx.opened_url()` with
`cx.platform().opened_url()`. For clipboard access on either simulated or
native visual contexts, import `gpui::Platform as _` and call
`cx.platform().read_from_clipboard()` or `cx.platform().write_to_clipboard(item)`.

For window-specific operations, look up the window first and drop `window_`
from the simulation method name. For example, replace
`cx.simulate_window_resize(handle, size)` with:

```rust
cx.platform().window(handle).unwrap().simulate_resize(size);
```

Convert a typed `WindowHandle` with `.into()` for the lookup. The lookup
returns `None` if the window is no longer registered.

High-level helpers such as `run_until_parked`, `dispatch_action`, and
`simulate_keystrokes` stay on `TestAppContext`.
