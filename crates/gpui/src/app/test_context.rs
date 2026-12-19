use crate::{
    Action, AnyWindowHandle, App, AppAccessError, AppContext, Application, ApplicationHandle,
    AssetSource, AsyncApp, AvailableSpace, BackgroundExecutor, Bounds, Capslock, Element, Empty,
    EventEmitter, ForegroundExecutor, Global, GlobalContext, InputEvent, Keystroke, Modifiers,
    ModifiersChangedEvent, MouseButton, Observation, Pixels, Platform, PlatformHeadlessRenderer,
    PlatformTextSystem, Point, Render, Result, Size, Task, TestBackgroundExecutorExt as _,
    TextSystem, Window, WindowBounds, WindowContext, WindowHandle, WindowOptions, WindowVisibility,
    app::test_input,
    platform::{TestPlatform, TestWindow},
};
use anyhow::{anyhow, bail};
use futures::StreamExt;

use std::{cell::RefCell, future::Future, rc::Rc, sync::Arc, time::Duration};

pub(super) struct TestRuntime<P> {
    pub(super) app: ApplicationHandle,
    pub(super) platform: Rc<P>,
    cleanup: RefCell<Option<Vec<Box<dyn FnOnce()>>>>,
}

impl<P: Platform + 'static> TestRuntime<P> {
    pub(super) fn start(platform: Rc<P>, assets: Arc<dyn AssetSource>) -> Self {
        let application = Application::with_platform(platform.clone())
            .with_shared_assets(assets)
            .with_http_client(http_client::FakeHttpClient::with_404_response())
            .with_quit_mode(crate::QuitMode::Explicit);
        Self {
            platform,
            app: application.run_embedded(|_| {}),
            cleanup: RefCell::new(Some(Vec::new())),
        }
    }
}

impl<P> TestRuntime<P> {
    fn quit(&self) {
        let Some(callbacks) = self.cleanup.take() else {
            return;
        };
        let cleanup = move || {
            for callback in callbacks {
                callback();
            }
        };
        match self.app.check_can_update() {
            Ok(()) => Self::finish_quit(&self.app, cleanup),
            Err(AppAccessError::Borrowed { .. }) => {
                let app = self.app.clone();
                self.app
                    .foreground_executor()
                    .spawn(async move { Self::finish_quit(&app, cleanup) })
                    .detach();
            }
            Err(AppAccessError::Quitting | AppAccessError::Released) => cleanup(),
        }
    }

    fn finish_quit(app: &ApplicationHandle, cleanup: impl FnOnce()) {
        cleanup();
        app.read(App::quit);
        app.background_executor().run_until_parked();
    }
}

impl<P> Drop for TestRuntime<P> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.quit();
        }
    }
}

/// Simulated windows start inactive, but successive test frames need not be
/// separated by any clock time. Explicit window options still control pacing.
pub(super) fn test_window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        inactive_frame_interval: None,
        ..Default::default()
    }
}

enum TestSchedule {
    Standalone(u64),
    Shared {
        executor: ForegroundExecutor,
        fn_name: Option<&'static str>,
    },
}

/// Configures a simulated application. Each window can optionally
/// create its own renderer for screenshot capture.
pub struct TestAppBuilder {
    schedule: TestSchedule,
    assets: Arc<dyn AssetSource>,
    text_system: Arc<dyn PlatformTextSystem>,
    renderer_factory: Option<crate::HeadlessRendererFactory>,
}

impl TestAppBuilder {
    fn new(schedule: TestSchedule) -> Self {
        Self {
            schedule,
            assets: Arc::new(()),
            text_system: Arc::new(crate::NoopTextSystem),
            renderer_factory: None,
        }
    }

    /// Selects an independent scheduler with this seed, even on a builder
    /// returned by [`TestAppContext::new_app_builder`].
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.schedule = TestSchedule::Standalone(seed);
        self
    }

    /// Supplies assets to the embedded application.
    pub fn with_assets(mut self, assets: Arc<dyn AssetSource>) -> Self {
        self.assets = assets;
        self
    }

    /// Replaces the default no-op text system.
    pub fn with_text_system(mut self, text_system: Arc<dyn PlatformTextSystem>) -> Self {
        self.text_system = text_system;
        self
    }

    /// Creates a headless renderer when a window opens.
    pub fn with_renderer_factory(
        mut self,
        factory: impl Fn() -> Result<Option<Box<dyn PlatformHeadlessRenderer>>> + 'static,
    ) -> Self {
        self.renderer_factory = Some(Box::new(factory));
        self
    }

    /// Starts the configured application in its own foreground session.
    pub fn build(self) -> TestAppContext {
        let (executor, fn_name) = match self.schedule {
            TestSchedule::Standalone(seed) => {
                (crate::test::new_scheduler(seed).foreground().into(), None)
            }
            TestSchedule::Shared { executor, fn_name } => (executor, fn_name),
        };
        let platform =
            TestPlatform::with_resources(executor, self.text_system, self.renderer_factory);
        TestAppContext {
            runtime: Rc::new(TestRuntime::start(platform, self.assets)),
            fn_name,
        }
    }
}

/// A context for driving an embedded application with a deterministic scheduler.
/// `#[gpui::test]` calls [`Self::quit`] at teardown. Manually created apps
/// shut down when their last context drops or when explicitly quit.
#[derive(Clone)]
pub struct TestAppContext {
    runtime: Rc<TestRuntime<TestPlatform>>,
    fn_name: Option<&'static str>,
}

impl AppContext for TestAppContext {
    fn read_app<R>(&self, read: impl FnOnce(&App) -> R) -> R {
        self.read(read)
    }

    fn update_app<R>(&mut self, update: impl FnOnce(&mut App) -> R) -> R {
        self.update(update)
    }
}

impl TestAppContext {
    /// The embedded application driven by this context.
    pub fn application_handle(&self) -> &ApplicationHandle {
        &self.runtime.app
    }

    /// Returns the simulated platform used by this test's application.
    pub fn platform(&self) -> &TestPlatform {
        &self.runtime.platform
    }

    /// Configures a standalone application. Its scheduler uses `SEED`, falling back to zero.
    pub fn builder() -> TestAppBuilder {
        TestAppBuilder::new(TestSchedule::Standalone(crate::test::default_seed()))
    }

    #[doc(hidden)]
    pub fn for_test(scheduler: &Arc<gpui_scheduler::TestScheduler>, name: &'static str) -> Self {
        TestAppBuilder::new(TestSchedule::Shared {
            executor: scheduler.foreground().into(),
            fn_name: Some(name),
        })
        .build()
    }

