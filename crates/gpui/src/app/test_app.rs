//! A clean testing API for GPUI applications.
//!
//! `TestApp` provides a simpler alternative to `TestAppContext` with:
//! - Automatic effect flushing after updates
//! - Clean window creation and inspection
//! - Input simulation helpers
//!
//! # Example
//! ```ignore
//! #[test]
//! fn test_my_view() {
//!     let mut app = TestApp::new();
//!
//!     let mut window = app.open_window(|window, cx| {
//!         MyView::new(window, cx)
//!     });
//!
//!     window.update(|view, window, cx| {
//!         view.do_something(cx);
//!     });
//!
//!     // Check rendered state
//!     assert_eq!(window.title(), Some("Expected Title"));
//! }
//! ```

use crate::{
    AnyWindowHandle, App, AppContext, AsyncApp, BackgroundExecutor, Bounds, ClipboardItem, Context,
    Entity, ForegroundExecutor, Global, GlobalContext, InputEvent, Keystroke, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Platform, PlatformTextSystem, Point,
    Render, Size, Task, TestBackgroundExecutorExt as _, TestDispatcher, TextSystem, Window,
    WindowHandle, WindowOptions,
    app::test_context::{StandaloneApp, TestRuntime, test_window_options},
    platform::TestPlatform,
};
use std::{future::Future, rc::Rc, sync::Arc, time::Duration};

/// A standalone test application that drives its own event loop.
///
/// Unlike [`crate::TestAppContext`], `TestApp` drains ready tasks and delivers
/// a display tick after each update, including updates through [`AppContext`].
pub struct TestApp {
    runtime: Rc<StandaloneApp<TestPlatform>>,
}

impl AppContext for TestApp {
    fn read_app<R>(&self, read: impl FnOnce(&App) -> R) -> R {
        self.read(read)
    }

    fn update_app<R>(&mut self, update: impl FnOnce(&mut App) -> R) -> R {
        self.update(update)
    }
}

impl TestApp {
    /// Create a new test application.
    pub fn new() -> Self {
        Self::with_seed(0)
    }

    /// Create a new test application with a specific random seed.
    pub fn with_seed(seed: u64) -> Self {
        Self::build(seed, Arc::new(()), TestPlatform::new)
    }

    /// Create a new test application with a custom text system for real font shaping.
    pub fn with_text_system(text_system: Arc<dyn PlatformTextSystem>) -> Self {
        Self::with_text_system_and_assets(text_system, Arc::new(()))
    }

    /// Create a new test application with a custom text system and asset source.
    pub fn with_text_system_and_assets(
        text_system: Arc<dyn PlatformTextSystem>,
        asset_source: Arc<dyn crate::AssetSource>,
    ) -> Self {
        Self::build(0, asset_source, |executor| {
            TestPlatform::with_text_system(executor, text_system)
        })
    }

    fn build(
        seed: u64,
        asset_source: Arc<dyn crate::AssetSource>,
        build_platform: impl FnOnce(ForegroundExecutor) -> Rc<TestPlatform>,
    ) -> Self {
        let runtime =
            TestRuntime::simulated(&TestDispatcher::new(seed), asset_source, build_platform);
        Self {
            runtime: Rc::new(StandaloneApp(runtime)),
        }
    }

