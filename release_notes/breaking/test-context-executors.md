gpui: `TestAppContext` no longer exposes its hidden executor and dispatcher
fields. Use `cx.background_executor()` and `cx.foreground_executor()` instead.
Import `gpui::TestBackgroundExecutorExt` for clock and scheduler controls.
Use `cx.new_app()` or `cx.new_app_with_text_system(...)` to create another
application on the same scheduler.