    /// Creates a standalone application using the default builder settings.
    pub fn single() -> Self {
        Self::builder().build()
    }

    /// The name of the test function that created this `TestAppContext`
    pub fn test_function_name(&self) -> Option<&'static str> {
        self.fn_name
    }

    /// Creates a separate app with its own foreground session on the same scheduler.
    pub fn new_app(&self) -> TestAppContext {
        self.new_app_builder().build()
    }

    /// Configures another application on the same scheduler. Assets, text and
    /// rendering start with the standalone defaults, not the parent's resources.
    pub fn new_app_builder(&self) -> TestAppBuilder {
        let executor = self.background_executor();
        let session = crate::test::scheduler(executor).allocate_session_id();
        let local = gpui_scheduler::LocalExecutor::for_session(
            executor.as_ref().scheduler().clone(),
            session,
        );
        TestAppBuilder::new(TestSchedule::Shared {
            executor: local.into(),
            fn_name: self.fn_name,
        })
    }

    /// Runs cleanup and requests shutdown once across all clones. If called
    /// during app access, drive the scheduler after that access returns.
    pub fn quit(&self) {
        self.runtime.quit();
    }

    /// Register cleanup before app shutdown. Runs immediately if quit has
    /// already been requested.
    pub fn on_quit(&mut self, f: impl FnOnce() + 'static) {
        if let Some(callbacks) = self.runtime.cleanup.borrow_mut().as_mut() {
            callbacks.push(Box::new(f));
            return;
        }
        f();
    }

    /// Returns an executor (for running tasks in the background)
    pub fn executor(&self) -> BackgroundExecutor {
        self.background_executor().clone()
    }

    /// Returns the application's background executor without cloning it.
    pub fn background_executor(&self) -> &BackgroundExecutor {
        self.application_handle().background_executor()
    }

    /// Returns an executor (for running tasks on the main thread)
    pub fn foreground_executor(&self) -> &ForegroundExecutor {
        self.application_handle().foreground_executor()
    }

    /// Gives you an `&mut App` for the duration of the closure
    pub fn update<R>(&self, f: impl FnOnce(&mut App) -> R) -> R {
        self.application_handle().update(f)
    }

    /// Gives you an `&App` for the duration of the closure
    pub fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        self.application_handle().read(f)
    }

    /// Returns whether the application has a global of type `G`.
    pub fn has_global<G: Global>(&self) -> bool {
        self.read(App::has_global::<G>)
    }

    /// Reads a global if it exists.
    pub fn try_read_global<G: Global, R>(&self, read: impl FnOnce(&G, &App) -> R) -> Option<R> {
        self.read(|app| Some(read(app.try_global()?, app)))
    }

    /// Sets or replaces a global.
    pub fn set_global<G: Global>(&mut self, global: G) {
        self.update(|app| app.set_global(global))
    }

    /// Updates an existing global. Panics if the global is absent.
    pub fn update_global<G: Global, R>(&mut self, update: impl FnOnce(&mut G, &mut App) -> R) -> R {
        self.update(|app| app.update_global(update))
    }

    /// Opens a window sized to the simulated display.
    #[track_caller]
    pub fn add_window<F, V>(&mut self, build_window: F) -> WindowHandle<V>
    where
        F: FnOnce(&mut Window, &mut Context<V>) -> V,
        V: 'static + Render,
    {
        // Some tests rely on the window size matching the bounds of the test display
        let bounds = self.read(|cx| Bounds::maximized(None, cx));
        self.open_window_with_bounds(bounds, build_window)
    }

    /// Opens a new window with a specific size.
    ///
    /// Unlike `add_window` which uses maximized bounds, this allows controlling
    /// the window dimensions, which is important for layout-sensitive tests.
    #[track_caller]
    pub fn open_window<F, V>(
        &mut self,
        window_size: Size<Pixels>,
        build_window: F,
    ) -> WindowHandle<V>
    where
        F: FnOnce(&mut Window, &mut Context<V>) -> V,
        V: 'static + Render,
    {
        self.open_window_with_bounds(Bounds::new(Point::default(), window_size), build_window)
    }

    #[track_caller]
    fn open_window_with_bounds<V: Render + 'static>(
        &self,
        bounds: Bounds<Pixels>,
        build_window: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> WindowHandle<V> {
        self.application_handle()
            .open_window(test_window_options(bounds), |window, cx| {
                cx.new(|cx| build_window(window, cx))
            })
            .expect("failed to open test window")
    }

    /// Adds a new window with no content and returns its visual test context.
    #[track_caller]
    pub fn add_empty_window(&mut self) -> VisualTestContext {
        let window = self.add_window(|_, _| Empty);
        self.pumped_visual_context(window.into())
    }

    /// Adds a new window and returns its root view and an owned visual test context.
    /// Bind the context as `mut` to update the window or simulate input.
    #[track_caller]
    pub fn add_window_view<F, V>(&mut self, build_root_view: F) -> (Entity<V>, VisualTestContext)
    where
        F: FnOnce(&mut Window, &mut Context<V>) -> V,
        V: 'static + Render,
    {
        let window = self.add_window(build_root_view);
        let view = window
            .entity(self)
            .expect("failed to read test window root");
        (view, self.pumped_visual_context(window.into()))
    }

    fn pumped_visual_context(&self, window: AnyWindowHandle) -> VisualTestContext {
        let cx = VisualTestContext::from_window(window, self);
        cx.run_until_parked();
        cx
    }

    /// returns the TextSystem
    pub fn text_system(&self) -> &Arc<TextSystem> {
        self.runtime.app.text_system()
    }

    /// Returns all windows open in the test.
    pub fn windows(&self) -> Vec<AnyWindowHandle> {
        self.read(App::windows)
    }

    /// Run the given task on the main thread.
    #[track_caller]
    pub fn spawn<Fut, R>(&self, f: impl FnOnce(AsyncApp) -> Fut) -> Task<R>
    where
        Fut: Future<Output = R> + 'static,
        R: 'static,
    {
        self.foreground_executor().spawn(f(self.to_async()))
    }

    /// Runs synchronous work on the test thread by default. If the closure must
    /// wait for another scheduled task, call `cx.executor().allow_blocking_threads()`
    /// first (native tests only). Enabling parking alone does not move the closure.
    #[track_caller]
    pub fn spawn_blocking<R: Send + 'static>(
        &self,
        work: impl FnOnce() -> R + Send + 'static,
    ) -> Task<R> {
        self.background_executor().spawn_blocking(work)
    }

    /// Returns an `AsyncApp` which can be used to run tasks that expect to be on a background
    /// thread on the current thread in tests.
    pub fn to_async(&self) -> AsyncApp {
        self.application_handle().to_async()
    }

    /// Drain ready tasks, deliver one scheduled frame per window, then drain
    /// tasks started by those frames. Follow-up frames wait for the next call.
    /// Use `cx.executor().run_until_parked()` to drain tasks without a display tick.
    pub fn run_until_parked(&self) {
        self.platform().run_until_parked();
    }

    /// Simulate dispatching an action to the currently focused node in the window.
    #[track_caller]
    pub fn dispatch_action<A>(&mut self, window: AnyWindowHandle, action: A)
    where
        A: Action,
    {
        self.update_window(window, |_, window, cx| {
            window.dispatch_action(action.boxed_clone(), cx)
        })
        .expect("failed to dispatch action to test window");

        self.run_until_parked()
    }

    /// Types a space-separated sequence of keystrokes, such as `"cmd-k left"`,
    /// and runs the background executor until it's parked.
    #[track_caller]
    pub fn simulate_keystrokes(&mut self, window: AnyWindowHandle, keystrokes: &str) {
        let os = self.read(|cx| cx.platform_info().os);
        for source in keystrokes.split_whitespace() {
            self.dispatch_keystroke(window, test_input::parse_keystroke(source, os));
        }

        self.run_until_parked()
    }

    /// Types literal text one character at a time, then drives a display tick.
    #[track_caller]
    pub fn simulate_input(&mut self, window: AnyWindowHandle, input: &str) {
        for keystroke in test_input::text(input) {
            self.dispatch_keystroke(window, keystroke);
        }

        self.run_until_parked()
    }

    /// Dispatches a single keystroke without pumping the scheduler.
    #[track_caller]
    pub fn dispatch_keystroke(&mut self, window: AnyWindowHandle, keystroke: Keystroke) {
        self.update_window(window, |_, window, cx| {
            window.dispatch_keystroke(keystroke, cx)
        })
        .expect("failed to dispatch keystroke to test window");
    }

    /// Returns the `TestWindow` backing the given handle.
    #[track_caller]
    pub(crate) fn test_window(&self, window: AnyWindowHandle) -> TestWindow {
        let Some(window) = self.platform().window(window) else {
            panic!("simulated test window not found: {:?}", window.window_id());
        };
        window
    }

    /// Returns a stream of notifications whenever the entity calls [`Context::notify`].
    /// The stream drains and ends when the entity is released. Dropping it unsubscribes.
    pub fn notifications<T: 'static>(&mut self, entity: &Entity<T>) -> Observation<()> {
        crate::observe(entity, self)
    }

    /// Returns a stream of events emitted by the given entity.
    /// The stream drains and ends when the entity is released. Dropping it unsubscribes.
    pub fn events<Evt, T: 'static + EventEmitter<Evt>>(
        &mut self,
        entity: &Entity<T>,
    ) -> Observation<Evt>
    where
        Evt: 'static + Clone,
    {
        let (tx, rx) = async_channel::unbounded();
        let subscription = self.update(|cx| {
            cx.subscribe(entity, move |_, event: &Evt, _| {
                let _ = tx.try_send(event.clone());
            })
        });
        Observation::new(rx, subscription)
    }

    /// Runs until the given condition becomes true. (Prefer `run_until_parked` if you
    /// don't need to jump in at a specific time).
    pub async fn condition<T: 'static>(
        &mut self,
        entity: &Entity<T>,
        mut predicate: impl FnMut(&mut T, &mut Context<T>) -> bool,
    ) {
        let timer = self.executor().timer(Duration::from_secs(3));
        let mut notifications = self.notifications(entity);

        use futures::FutureExt as _;
        use futures_concurrency::future::Race as _;

        (
            async {
                loop {
                    if entity.update(self, &mut predicate) {
                        return Ok(());
                    }

                    if notifications.next().await.is_none() {
                        bail!("entity dropped")
                    }
                }
            },
            timer.map(|_| Err(anyhow!("condition timed out"))),
        )
            .race()
            .await
            .unwrap();
    }
}