    /// Run a closure with mutable access to the App context.
    /// Automatically runs until parked after the closure completes.
    pub fn update<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        let result = self.runtime.app.update(f);
        self.run_until_parked();
        result
    }

    /// Run a closure with read-only access to the App context.
    pub fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        self.runtime.app.read(f)
    }

    /// Create a new entity in the app.
    pub fn new_entity<T: 'static>(
        &mut self,
        build: impl FnOnce(&mut Context<T>) -> T,
    ) -> Entity<T> {
        AppContext::new(self, build)
    }

    /// Update an entity.
    pub fn update_entity<T: 'static, R>(
        &mut self,
        entity: &Entity<T>,
        f: impl FnOnce(&mut T, &mut Context<T>) -> R,
    ) -> R {
        entity.update(self, f)
    }

    /// Read an entity.
    pub fn read_entity<T: 'static, R>(
        &self,
        entity: &Entity<T>,
        f: impl FnOnce(&T, &App) -> R,
    ) -> R {
        entity.read_with(self, f)
    }

    /// Open a test window with the given root view, using maximized bounds.
    pub fn open_window<V: Render + 'static>(
        &mut self,
        build_view: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> TestAppWindow<V> {
        let bounds = self.read(|cx| Bounds::maximized(None, cx));
        self.open_window_with_options(test_window_options(bounds), build_view)
    }

    /// Open a test window with specific options.
    pub fn open_window_with_options<V: Render + 'static>(
        &mut self,
        options: WindowOptions,
        build_view: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> TestAppWindow<V> {
        let handle = self
            .runtime
            .app
            .open_window(options, |window, cx| cx.new(|cx| build_view(window, cx)))
            .unwrap();
        self.run_until_parked();

        TestAppWindow {
            handle,
            runtime: self.runtime.clone(),
        }
    }

    /// Drain ready tasks and deliver one display tick without advancing time.
    pub fn run_until_parked(&self) {
        self.runtime.platform.run_until_parked();
    }

    /// Advance the simulated clock by the given duration.
    pub fn advance_clock(&self, duration: Duration) {
        self.background_executor().advance_clock(duration);
    }

    /// Spawn a future on the foreground executor.
    pub fn spawn<Fut, R>(&self, f: impl FnOnce(AsyncApp) -> Fut) -> Task<R>
    where
        Fut: Future<Output = R> + 'static,
        R: 'static,
    {
        self.foreground_executor().spawn(f(self.to_async()))
    }

    /// Spawn a future on the background executor.
    pub fn background_spawn<R>(&self, future: impl Future<Output = R> + Send + 'static) -> Task<R>
    where
        R: Send + 'static,
    {
        self.background_executor().spawn(future)
    }

    /// Get an async handle to the app.
    pub fn to_async(&self) -> AsyncApp {
        self.runtime.app.to_async()
    }

    /// Get the background executor.
    pub fn background_executor(&self) -> &BackgroundExecutor {
        self.runtime.app.background_executor()
    }

    /// Get the foreground executor.
    pub fn foreground_executor(&self) -> &ForegroundExecutor {
        self.runtime.app.foreground_executor()
    }

    /// Get the text system.
    pub fn text_system(&self) -> &Arc<TextSystem> {
        self.runtime.app.text_system()
    }

    /// Check if a global of the given type exists.
    pub fn has_global<G: Global>(&self) -> bool {
        self.read(|cx| cx.has_global::<G>())
    }

    /// Set a global value.
    pub fn set_global<G: Global>(&mut self, global: G) {
        self.update(|cx| cx.set_global(global));
    }

    /// Read a global value.
    pub fn read_global<G: Global, R>(&self, f: impl FnOnce(&G, &App) -> R) -> R {
        AppContext::read_global(self, f)
    }

    /// Update a global value.
    pub fn update_global<G: Global, R>(&mut self, f: impl FnOnce(&mut G, &mut App) -> R) -> R {
        self.update(|cx| cx.update_global(f))
    }

    // Platform simulation methods

    /// Write text to the simulated clipboard.
    pub fn write_to_clipboard(&self, item: ClipboardItem) {
        self.runtime.platform.write_to_clipboard(item);
    }

    /// Read from the simulated clipboard.
    pub fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.runtime.platform.read_from_clipboard()
    }

    /// Returns the last URL opened via `cx.open_url()`.
    pub fn opened_url(&self) -> Option<String> {
        self.runtime.platform.opened_url()
    }

    /// Get the path that was opened via `cx.open_with_system()`.
    pub fn opened_path(&self) -> Option<std::path::PathBuf> {
        self.runtime.platform.opened_path()
    }

    /// Check if a file path prompt is pending.
    pub fn did_prompt_for_new_path(&self) -> bool {
        self.runtime.platform.did_prompt_for_new_path()
    }

    /// Simulate answering a path selection dialog.
    pub fn simulate_new_path_selection(
        &self,
        select: impl FnOnce(&std::path::Path) -> Option<std::path::PathBuf>,
    ) {
        self.runtime.platform.simulate_new_path_selection(select);
    }

    /// Check if a prompt dialog is pending.
    pub fn has_pending_prompt(&self) -> bool {
        self.runtime.platform.has_pending_prompt()
    }

    /// Simulate answering a prompt dialog.
    pub fn simulate_prompt_answer(&self, button: &str) {
        self.runtime.platform.simulate_prompt_answer(button);
    }

    /// Get all open windows.
    pub fn windows(&self) -> Vec<AnyWindowHandle> {
        self.read(|cx| cx.windows())
    }
}

impl Default for TestApp {
    fn default() -> Self {
        Self::new()
    }
}

/// A test window with inspection and simulation capabilities.
pub struct TestAppWindow<V> {
    handle: WindowHandle<V>,
    runtime: Rc<StandaloneApp<TestPlatform>>,
}

