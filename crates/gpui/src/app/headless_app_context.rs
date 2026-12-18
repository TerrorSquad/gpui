//! Cross-platform headless app context for tests that need real text shaping.
//!
//! This replaces the macOS-only `HeadlessMetalAppContext` with a platform-neutral
//! implementation backed by `TestPlatform`. Tests supply a real `PlatformTextSystem`
//! (e.g. `DirectWriteTextSystem` on Windows, `AppleTextSystem` on macOS) to get
//! accurate glyph measurements while keeping everything else deterministic.
//!
//! Optionally, a renderer factory can be provided to enable real GPU rendering
//! and screenshot capture via [`HeadlessAppContext::capture_screenshot`].

use crate::{
    AnyView, AnyWindowHandle, App, AppContext, AssetSource, BackgroundExecutor, Bounds, Entity,
    ForegroundExecutor, Pixels, PlatformHeadlessRenderer, PlatformTextSystem, Render, Size,
    TestBackgroundExecutorExt as _, TestDispatcher, TextSystem, Window, WindowHandle,
    WindowOptions,
    app::test_context::{StandaloneApp, TestRuntime, test_window_options},
    platform::TestPlatform,
};
use anyhow::Result;
use std::{sync::Arc, time::Duration};

/// A cross-platform headless app context for tests that need real text shaping.
///
/// Unlike the old `HeadlessMetalAppContext`, this works on any platform. It uses
/// `TestPlatform` for deterministic scheduling and accepts a pluggable
/// `PlatformTextSystem` so tests get real glyph measurements.
///
/// # Usage
///
/// ```ignore
/// let text_system = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("fallback"));
/// let mut cx = HeadlessAppContext::with_platform(
///     text_system,
///     Arc::new(Assets),
///     || gpui_platform::current_headless_renderer(),
/// );
/// ```
pub struct HeadlessAppContext {
    runtime: StandaloneApp<TestPlatform>,
    /// The background executor for running async tasks.
    pub background_executor: BackgroundExecutor,
    /// The foreground executor for running tasks on the main thread.
    pub foreground_executor: ForegroundExecutor,
}

impl HeadlessAppContext {
    /// Creates a new headless app context with the given text system.
    pub fn new(platform_text_system: Arc<dyn PlatformTextSystem>) -> Self {
        Self::with_platform(platform_text_system, Arc::new(()), || Ok(None))
    }

    /// Creates a new headless app context with a custom text system and asset source.
    pub fn with_asset_source(
        platform_text_system: Arc<dyn PlatformTextSystem>,
        asset_source: Arc<dyn AssetSource>,
    ) -> Self {
        Self::with_platform(platform_text_system, asset_source, || Ok(None))
    }

    /// Creates a new headless app context with the given text system, asset source,
    /// and an optional renderer factory for screenshot support.
    pub fn with_platform(
        platform_text_system: Arc<dyn PlatformTextSystem>,
        asset_source: Arc<dyn AssetSource>,
        renderer_factory: impl Fn() -> Result<Option<Box<dyn PlatformHeadlessRenderer>>> + 'static,
    ) -> Self {
        let seed = std::env::var("SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);

        let dispatcher = TestDispatcher::new(seed);
        let runtime = TestRuntime::simulated(&dispatcher, asset_source, |executor| {
            TestPlatform::with_platform(
                executor,
                platform_text_system,
                Some(Box::new(renderer_factory)),
            )
        });

        Self {
            background_executor: runtime.app.background_executor().clone(),
            foreground_executor: runtime.app.foreground_executor().clone(),
            runtime: StandaloneApp(runtime),
        }
    }

    /// Opens a window for headless rendering.
    pub fn open_window<V: Render + 'static>(
        &mut self,
        size: Size<Pixels>,
        build_root: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
    ) -> Result<WindowHandle<V>> {
        use crate::{point, px};

        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size,
        };