use derive_more::{Deref, DerefMut};

use super::{Context, Entity};
/// An owned handle to a test window and its shared [`TestAppContext`].
#[derive(Deref, DerefMut, Clone)]
pub struct VisualTestContext {
    #[deref]
    #[deref_mut]
    /// The application context shared by the test's windows.
    pub cx: TestAppContext,
    window: AnyWindowHandle,
}

impl VisualTestContext {
    /// Provides a `Window` and `App` for the duration of the closure.
    #[track_caller]
    pub fn update<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx
            .update_window(self.window, |_, window, cx| f(window, cx))
            .expect("failed to update test window")
    }

    /// Creates a new VisualTestContext. You would typically shadow the passed in
    /// TestAppContext with this, as this is typically more useful.
    /// `let cx = VisualTestContext::from_window(window, cx);`
    pub fn from_window(window: AnyWindowHandle, cx: &TestAppContext) -> Self {
        Self {
            cx: cx.clone(),
            window,
        }
    }

    /// Returns the simulated platform window backing this context.
    ///
    /// Panics if the window is no longer registered.
    #[track_caller]
    pub fn platform_window(&self) -> TestWindow {
        self.cx.test_window(self.window)
    }

    /// Dispatch the action to the currently focused node.
    #[track_caller]
    pub fn dispatch_action<A>(&mut self, action: A)
    where
        A: Action,
    {
        self.cx.dispatch_action(self.window, action)
    }

    /// Read the title off the window (set by `Window#set_window_title`)
    #[track_caller]
    pub fn window_title(&self) -> Option<String> {
        self.platform_window().title()
    }

    /// Read the document path off the window (set by `Window#set_document_path`)
    #[track_caller]
    pub fn document_path(&self) -> Option<std::path::PathBuf> {
        self.platform_window().document_path()
    }

    /// Read the last previewed file and its dismiss keystrokes off the window
    /// (set by `Window#preview_file`)
    #[track_caller]
    pub fn previewed_file(&self) -> Option<(std::path::PathBuf, Vec<crate::KeybindingKeystroke>)> {
        self.platform_window().previewed_file()
    }

    /// Simulate a sequence of keystrokes `cx.simulate_keystrokes("cmd-p escape")`
    /// Automatically runs until parked.
    #[track_caller]
    pub fn simulate_keystrokes(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(self.window, keystrokes)
    }

    /// Simulate typing text `cx.simulate_input("hello")`
    /// Automatically runs until parked.
    #[track_caller]
    pub fn simulate_input(&mut self, input: &str) {
        self.cx.simulate_input(self.window, input)
    }

    /// Simulate a mouse move event to the given point
    #[track_caller]
    pub fn simulate_mouse_move(
        &mut self,
        position: Point<Pixels>,
        button: impl Into<Option<MouseButton>>,
        modifiers: Modifiers,
    ) {
        self.simulate_event(test_input::mouse_move(position, button.into(), modifiers))
    }

    /// Simulate a mouse down event to the given point
    #[track_caller]
    pub fn simulate_mouse_down(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
    ) {
        self.simulate_event(test_input::mouse_down(position, button, modifiers))
    }

    /// Simulate a mouse up event to the given point
    #[track_caller]
    pub fn simulate_mouse_up(
        &mut self,
        position: Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
    ) {
        self.simulate_event(test_input::mouse_up(position, button, modifiers))
    }

    /// Simulate a primary mouse click at the given point
    #[track_caller]
    pub fn simulate_click(&mut self, position: Point<Pixels>, modifiers: Modifiers) {
        self.simulate_mouse_down(position, MouseButton::Left, modifiers);
        self.simulate_mouse_up(position, MouseButton::Left, modifiers);
    }

    /// Simulates a precise pointer scroll, as from a trackpad.
    #[track_caller]
    pub fn simulate_scroll(&mut self, position: Point<Pixels>, delta: Point<Pixels>) {
        self.simulate_event(crate::ScrollEvent {
            position,
            delta: crate::ScrollDelta::Pixels(delta),
            modifiers: Modifiers::default(),
            touch_phase: crate::TouchPhase::Moved,
            source: crate::ScrollSource::Pointer,
        });
    }

    /// Simulate a modifiers changed event
    #[track_caller]
    pub fn simulate_modifiers_change(&mut self, modifiers: Modifiers) {
        self.simulate_event(ModifiersChangedEvent {
            modifiers,
            capslock: Capslock { on: false },
        })
    }

    /// Simulate a capslock changed event
    #[track_caller]
    pub fn simulate_capslock_change(&mut self, on: bool) {
        self.simulate_event(ModifiersChangedEvent {
            modifiers: Modifiers::none(),
            capslock: Capslock { on },
        })
    }

    /// Simulates the user resizing the window to the new size.
    #[track_caller]
    pub fn simulate_resize(&self, size: Size<Pixels>) {
        self.platform_window().simulate_resize(size)
    }

    /// Simulates a change in whether the platform is presenting this window.
    #[track_caller]
    pub fn simulate_visibility_change(&self, visibility: WindowVisibility) {
        self.platform_window()
            .simulate_visibility_change(visibility);
    }

    /// Simulates the window moving to a display with a different scale factor.
    #[track_caller]
    pub fn simulate_scale_factor_change(&self, scale_factor: f32) {
        self.platform_window()
            .simulate_scale_factor_change(scale_factor)
    }

    /// Returns the bounds of the element with the given debug selector.
    ///
    /// Returns `None` in builds without `debug_assertions`, which don't record
    /// selectors; see [`crate::InteractiveElement::debug_selector`].
    #[track_caller]
    pub fn debug_bounds(&mut self, selector: &'static str) -> Option<Bounds<Pixels>> {
        self.update(|window, _| window.debug_bounds(selector))
    }

    /// Simulates a screen reader connecting to this window.
    #[track_caller]
    pub fn simulate_accessibility_activation(&self) {
        self.platform_window().simulate_accessibility_activation();
        self.run_until_parked();
    }

    /// Deliver pending window work before painting the element so it remains
    /// the hit-test target for the next simulated event.
    #[track_caller]
    pub fn draw<E>(
        &mut self,
        origin: Point<Pixels>,
        space: impl Into<Size<AvailableSpace>>,
        f: impl FnOnce(&mut Window, &mut App) -> E,
    ) -> (E::RequestLayoutState, E::PrepaintState)
    where
        E: Element,
    {
        self.platform_window().simulate_scheduled_frame();
        self.update(|window, cx| window.draw_element_for_test(origin, space.into(), f, cx))
    }

    /// Deliver a pending frame before platform input so hit testing uses the
    /// latest layout. Drain ready work and a display tick after dispatch.
    #[track_caller]
    pub fn simulate_event<E: InputEvent>(&mut self, event: E) {
        let event = event.to_platform_input();
        self.platform_window().simulate_scheduled_frame();
        // The frame callback may close the window.
        if let Some(window) = self.platform().window(self.window) {
            window.simulate_input(event);
        }
        self.run_until_parked();
    }

    /// Simulates the user blurring the window.
    #[track_caller]
    pub fn deactivate_window(&self) {
        self.platform_window();
        if Some(self.window) == self.platform().active_window() {
            self.platform().set_active_window(None)
        }
        self.run_until_parked();
    }

    /// Simulates the user closing the window.
    /// Returns true if the window was closed.
    #[track_caller]
    pub fn simulate_close(&self) -> bool {
        self.platform_window().simulate_should_close()
    }
}

