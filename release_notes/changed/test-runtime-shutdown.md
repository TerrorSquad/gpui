gpui: `TestAppContext` now runs cleanup callbacks and requests shutdown
when its last owner drops, including for apps created by `cx.new_app()`.
Use `cx.quit()` to shut down earlier, even if clones remain. Repeated calls
do not run cleanup or drain the scheduler again. If you quit or drop the last
context inside an app read or update, drive the test scheduler after returning
from that borrow to complete shutdown. When quitting between app accesses,
cleanup runs before shutdown flushes pending effects.
