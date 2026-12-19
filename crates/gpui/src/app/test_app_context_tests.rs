use crate::{
    Bounds, Empty, EmptyView, Global, Modifiers, MouseButton, Platform as _, TestAppContext,
    VisualTestContext, Window, div, point, prelude::*, px, size,
};
use std::{cell::Cell, rc::Rc};

struct Counter(usize);

impl Render for Counter {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child(format!("Count: {}", self.0))
    }
}

#[test]
fn test_basic_usage() {
    let mut cx = TestAppContext::single();
    let window = cx.add_window(|_, _| Counter(0));
    cx.run_until_parked();

    window
        .update(&mut cx, |counter, _window, cx| {
            counter.0 += 1;
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();

    window
        .read_with(&cx, |counter, _| assert_eq!(counter.0, 1))
        .unwrap();
}

#[test]
fn raw_window_helpers_keep_their_bounds_and_leave_initial_frames_pending() {
    let mut cx = TestAppContext::single();
    let frames = Rc::new(Cell::new(0));
    let build_window = |window: &mut Window, _: &mut Context<Empty>| {
        let frames = frames.clone();
        window.on_next_frame(move |_, _| frames.set(frames.get() + 1));
        Empty
    };
    let display = cx.read(|app| Bounds::maximized(None, app));
    let sized = Bounds::new(point(px(0.), px(0.)), size(px(640.), px(480.)));
    let maximized_window = cx.add_window(&build_window);
    let sized_window = cx.open_window(sized.size, build_window);
    assert_eq!(frames.get(), 0);
    for (window, bounds) in [(maximized_window, display), (sized_window, sized)] {
        let window = VisualTestContext::from_window(window.into(), &cx);
        let platform_window = window.platform_window();
        assert_eq!(crate::PlatformWindow::bounds(&platform_window), bounds);
    }
    cx.run_until_parked();
    assert_eq!(frames.get(), 2);
}

#[test]
fn app_and_window_updates_leave_ready_work_for_explicit_pumps() {
    let polled = Rc::new(Cell::new(0));
    let mut cx = TestAppContext::single();
    cx.update(|app| {
        let polled = polled.clone();
        app.foreground_executor()
            .spawn(async move { polled.set(1) })
            .detach();
    });
    assert_eq!(polled.get(), 0);
    cx.run_until_parked();
    assert_eq!(polled.get(), 1);

    let entity = cx.new(|_| ());
    entity.update(&mut cx, |_, cx| {
        let polled = polled.clone();
        cx.foreground_executor()
            .spawn(async move { polled.set(2) })
            .detach();
    });
    assert_eq!(polled.get(), 1);
    cx.run_until_parked();
    assert_eq!(polled.get(), 2);

    let window = cx.add_window(|_, _| Empty);
    let mut cx = VisualTestContext::from_window(window.into(), &cx);
    cx.run_until_parked();
    window
        .update(&mut cx, |_, _, cx| {
            let polled = polled.clone();
            cx.foreground_executor()
                .spawn(async move { polled.set(3) })
                .detach();
        })
        .unwrap();
    assert_eq!(polled.get(), 2);
    cx.run_until_parked();
    assert_eq!(polled.get(), 3);
}

#[test]
fn closing_a_window_unregisters_it_while_its_state_is_still_inspectable() {
    let mut cx = TestAppContext::single();
    let window = cx.add_window(|_, _| EmptyView);
    cx.run_until_parked();
    let handle = window.into();
    let inspection = cx.platform().window(handle).unwrap();
    window
        .update(&mut cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.platform().active_window(), Some(handle));

    window
        .update(&mut cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.platform().window(handle).is_none());
    assert_eq!(cx.platform().active_window(), None);
    drop(inspection);
}

#[test]
fn force_frame_redraws_an_idle_window_without_draining_tasks() {
    struct Probe(Rc<Cell<usize>>);
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            div()
        }
    }

    let mut cx = TestAppContext::single();
    let renders = Rc::new(Cell::new(0));
    let handle = cx.add_window(|_, _| Probe(renders.clone()));
    cx.run_until_parked();
    cx.run_until_parked();
    let window = cx.platform().window(handle.into()).unwrap();
    assert!(!window.frame_scheduled());
    let before = renders.get();
    let ran = Rc::new(Cell::new(false));
    let flag = ran.clone();
    cx.spawn(move |_| async move { flag.set(true) }).detach();
    window.force_frame();
    assert_eq!(renders.get(), before + 1);
    assert!(!ran.get());
    cx.run_until_parked();
    assert!(ran.get());
}