impl AppContext for VisualTestContext {
    fn read_app<R>(&self, read: impl FnOnce(&App) -> R) -> R {
        self.cx.read(read)
    }

    fn update_app<R>(&mut self, update: impl FnOnce(&mut App) -> R) -> R {
        self.cx.update(update)
    }

    fn update_for_entity_creation<R>(&mut self, create: impl FnOnce(&mut App) -> R) -> R {
        self.update(|_, cx| create(cx))
    }
}

impl WindowContext for VisualTestContext {
    type Result<T> = T;

    fn window_handle(&self) -> AnyWindowHandle {
        self.window
    }

    fn update_context_window<R>(&mut self, update: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.update(update)
    }

    fn update_window_entity<V: 'static, R>(
        &mut self,
        view: &Entity<V>,
        update: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R,
    ) -> R {
        let view = view.clone();
        self.cx
            .with_window(view.entity_id(), |window, app| {
                view.update(app, |v, cx| update(v, window, cx))
            })
            .expect("entity has no current window; use `update` instead of `update_in`")
    }
}

#[cfg(test)]
mod tests {
    use crate::TestBackgroundExecutorExt as _;
    use crate::{
        App, AppContext as _, Empty, EventEmitter, PathPromptOptions, SystemNotification,
        SystemNotificationAction, SystemNotificationResponse, TestAppContext, VisualTestContext,
        WindowContext as _,
    };
    use futures::{FutureExt as _, StreamExt as _};
    use std::cell::{Cell, RefCell};
    use std::mem::DropGuard;
    use std::path::PathBuf;
    use std::rc::Rc;

    struct StreamEmitter;
    impl EventEmitter<u32> for StreamEmitter {}

