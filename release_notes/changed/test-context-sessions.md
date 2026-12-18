gpui: Cloning `TestAppContext` or `TestDispatcher` now preserves the foreground
session. Use `cx.new_app()` for another application or `dispatcher.new_session()`
for a separate session on the same scheduler. `TestApp` now implements
`AppContext` and drives ready tasks and a display tick after generic updates
just as it does after `TestApp::update`.