impl<V: 'static + Render> TestAppWindow<V> {
    /// Get the window handle.
    pub fn handle(&self) -> WindowHandle<V> {
        self.handle
    }

    /// Get the root view entity.
    pub fn root(&self) -> Entity<V> {
        self.handle
            .entity(&self.runtime.app)
            .expect("window or root view not found")
    }

    /// Update the root view.
    pub fn update<R>(&mut self, f: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R) -> R {
        let result = self
            .runtime
            .app
            .update(|cx| self.handle.update(cx, f))
            .expect("window not found");
        self.runtime.platform.run_until_parked();
        result
    }

    /// Read the root view.
    pub fn read<R>(&self, f: impl FnOnce(&V, &App) -> R) -> R {
        self.handle
            .read_with(&self.runtime.app, f)
            .expect("window or root view not found")
    }

    /// Get the window title.
    pub fn title(&self) -> Option<String> {
        self.runtime.platform.window(self.handle.into())?.title()
    }

    /// Simulate a keystroke.
    pub fn simulate_keystroke(&mut self, keystroke: &str) {
        let os = self.runtime.app.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(keystroke, os).unwrap();
        self.runtime
            .app
            .update(|app| {
                app.update_window(self.handle.into(), |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                })
            })
            .unwrap();
        self.runtime.platform.run_until_parked();
    }

    /// Simulate multiple keystrokes (space-separated).
    pub fn simulate_keystrokes(&mut self, keystrokes: &str) {
        for keystroke in keystrokes.split(' ') {
            self.simulate_keystroke(keystroke);
        }
    }

    /// Simulate typing text.
    pub fn simulate_input(&mut self, input: &str) {
        for char in input.chars() {
            self.simulate_keystroke(&char.to_string());
        }
    }

    /// Simulate a mouse move.
    pub fn simulate_mouse_move(&mut self, position: Point<Pixels>) {
        self.simulate_event(MouseMoveEvent {
            position,
            modifiers: Default::default(),
            pressed_button: None,
        });
    }

    /// Simulate a mouse down event.
    pub fn simulate_mouse_down(&mut self, position: Point<Pixels>, button: MouseButton) {
        self.simulate_event(MouseDownEvent {
            position,
            button,
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        });
    }

    /// Simulate a mouse up event.
    pub fn simulate_mouse_up(&mut self, position: Point<Pixels>, button: MouseButton) {
        self.simulate_event(MouseUpEvent {
            position,
            button,
            modifiers: Default::default(),
            click_count: 1,
        });
    }

    /// Simulate a click at the given position.
    pub fn simulate_click(&mut self, position: Point<Pixels>, button: MouseButton) {
        self.simulate_mouse_down(position, button);
        self.simulate_mouse_up(position, button);
    }

    /// Simulate a precise pointer scroll, as from a trackpad.
    pub fn simulate_scroll(&mut self, position: Point<Pixels>, delta: Point<Pixels>) {
        self.simulate_event(crate::ScrollEvent {
            position,
            delta: crate::ScrollDelta::Pixels(delta),
            modifiers: Default::default(),
            touch_phase: crate::TouchPhase::Moved,
            source: crate::ScrollSource::Pointer,
        });
    }

    /// Deliver a pending frame before platform input so hit testing uses the
    /// latest layout. Drain ready work and a display tick after dispatch.
    pub fn simulate_event<E: InputEvent>(&mut self, event: E) {
        self.runtime
            .platform
            .simulate_event(self.handle.into(), event.to_platform_input());
    }

    /// Simulate resizing the window.
    pub fn simulate_resize(&mut self, size: Size<Pixels>) {
        if let Some(mut window) = self.runtime.platform.window(self.handle.into()) {
            window.simulate_resize(size);
        }
        self.runtime.platform.run_until_parked();
    }

    /// Simulate the window moving to a display with a different scale factor.
    pub fn simulate_scale_factor_change(&mut self, scale_factor: f32) {
        if let Some(mut window) = self.runtime.platform.window(self.handle.into()) {
            window.simulate_scale_factor_change(scale_factor);
        }
        self.runtime.platform.run_until_parked();
    }

    /// Force a redraw of the window.
    pub fn draw(&mut self) {
        self.runtime
            .platform
            .window(self.handle.into())
            .expect("window not found")
            .simulate_frame_request(crate::RequestFrameOptions {
                force_render: true,
                require_presentation: true,
                ..Default::default()
            });
    }
}

impl<V> Clone for TestAppWindow<V> {
    fn clone(&self) -> Self {
        Self {
            handle: self.handle,
            runtime: self.runtime.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FocusHandle, Focusable, div, prelude::*};
    use std::cell::Cell;

    struct Counter {
        count: usize,
        focus_handle: FocusHandle,
    }

    impl Counter {
        fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
            let focus_handle = cx.focus_handle();
            Self {
                count: 0,
                focus_handle,
            }
        }

        fn increment(&mut self, _cx: &mut Context<Self>) {
            self.count += 1;
        }
    }