    #[gpui::test]
    fn entity_streams_unsubscribe_on_drop(cx: &mut TestAppContext) {
        let entity = cx.new(|_| StreamEmitter);
        drop(cx.notifications(&entity));
        drop(cx.events(&entity));

        cx.read(|app| {
            let id = entity.entity_id();
            let observers = app.observers.remove(&id).into_iter().count();
            let release_listeners = app.release_listeners.remove(&id).into_iter().count();
            let event_listeners = app.event_listeners.remove(&id).into_iter().count();
            assert_eq!((observers, release_listeners, event_listeners), (0, 0, 0));
        });
    }

    #[gpui::test]
    fn entity_streams_events_do_not_access_the_emitter(cx: &mut TestAppContext) {
        let entity = cx.new(|_| StreamEmitter);
        cx.update(App::clear_accessed_entities);
        let mut events = cx.events(&entity);
        assert!(cx.update(|app| app.entities.take_accessed().is_empty()));

        cx.update(|app| {
            entity.update(app, |_, cx| cx.emit(1));
            app.clear_accessed_entities();
        });
        assert!(cx.update(|app| app.entities.take_accessed().is_empty()));
        assert_eq!(events.next().now_or_never(), Some(Some(1)));
    }

    #[gpui::test]
    fn entity_streams_drain_on_release(cx: &mut TestAppContext) {
        let entity = cx.new(|_| StreamEmitter);
        let mut notifications = cx.notifications(&entity);
        let mut events = cx.events(&entity);
        entity.update(cx, |_, cx| {
            cx.notify();
            cx.emit(1);
            cx.emit(2);
        });
        entity.update(cx, |_, cx| cx.notify());
        drop(entity);
        cx.update(|_| ());

        assert_eq!(notifications.next().now_or_never(), Some(Some(())));
        assert_eq!(notifications.next().now_or_never(), Some(Some(())));
        assert_eq!(notifications.next().now_or_never(), Some(None));
        assert_eq!(events.next().now_or_never(), Some(Some(1)));
        assert_eq!(events.next().now_or_never(), Some(Some(2)));
        assert_eq!(events.next().now_or_never(), Some(None));
    }

    #[test]
    fn entity_streams_drain_on_app_drop() {
        let mut cx = TestAppContext::single();
        let entity = cx.new(|_| StreamEmitter);
        let mut notifications = cx.notifications(&entity);
        let mut events = cx.events(&entity);
        entity.update(&mut cx, |_, cx| {
            cx.notify();
            cx.emit(1);
        });
        cx.quit();
        drop(entity);
        drop(cx);

        assert_eq!(notifications.next().now_or_never(), Some(Some(())));
        assert_eq!(notifications.next().now_or_never(), Some(None));
        assert_eq!(events.next().now_or_never(), Some(Some(1)));
        assert_eq!(events.next().now_or_never(), Some(None));
    }

    #[gpui::test]
    fn entity_streams_unsubscribe_when_condition_is_cancelled(cx: &mut TestAppContext) {
        let entity = cx.new(|_| StreamEmitter);
        let condition = cx.condition(&entity, |_, _| false);
        assert_eq!(condition.now_or_never(), None);

        cx.read(|app| {
            let id = entity.entity_id();
            assert_eq!(app.observers.remove(&id).into_iter().count(), 0);
            assert_eq!(app.release_listeners.remove(&id).into_iter().count(), 0);
        });
    }

    #[gpui::test]
    fn window_helpers_return_owned_contexts_and_pump_frames(cx: &mut TestAppContext) {
        let frame_window = Rc::new(Cell::new(None));
        let (root, mut first): (_, VisualTestContext) = cx.add_window_view(|window, _| {
            let frame_window = frame_window.clone();
            window.on_next_frame(move |window, _| frame_window.set(Some(window.window_handle())));
            Empty
        });
        let first_id = first.window_handle();
        assert_eq!(frame_window.take(), Some(first_id));
        first.update(|window, _| {
            assert_eq!(window.root::<Empty>().unwrap().unwrap(), root);
            let frame_window = frame_window.clone();
            window.on_next_frame(move |window, _| frame_window.set(Some(window.window_handle())));
        });

        let mut second: VisualTestContext = cx.add_empty_window();
        assert_eq!(frame_window.get(), Some(first_id));
        assert_ne!(second.window_handle(), first_id);
        drop(first);
        second.update(|window, _| assert!(window.root::<Empty>().flatten().is_some()));
    }

    fn expect_shutdown(app: &App, check_cleanup: impl Fn() + 'static) {
        let completed = Rc::new(DropGuard::new(Cell::new(false), |completed| {
            assert!(
                completed.get() || std::thread::panicking(),
                "quit future was not polled"
            );
        }));
        app.on_app_quit(move |_| {
            check_cleanup();
            let completed = completed.clone();
            async move { completed.set(true) }
        })
        .detach();
    }

    fn expect_test_shutdown(cx: &mut TestAppContext) {
        let cleanup_ran = Rc::new(Cell::new(false));
        let flag = cleanup_ran.clone();
        cx.on_quit(move || flag.set(true));
        cx.read(|app| {
            expect_shutdown(app, move || {
                assert!(
                    cleanup_ran.get(),
                    "test cleanup must run before app shutdown"
                );
            })
        });
    }

    #[cfg(not(target_family = "wasm"))]
    #[gpui::test]
    async fn spawn_blocking_can_wait_for_test_thread(cx: &mut TestAppContext) {
        let executor = cx.executor();
        let caller = std::thread::current().id();
        executor.allow_blocking_threads();
        assert_eq!(
            executor.spawn(async { std::thread::current().id() }).await,
            caller
        );
        let (started, ready) = futures::channel::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let worker_executor = executor.clone();
        let task = cx.spawn_blocking(move || {
            let worker = std::thread::current().id();
            assert!(!worker_executor.is_main_thread());
            started.send(worker).unwrap();
            wait.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
        });
        executor.forbid_blocking_threads();
        assert_ne!(ready.await.unwrap(), caller);
        assert_eq!(
            cx.spawn_blocking(|| std::thread::current().id()).await,
            caller
        );
        release.send(42).unwrap();
        assert_eq!(task.await, 42);

        executor.allow_parking();
        assert_eq!(
            cx.spawn_blocking(|| std::thread::current().id()).await,
            caller
        );
        executor.forbid_parking();
    }

    #[gpui::test]
    async fn test_context_runs_shutdown(cx: &mut TestAppContext) {
        expect_test_shutdown(cx);
    }

