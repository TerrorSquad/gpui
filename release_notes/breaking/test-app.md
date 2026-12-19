gpui: `TestApp` and `TestAppWindow` have been removed. [Migrate to
`TestAppContext` and `VisualTestContext`](#migration) and drive queued work
and frames explicitly.

## Migrate standalone simulated app and window tests

Replace `TestApp::new()` with `TestAppContext::single()`. For a custom
scheduler seed, assets or text system, use `TestAppContext::builder()`
with `.with_seed(seed)`, `.with_assets(assets)` or
`.with_text_system(text_system)` before `.build()`.

Before:

```rust
let mut app = TestApp::new();
let mut window = app.open_window(MyView::new);
window.update(|view, _, cx| view.refresh(cx));
assert_eq!(window.title().as_deref(), Some("Ready"));
```

After:

```rust
let mut app = TestAppContext::single();
let window = app.add_window(MyView::new);
let mut cx = VisualTestContext::from_window(window.into(), &app);
cx.run_until_parked();

window.update(&mut cx, |view, _, cx| view.refresh(cx)).unwrap();
cx.run_until_parked();
assert_eq!(cx.window_title().as_deref(), Some("Ready"));
```

Use the typed `WindowHandle` to update or read a root view (`update`,
`read_with`) or get its entity (`entity`). Use `VisualTestContext` for
input, resize and window inspection. Pass `Modifiers::none()` to mouse
helpers for unmodified input. `simulate_click` sends a primary click; to
click another button, call `simulate_mouse_down` and `simulate_mouse_up`
with that button. Use `cx.new(...)` from `AppContext` to create an entity
and `Entity::update` or `Entity::read_with` to access it.

App and window updates still flush synchronous effects, but they no longer
drain ready tasks or deliver a display tick. Call `run_until_parked()` on
the app or visual context before inspecting results that depend on queued work
or a rendered frame. Each call delivers at most one scheduled frame per window
without advancing virtual time. Platform input simulation still delivers a
pending frame before hit testing. `simulate_keystrokes` and `simulate_input`
drain after the sequence, not between keys. If each key needs its own frame,
simulate one key at a time. For custom window options, call
`cx.application_handle().open_window(options, ...)` on `TestAppContext` and
wrap the resulting handle in a `VisualTestContext`.

Replace `TestAppWindow::draw()` with
`app.platform().window(window.into()).unwrap().force_frame()` to request a
redraw and presentation even when there is no pending frame. This does not
drain tasks or advance virtual time.

An owned `VisualTestContext` keeps the app alive after you drop the parent
`TestAppContext`. A `WindowHandle` alone does not keep the app alive.