    impl Focusable for Counter {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus_handle.clone()
        }
    }

    impl Render for Counter {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().child(format!("Count: {}", self.count))
        }
    }

    #[test]
    fn test_basic_usage() {
        let mut app = TestApp::new();

        let mut window = app.open_window(Counter::new);

        window.update(|counter, _window, cx| {
            counter.increment(cx);
        });

        window.read(|counter, _| {
            assert_eq!(counter.count, 1);
        });
    }

    #[test]
    fn app_and_window_updates_drain_ready_work() {
        let polled = Rc::new(Cell::new(0));
        let mut app = TestApp::new();
        app.update(|cx| {
            let polled = polled.clone();
            cx.foreground_executor()
                .spawn(async move { polled.set(1) })
                .detach();
        });
        assert_eq!(polled.get(), 1);

        let entity = app.new_entity(|_| ());
        entity.update(&mut app, |_, cx| {
            let polled = polled.clone();
            cx.foreground_executor()
                .spawn(async move { polled.set(2) })
                .detach();
        });
        assert_eq!(polled.get(), 2);

        let mut window = app.open_window(|_, _| crate::Empty);
        window.update(|_, _, cx| {
            let polled = polled.clone();
            cx.foreground_executor()
                .spawn(async move { polled.set(3) })
                .detach();
        });
        assert_eq!(polled.get(), 3);
    }

    #[test]
    fn closing_a_window_unregisters_it_while_its_state_is_still_inspectable() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| crate::EmptyView);
        let handle = window.handle().into();
        let platform = app.runtime.platform.clone();
        let inspection = platform.window(handle).unwrap();
        window.update(|_, window, _| window.activate_window());
        assert_eq!(platform.active_window(), Some(handle));

        window.update(|_, window, _| window.remove_window());
        assert!(platform.window(handle).is_none());
        assert_eq!(platform.active_window(), None);
        drop(inspection);
    }

    #[test]
    fn test_simulate_resize() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| crate::EmptyView);
        let size = crate::size(crate::px(640.), crate::px(480.));

        window.simulate_resize(size);
        window.update(|_, window, _| assert_eq!(window.viewport_size(), size));
    }

    #[test]
    fn simulated_input_hits_the_pending_frame() {
        struct Button {
            visible: bool,
            pressed: bool,
        }

        impl Render for Button {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().size_full().when(self.visible, |el| {
                    el.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|button, _, _, _| {
                            button.pressed = true;
                        }),
                    )
                })
            }
        }

        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| Button {
            visible: false,
            pressed: false,
        });
        app.runtime.app.update(|cx| {
            window
                .handle()
                .update(cx, |button, _, cx| {
                    button.visible = true;
                    cx.notify();
                })
                .unwrap();
        });
        window.simulate_mouse_down(
            crate::point(crate::px(10.), crate::px(10.)),
            MouseButton::Left,
        );
        window.read(|button, _| assert!(button.pressed));
    }

    #[test]
    fn simulated_mouse_motion_restores_the_cursor() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| crate::EmptyView);
        app.runtime.platform.hide_cursor_until_mouse_moves();
        assert!(!app.runtime.platform.is_cursor_visible());
        window.simulate_mouse_move(crate::point(crate::px(10.), crate::px(10.)));
        assert!(app.runtime.platform.is_cursor_visible());
    }

    #[test]
    fn test_simulate_scale_factor_change() {
        let mut app = TestApp::new();
        let mut window = app.open_window(|_, _| crate::EmptyView);
        let viewport_size = window.update(|_, window, _| {
            assert_eq!(window.scale_factor(), 2.0);
            window.viewport_size()
        });

        window.simulate_scale_factor_change(1.0);

        window.update(|_, window, _| {
            assert_eq!(window.scale_factor(), 1.0);
            assert_eq!(window.viewport_size(), viewport_size);
        });
    }

    #[test]
    fn test_entity_creation() {
        let mut app = TestApp::new();

        let entity = app.new_entity(|cx| Counter {
            count: 42,
            focus_handle: cx.focus_handle(),
        });

        app.read_entity(&entity, |counter, _| {
            assert_eq!(counter.count, 42);
        });

        app.update_entity(&entity, |counter, _cx| {
            counter.count += 1;
        });

        app.read_entity(&entity, |counter, _| {
            assert_eq!(counter.count, 43);
        });
    }

    #[test]
    fn test_globals() {
        let mut app = TestApp::new();

        struct MyGlobal(String);
        impl Global for MyGlobal {}

        assert!(!app.has_global::<MyGlobal>());

        app.set_global(MyGlobal("hello".into()));

        assert!(app.has_global::<MyGlobal>());

        app.read_global::<MyGlobal, _>(|global, _| {
            assert_eq!(global.0, "hello");
        });

        app.update_global::<MyGlobal, _>(|global, _| {
            global.0 = "world".into();
        });

        app.read_global::<MyGlobal, _>(|global, _| {
            assert_eq!(global.0, "world");
        });
    }
}
