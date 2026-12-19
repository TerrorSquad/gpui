gpui: `VisualTestAppContext` now uses `ApplicationHandle` for executor and text
system access and `AppContext` for shared window and global operations.
[Update native visual tests](#migration) to use those interfaces.

## Migrate `VisualTestAppContext` calls

- Replace the executor fields and `cx.executor()` / `cx.foreground_executor()`
  with `cx.application_handle().background_executor()` or
  `cx.application_handle().foreground_executor()`. Clone the returned
  references if you need owned executors.
- Replace `cx.text_system()` with `cx.application_handle().text_system()`
  and `cx.spawn(future)` with
  `cx.application_handle().foreground_executor().spawn(future)`.
- Import `gpui::AppContext` to keep calling `cx.update_window(...)` and
  `cx.read_global(...)`.
- `wait_for` now measures timeouts against the test scheduler's clock, the
  same clock used for polling.
- Input and action helpers panic if the window is already closed instead of
  silently skipping dispatch.
