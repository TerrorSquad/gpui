gpui: `TestAppContext` no longer exposes its hidden executor and dispatcher
fields. [Use executor methods and the test app builder](#migration) instead.

## Configure test scheduling and application sessions

Replace `cx.background_executor` and `cx.foreground_executor` with
`cx.background_executor()` and `cx.foreground_executor()`.
Import `gpui::TestBackgroundExecutorExt` for clock and scheduler controls.
Use `cx.new_app()` or `cx.new_app_builder().with_text_system(text).build()`
to create another application on the same scheduler. Setting `with_seed`
explicitly selects a new, independent scheduler.

The hidden `TestDispatcher` wrapper has been removed. Replace
`TestAppContext::build` and `build_with_text_system` with the builder.
`run_test` and `run_test_once` pass `Arc<gpui_scheduler::TestScheduler>`
directly. On `VisualTestAppContext`, use `cx.advance_clock(...)` and
`cx.run_until_parked()` instead of `cx.platform().dispatcher()`.