    #[gpui::test]
    fn cloned_context_keeps_its_session(cx: &mut TestAppContext) {
        let mut clone = cx.clone();
        assert!(std::ptr::eq(
            clone.foreground_executor(),
            cx.foreground_executor()
        ));
        assert!(std::ptr::eq(
            clone.background_executor(),
            cx.background_executor()
        ));
        cx.read(|app| clone.read(|cloned_app| assert!(std::ptr::eq(app, cloned_app))));
        expect_test_shutdown(&mut clone);
        drop(clone);
    }

    #[gpui::test]
    fn test_contexts_get_distinct_sessions(cx: &mut TestAppContext, other: &mut TestAppContext) {
        let new_app = cx.new_app();
        assert_eq!(
            cx.test_function_name(),
            Some("test_contexts_get_distinct_sessions")
        );
        assert_eq!(new_app.test_function_name(), cx.test_function_name());
        let standalone = cx.new_app_builder().with_seed(5).build();
        assert!(!std::sync::Arc::ptr_eq(
            standalone.foreground_executor().as_ref().scheduler(),
            cx.foreground_executor().as_ref().scheduler()
        ));
        let first = cx.foreground_executor().as_ref();
        let second = other.foreground_executor().as_ref();
        let third = new_app.foreground_executor().as_ref();
        assert_ne!(first.session_id(), second.session_id());
        assert_ne!(first.session_id(), third.session_id());
        assert_ne!(second.session_id(), third.session_id());
        assert!(std::sync::Arc::ptr_eq(
            first.scheduler(),
            second.scheduler()
        ));
        assert!(std::sync::Arc::ptr_eq(first.scheduler(), third.scheduler()));
        cx.read(|app| new_app.read(|new_app| assert!(!std::ptr::eq(app, new_app))));
        let window = other.add_window(|_, _| crate::Empty);
        new_app.quit();
        assert_eq!(other.windows(), vec![window.into()]);
    }

    #[test]
    fn fallible_access_distinguishes_borrows_and_release() {
        use crate::AppAccessError;

        let platform =
            crate::platform::TestPlatform::new(crate::test::new_scheduler(0).foreground().into());
        let handle = crate::Application::with_platform(platform).run_embedded(|_| {});
        let weak = handle.to_async();
        handle
            .try_read(|_| {
                weak.try_read(|_| ()).unwrap();
                assert!(matches!(
                    handle.try_update(|_| unreachable!()),
                    Err(AppAccessError::Borrowed { .. })
                ));
            })
            .unwrap();
        let flushed = Rc::new(Cell::new(false));
        weak.try_update(|cx| {
            assert!(matches!(
                weak.try_read(|_| unreachable!()),
                Err(AppAccessError::Borrowed { .. })
            ));
            let flushed = flushed.clone();
            cx.defer(move |_| flushed.set(true));
        })
        .unwrap();
        assert!(flushed.get());
        drop(handle);
        assert!(matches!(
            weak.try_read(|_| unreachable!()),
            Err(AppAccessError::Released)
        ));
        assert!(matches!(
            weak.try_update(|_| unreachable!()),
            Err(AppAccessError::Released)
        ));
    }

    #[test]
    fn application_installs_callbacks_at_launch() {
        let platform =
            crate::platform::TestPlatform::new(crate::test::new_scheduler(0).foreground().into());
        let application = crate::Application::new_inaccessible(platform.clone());
        let text_system = application.text_system();
        let reopened = Rc::new(Cell::new(0));
        application.on_reopen(|_| panic!("replaced callback"));
        application.on_reopen({
            let reopened = reopened.clone();
            move |cx| {
                let reopened = reopened.clone();
                cx.defer(move |_| reopened.set(reopened.get() + 1));
            }
        });
        assert!(platform.app_lifecycle_callback.borrow().is_none());
        assert!(platform.reopen_callback.take().is_none());
        let handle = application.run_embedded(move |cx| {
            assert!(std::sync::Arc::ptr_eq(&text_system, cx.text_system()));
            assert!(cx.accessibility_force_disabled);
        });
        let mut reopen = platform.reopen_callback.take().unwrap();
        reopen();
        assert_eq!(reopened.get(), 1);
        drop(handle);
        reopen();
        assert_eq!(reopened.get(), 1);
    }

    #[test]
    fn test_platform_launches_an_embedded_application() {
        struct Launched;
        impl crate::Global for Launched {}

        let executor = crate::test::new_scheduler(0).foreground().into();
        let platform = crate::platform::TestPlatform::new(executor);
        let handle = crate::Application::with_platform(platform).run_embedded(|cx| {
            cx.defer(|cx| cx.set_global(Launched));
        });
        handle.read(|cx| assert!(cx.has_global::<Launched>()));
    }

    #[gpui::test]
    fn display_change_flushes_effects(cx: &mut TestAppContext) {
        let flushed = Rc::new(Cell::new(false));
        let _subscription = cx.read(|cx| {
            let flushed = flushed.clone();
            cx.observe_displays(move |_, cx| {
                let flushed = flushed.clone();
                cx.defer(move |_| flushed.set(true));
            })
        });
        cx.platform()
            .simulate_display_added(crate::DisplayId::new(2), None);
        assert!(flushed.get());
    }

    #[gpui::test]
    fn scoped_access_batches_effects_and_allows_nested_reads(cx: &mut TestAppContext) {
        use crate::AppContext as _;

        struct Count(usize);
        impl crate::Global for Count {}

        let flushed = Rc::new(Cell::new(false));
        let mut app = cx.to_async();
        app.update_app(|cx| {
            cx.set_global(Count(1));
            let completed = flushed.clone();
            cx.update_app(|cx| cx.defer(move |_| completed.set(true)));
            assert!(!flushed.get());
        });
        assert!(flushed.get());
        cx.read_app(|_| {
            assert_eq!(app.read_global::<Count, _>(|count, _| count.0), 1);
        });
    }

    #[gpui::test]
    fn embedded_updates_flush_effects_and_reject_nested_windows(cx: &mut TestAppContext) {
        let app = cx.application_handle().clone();
        let flushed = Rc::new(Cell::new(false));
        app.update(|cx| {
            let completed = flushed.clone();
            cx.defer(move |_| completed.set(true));
            assert!(!flushed.get());
            assert!(
                app.open_window(Default::default(), |_, _| -> crate::Entity<crate::Empty> {
                    panic!("nested window creation should not run the builder")
                })
                .is_err()
            );
        });
        assert!(flushed.get());
        assert!(cx.windows().is_empty());
    }

    #[test]
    fn last_test_context_drop_runs_cleanup_before_shutdown() {
        let mut cx = TestAppContext::single();
        let last = cx.clone();
        let cleaned = Rc::new(Cell::new(false));
        cx.on_quit({
            let cleaned = cleaned.clone();
            move || cleaned.set(true)
        });
        expect_test_shutdown(&mut cx);
        drop(cx);
        assert!(!cleaned.get());
        drop(last);
        assert!(cleaned.get());
    }

