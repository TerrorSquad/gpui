gpui: `HeadlessAppContext` has been removed. [Configure `TestAppContext`
for headless rendering](#migration) instead.

## Migrate headless tests to `TestAppContext`

Replace `HeadlessAppContext::with_platform(text_system, assets, renderer_factory)` with:

```rust
let mut cx = TestAppContext::builder()
    .with_text_system(text_system)
    .with_assets(assets)
    .with_renderer_factory(renderer_factory)
    .build();
```

Omit `.with_renderer_factory(...)` for tests that previously used `new` or
`with_asset_source`, and omit `.with_assets(...)` if you don't need a custom
asset source. Use `open_headless_window` instead of `open_window` to create
a hidden, unfocused window with the same fallible constructor.

`capture_screenshot` still delivers one pending frame for that window before
readback. Call `run_until_parked` separately to settle tasks. Import
`gpui::AppContext` for `update_window`, and use the executor accessors instead
of the former public executor fields. With `gpui::TestBackgroundExecutorExt`
in scope, use `cx.background_executor()` to advance the clock or change parking
behavior. To simulate a scale change, look up the test window with
`cx.platform().window(window)` and call `simulate_scale_factor_change` on it.