        self.runtime.app.open_window(
            WindowOptions {
                focus: false,
                show: false,
                ..test_window_options(bounds)
            },
            build_root,
        )
    }

    /// Drain ready tasks and deliver one display tick without advancing time.
    pub fn run_until_parked(&self) {
        self.runtime.platform.run_until_parked();
    }

    /// Simulates the window moving to a display with a different scale factor.
    pub fn simulate_window_scale_factor_change(
        &mut self,
        window: AnyWindowHandle,
        scale_factor: f32,
    ) {
        self.runtime
            .platform
            .window(window)
            .expect("window not found")
            .simulate_scale_factor_change(scale_factor);
    }

    /// Advances the simulated clock.
    pub fn advance_clock(&self, duration: Duration) {
        self.runtime
            .app
            .background_executor()
            .advance_clock(duration);
    }

    /// Enables parking mode, allowing blocking on real I/O (e.g., async asset loading).
    pub fn allow_parking(&self) {
        self.runtime.app.background_executor().allow_parking();
    }

    /// Disables parking mode, returning to deterministic test execution.
    pub fn forbid_parking(&self) {
        self.runtime.app.background_executor().forbid_parking();
    }

    /// Updates app state.
    pub fn update<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        self.runtime.app.update(f)
    }

    /// Updates a window. Call [`Self::run_until_parked`] to deliver a scheduled frame.
    pub fn update_window<R>(
        &mut self,
        window: AnyWindowHandle,
        f: impl FnOnce(AnyView, &mut Window, &mut App) -> R,
    ) -> Result<R> {
        AppContext::update_window(self, window, f)
    }

    /// Captures a screenshot from a window.
    ///
    /// Requires that the context was created with a renderer factory that
    /// returns `Some` via [`HeadlessAppContext::with_platform`].
    pub fn capture_screenshot(&mut self, window: AnyWindowHandle) -> Result<crate::BgraImage> {
        if let Some(window) = self.runtime.platform.window(window) {
            window.simulate_scheduled_frame();
        }
        self.update_window(window, |_, window, _| window.render_to_image())?
    }

    /// Returns the text system.
    pub fn text_system(&self) -> &Arc<TextSystem> {
        self.runtime.app.text_system()
    }

    /// Returns the background executor.
    pub fn background_executor(&self) -> &BackgroundExecutor {
        &self.background_executor
    }

    /// Returns the foreground executor.
    pub fn foreground_executor(&self) -> &ForegroundExecutor {
        &self.foreground_executor
    }
}

impl AppContext for HeadlessAppContext {
    fn read_app<R>(&self, read: impl FnOnce(&App) -> R) -> R {
        self.runtime.app.read(read)
    }

    fn update_app<R>(&mut self, update: impl FnOnce(&mut App) -> R) -> R {
        self.runtime.app.update(update)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Empty, NoopTextSystem, Platform as _, px, size};
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn headless_uses_supplied_resources_and_pumps_explicitly() {
        let assets: Arc<dyn AssetSource> = Arc::new(());
        let text: Arc<dyn PlatformTextSystem> = Arc::new(NoopTextSystem);
        let renderer_requests = Rc::new(Cell::new(0));
        let mut cx = HeadlessAppContext::with_platform(text.clone(), assets.clone(), {
            let renderer_requests = renderer_requests.clone();
            move || {
                renderer_requests.set(renderer_requests.get() + 1);
                Ok(None)
            }
        });

        assert!(Arc::ptr_eq(&text, &cx.runtime.platform.text_system()));
        cx.read_app(|app| {
            assert!(Arc::ptr_eq(&assets, app.asset_source()));
            assert!(Arc::ptr_eq(cx.text_system(), app.text_system()));
        });
        assert_eq!(renderer_requests.get(), 0);
        cx.open_window(size(px(100.), px(100.)), |_, app| app.new(|_| Empty))
            .unwrap();
        assert_eq!(renderer_requests.get(), 1);

        let polled = Rc::new(Cell::new(false));
        let quit = Rc::new(Cell::new(false));
        cx.update(|app| {
            let polled = polled.clone();
            app.foreground_executor()
                .spawn(async move { polled.set(true) })
                .detach();
            let quit = quit.clone();
            app.on_app_quit(move |_| {
                let quit = quit.clone();
                async move { quit.set(true) }
            })
            .detach();
        });
        assert!(!polled.get());
        cx.run_until_parked();
        assert!(polled.get());
        assert!(!quit.get());
        drop(cx);
        assert!(quit.get());
    }
}