#[test]
fn test_simulate_resize() {
    let mut cx = TestAppContext::single().add_empty_window();
    let size = size(px(640.), px(480.));

    cx.simulate_resize(size);
    cx.run_until_parked();
    cx.update(|window, _| assert_eq!(window.viewport_size(), size));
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

    let mut cx = TestAppContext::single();
    let window = cx.add_window(|_, _| Button {
        visible: false,
        pressed: false,
    });
    let mut cx = VisualTestContext::from_window(window.into(), &cx);
    cx.run_until_parked();
    window
        .update(&mut cx, |button, _, cx| {
            button.visible = true;
            cx.notify();
        })
        .unwrap();
    cx.simulate_mouse_down(
        point(px(10.), px(10.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    window
        .read_with(&cx, |button, _| assert!(button.pressed))
        .unwrap();
}

#[test]
#[should_panic(expected = "simulated test window not found")]
fn simulated_click_on_a_closed_window_panics() {
    let mut cx = TestAppContext::single().add_empty_window();
    cx.update(|window, _| window.remove_window());
    cx.simulate_click(point(px(10.), px(10.)), Modifiers::none());
}

#[test]
#[should_panic(expected = "invalid test keystroke \"ctrl-not-a-key\"")]
fn malformed_test_keystroke_identifies_the_invalid_token() {
    let mut cx = TestAppContext::single().add_empty_window();
    cx.simulate_keystrokes("ctrl-not-a-key");
}

#[test]
fn simulated_mouse_motion_restores_the_cursor() {
    let mut cx = TestAppContext::single().add_empty_window();
    cx.platform().hide_cursor_until_mouse_moves();
    assert!(!cx.platform().is_cursor_visible());
    cx.simulate_mouse_move(point(px(10.), px(10.)), None, Modifiers::none());
    assert!(cx.platform().is_cursor_visible());
}

#[test]
fn test_simulate_scale_factor_change() {
    let mut cx = TestAppContext::single().add_empty_window();
    let viewport_size = cx.update(|window, _| {
        assert_eq!(window.scale_factor(), 2.0);
        window.viewport_size()
    });

    cx.simulate_scale_factor_change(1.0);
    cx.run_until_parked();

    cx.update(|window, _| {
        assert_eq!(window.scale_factor(), 1.0);
        assert_eq!(window.viewport_size(), viewport_size);
    });
}

#[test]
fn test_entity_creation() {
    let mut cx = TestAppContext::single();
    let entity = cx.new(|_| Counter(42));

    entity.read_with(&cx, |counter, _| assert_eq!(counter.0, 42));
    entity.update(&mut cx, |counter, _| counter.0 += 1);
    entity.read_with(&cx, |counter, _| assert_eq!(counter.0, 43));
}

#[test]
fn test_globals() {
    let mut cx = TestAppContext::single();

    struct MyGlobal(String);
    impl Global for MyGlobal {}

    assert!(!cx.has_global::<MyGlobal>());
    assert_eq!(
        cx.try_read_global::<MyGlobal, _>(|global, _| global.0.clone()),
        None
    );
    cx.set_global(MyGlobal("hello".into()));

    assert!(cx.has_global::<MyGlobal>());
    cx.read_global::<MyGlobal, _>(|global, _| assert_eq!(global.0, "hello"));

    cx.update_global::<MyGlobal, _>(|global, _| global.0 = "world".into());
    assert_eq!(
        cx.try_read_global::<MyGlobal, _>(|global, _| global.0.clone())
            .as_deref(),
        Some("world")
    );
}