    #[gpui::test]
    fn quit_runs_cleanup_before_flushing_pending_effects(cx: &mut TestAppContext) {
        use crate::AppContext as _;

        let released = Rc::new(Cell::new(false));
        let entity = cx.new(|cx| {
            let released = released.clone();
            cx.on_release(move |_, _| released.set(true)).detach();
        });
        drop(entity);

        cx.on_quit({
            let released = released.clone();
            move || assert!(!released.get())
        });
        cx.quit();
        assert!(released.get());
    }

    #[gpui::test]
    fn explicit_quit_does_not_drain_other_apps_again(cx: &mut TestAppContext) {
        let mut other = cx.new_app();
        let clone = other.clone();
        other.on_quit(move || clone.quit());
        expect_test_shutdown(&mut other);
        other.quit();

        let ran = Rc::new(Cell::new(false));
        let flag = ran.clone();
        cx.foreground_executor()
            .spawn(async move { flag.set(true) })
            .detach();
        other.quit();
        drop(other);
        assert!(!ran.get());
        cx.run_until_parked();
        assert!(ran.get());
    }

    #[gpui::test]
    fn explicit_quit_during_access_defers_pending_cleanup(cx: &mut TestAppContext) {
        let cleaned = Rc::new(Cell::new(false));
        cx.on_quit({
            let cleaned = cleaned.clone();
            move || cleaned.set(true)
        });
        expect_test_shutdown(cx);

        cx.update(|_| {
            cx.quit();
            assert!(!cleaned.get());
        });
        assert!(!cleaned.get());

        let late_cleanup = Rc::new(Cell::new(false));
        cx.on_quit({
            let late_cleanup = late_cleanup.clone();
            move || late_cleanup.set(true)
        });
        assert!(late_cleanup.get());
        assert!(!cleaned.get());

        cx.run_until_parked();
        assert!(cleaned.get());
    }

    #[test]
    fn last_owner_drop_during_access_quits_on_the_next_scheduler_turn() {
        for during_update in [true, false] {
            let mut cx = TestAppContext::single();
            let handle = cx.application_handle().clone();
            let weak = handle.to_async();
            let executor = cx.executor();
            let cleaned = Rc::new(Cell::new(false));
            let flag = cleaned.clone();
            cx.on_quit(move || flag.set(true));
            expect_test_shutdown(&mut cx);
            if during_update {
                handle.update(|_| {
                    drop(cx);
                    assert!(!cleaned.get());
                });
            } else {
                handle.read(|_| {
                    handle.read(|_| drop(cx));
                    assert!(!cleaned.get());
                });
            }
            drop(handle);
            assert!(!cleaned.get());
            assert!(weak.try_read(|_| ()).is_ok());
            executor.run_until_parked();
            assert!(cleaned.get());
            assert!(matches!(
                weak.try_read(|_| ()),
                Err(crate::AppAccessError::Released)
            ));
        }
    }

    #[test]
    fn last_visual_context_keeps_the_app_alive_after_the_parent_drops() {
        let mut cx = TestAppContext::single();
        let window = cx.add_window(|_, _| Empty);
        let visual = VisualTestContext::from_window(window.into(), &cx);
        visual.run_until_parked();
        let last_visual = visual.clone();
        let completed = Rc::new(Cell::new(false));
        cx.read(|cx| {
            let completed = completed.clone();
            cx.on_app_quit(move |_| {
                let completed = completed.clone();
                async move { completed.set(true) }
            })
            .detach();
        });
        drop(cx);
        assert!(!completed.get());
        drop(visual);
        assert!(!completed.get());
        assert!(window.entity(&last_visual).is_ok());
        drop(last_visual);
        assert!(completed.get());
    }

    #[gpui::test]
    fn test_context_shares_the_application_text_system(cx: &mut TestAppContext) {
        cx.read(|app| assert!(std::sync::Arc::ptr_eq(cx.text_system(), app.text_system())));
    }

    #[gpui::test]
    fn quitting_during_an_update_runs_shutdown_afterwards(cx: &mut TestAppContext) {
        let completed = Rc::new(Cell::new(false));
        cx.update(|app| {
            let completed = completed.clone();
            app.on_app_quit(move |_cx| {
                let completed = completed.clone();
                #[cfg(not(target_family = "wasm"))]
                let app = _cx.to_async();
                async move {
                    #[cfg(not(target_family = "wasm"))]
                    {
                        assert!(matches!(
                            app.try_read(|_| unreachable!()),
                            Err(crate::AppAccessError::Quitting)
                        ));
                        assert!(matches!(
                            app.try_update(|_| unreachable!()),
                            Err(crate::AppAccessError::Quitting)
                        ));
                    }
                    completed.set(true);
                }
            })
            .detach();
            app.quit();
        });
        cx.run_until_parked();
        assert!(completed.get());
    }

    #[gpui::test]
    fn borrowed_app_runs_shutdown(cx: &mut App) {
        expect_shutdown(cx, || {});
    }

    #[gpui::property_test(config = proptest::test_runner::Config { cases: 1, ..Default::default() })]
    fn property_test_runs_shutdown(cx: &mut TestAppContext) {
        expect_test_shutdown(cx);
    }

    #[gpui::test]
    async fn test_open_with_system_and_register_url_scheme(cx: &mut TestAppContext) {
        let path = PathBuf::from("/tmp/gpui-test-platform");
        cx.update(|cx| cx.open_with_system(&path));
        assert_eq!(cx.platform().opened_path(), Some(path));

        cx.update(|cx| cx.register_url_scheme("gpui-test-platform"))
            .await
            .expect("register_url_scheme should be a no-op in tests");
    }

    #[gpui::test]
    fn test_mobile_lifecycle_subscriptions(cx: &mut TestAppContext) {
        use crate::AppLifecyclePhase;

        let phases = Rc::new(RefCell::new(Vec::new()));
        let subscription = cx.update(|cx| {
            cx.on_app_lifecycle({
                let phases = phases.clone();
                move |phase, cx| {
                    phases.borrow_mut().push(phase);
                    cx.defer(|cx| {
                        cx.set_global(LifecycleObserved);
                    });
                }
            })
        });
        struct LifecycleObserved;
        impl crate::Global for LifecycleObserved {}

        let mut callback = cx
            .platform()
            .app_lifecycle_callback
            .borrow_mut()
            .take()
            .expect("App registers the native lifecycle callback");
        for phase in [
            AppLifecyclePhase::Foreground,
            AppLifecyclePhase::Active,
            AppLifecyclePhase::Inactive,
            AppLifecyclePhase::Background,
            AppLifecyclePhase::Disconnected,
        ] {
            callback(phase);
        }
        assert_eq!(phases.borrow().len(), 5);
        assert_eq!(
            phases.borrow().last(),
            Some(&AppLifecyclePhase::Disconnected)
        );
        cx.read(|cx| assert!(cx.has_global::<LifecycleObserved>()));
        drop(subscription);
        callback(AppLifecyclePhase::Foreground);
        assert_eq!(phases.borrow().len(), 5);
    }

    #[gpui::test]
    fn test_memory_warning_subscriptions(cx: &mut TestAppContext) {
        let warnings = Rc::new(std::cell::Cell::new(0));
        let subscription = cx.update(|cx| {
            cx.on_memory_warning({
                let warnings = warnings.clone();
                move |_| warnings.set(warnings.get() + 1)
            })
        });
        let mut callback = cx
            .platform()
            .memory_warning_callback
            .borrow_mut()
            .take()
            .expect("App registers the native memory warning callback");
        callback();
        callback();
        assert_eq!(warnings.get(), 2);
        drop(subscription);
        callback();
        assert_eq!(warnings.get(), 2);
    }

    #[gpui::test]
    async fn test_system_notifications_require_identity_and_replace_matching_tags(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            cx.show_system_notification(SystemNotification {
                tag: "thread-1".into(),
                title: "Task started".into(),
                body: "Running tests".into(),
                actions: Vec::new(),
            });
        });
        assert!(cx.platform().shown_system_notifications().is_empty());
        assert!(cx.platform().delivered_system_notifications().is_empty());

        cx.update(|cx| {
            cx.set_app_identity("com.example.tasks", "Tasks");
            cx.show_system_notification(SystemNotification {
                tag: "thread-1".into(),
                title: "Task started".into(),
                body: "Running tests".into(),
                actions: Vec::new(),
            });
            cx.show_system_notification(SystemNotification {
                tag: "thread-1".into(),
                title: "Task finished".into(),
                body: "All tests passed".into(),
                actions: vec![SystemNotificationAction {
                    id: "open".into(),
                    label: "Open".into(),
                }],
            });
        });

        assert_eq!(
            cx.platform().app_identity(),
            Some(("com.example.tasks".into(), "Tasks".into()))
        );
        assert_eq!(cx.platform().shown_system_notifications().len(), 2);
        assert_eq!(
            cx.platform().delivered_system_notifications(),
            [SystemNotification {
                tag: "thread-1".into(),
                title: "Task finished".into(),
                body: "All tests passed".into(),
                actions: vec![SystemNotificationAction {
                    id: "open".into(),
                    label: "Open".into(),
                }],
            }]
        );

        cx.update(|cx| cx.dismiss_system_notification("thread-1").detach());
        assert!(cx.platform().delivered_system_notifications().is_empty());
        assert_eq!(cx.platform().dismissed_system_notifications(), ["thread-1"]);
    }

    #[gpui::test]
    async fn test_system_notification_body_and_action_responses(cx: &mut TestAppContext) {
        let responses = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            cx.on_system_notification_response({
                let responses = responses.clone();
                move |response, _cx| responses.borrow_mut().push(response)
            });
        });

        cx.platform()
            .simulate_system_notification_response(SystemNotificationResponse {
                tag: "thread-1".into(),
                action_id: None,
            });
        cx.platform()
            .simulate_system_notification_response(SystemNotificationResponse {
                tag: "thread-1".into(),
                action_id: Some("default".into()),
            });

        assert_eq!(
            responses.borrow().as_slice(),
            &[
                SystemNotificationResponse {
                    tag: "thread-1".into(),
                    action_id: None,
                },
                SystemNotificationResponse {
                    tag: "thread-1".into(),
                    action_id: Some("default".into()),
                },
            ]
        );
    }

    #[gpui::test]
    async fn test_system_notification_response_handler_can_be_replaced(cx: &mut TestAppContext) {
        let first_responses = Rc::new(RefCell::new(Vec::new()));
        let second_responses = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            cx.on_system_notification_response({
                let first_responses = first_responses.clone();
                move |response, _cx| first_responses.borrow_mut().push(response)
            });
            cx.on_system_notification_response({
                let second_responses = second_responses.clone();
                move |response, _cx| second_responses.borrow_mut().push(response)
            });
        });

        let response = SystemNotificationResponse {
            tag: "thread-1".into(),
            action_id: None,
        };
        cx.platform()
            .simulate_system_notification_response(response.clone());

        assert!(first_responses.borrow().is_empty());
        assert_eq!(second_responses.borrow().as_slice(), &[response]);
    }

    #[gpui::test]
    async fn test_system_notification_response_handler_can_reenter_app(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_app_identity("com.example.tasks", "Tasks");
            cx.show_system_notification(SystemNotification {
                tag: "thread-1".into(),
                title: "Task finished".into(),
                body: "All tests passed".into(),
                actions: Vec::new(),
            });
            cx.on_system_notification_response(|response, cx| {
                cx.defer(move |cx| cx.dismiss_system_notification(&response.tag).detach());
            });
        });

        cx.platform()
            .simulate_system_notification_response(SystemNotificationResponse {
                tag: "thread-1".into(),
                action_id: None,
            });

        assert!(cx.platform().delivered_system_notifications().is_empty());
        assert_eq!(cx.platform().dismissed_system_notifications(), ["thread-1"]);
    }

    #[gpui::test]
    async fn test_simulate_path_prompt_response(cx: &mut TestAppContext) {
        assert!(!cx.platform().did_prompt_for_paths());

        let receiver = cx.update(|cx| {
            cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: true,
                prompt: None,
            })
        });
        assert!(cx.platform().did_prompt_for_paths());

        let selected = vec![PathBuf::from("/a"), PathBuf::from("/b")];
        cx.platform().simulate_path_prompt_response({
            let selected = selected.clone();
            move |options| {
                assert!(options.multiple);
                Some(selected)
            }
        });
        assert!(!cx.platform().did_prompt_for_paths());

        let response = receiver.await.unwrap().unwrap();
        assert_eq!(response, Some(selected));
    }

    #[gpui::test]
    async fn test_simulate_path_prompt_cancellation(cx: &mut TestAppContext) {
        let receiver = cx.update(|cx| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: None,
            })
        });

        cx.platform().simulate_path_prompt_response(|_options| None);

        let response = receiver.await.unwrap().unwrap();
        assert_eq!(response, None);
    }
}
