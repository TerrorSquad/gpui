#![cfg(feature = "test-support")]

use gpui::{AppAccessError, Empty, TestAppContext, WindowContext as _};
use std::{cell::RefCell, rc::Rc};

#[test]
fn text_is_literal_and_key_sequences_ignore_extra_whitespace() {
    let mut cx = TestAppContext::single();
    let mut window = cx.add_empty_window();
    let keys = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.update(|app| {
        let keys = keys.clone();
        app.observe_keystrokes(move |event, _, _| keys.borrow_mut().push(event.keystroke.clone()))
    });

    window.simulate_input("A -é");
    let typed = keys.take();
    assert_eq!(typed.len(), 4);
    for (stroke, character) in typed.iter().zip(["A", " ", "-", "é"]) {
        assert_eq!(stroke.key_char.as_deref(), Some(character));
    }

    window.simulate_keystrokes("  left\t  right ");
    let sequence = keys.take();
    assert_eq!(sequence.len(), 2);
    assert_eq!(sequence[0].key, "left");
    assert_eq!(sequence[1].key, "right");
}

#[test]
fn visual_contexts_share_the_app_without_borrowing_the_parent() {
    let mut cx = TestAppContext::single();
    let (root, mut first) = cx.add_window_view(|_, _| Empty);
    let mut second = cx.add_empty_window();
    let window = first.window_handle().downcast::<Empty>().unwrap();
    let app = cx.application_handle();

    let weak = first.update(|_, cx| {
        let weak = app.to_async();
        assert!(window.entity(cx).is_err());
        assert!(matches!(
            weak.try_read(|_| ()),
            Err(AppAccessError::Borrowed { .. })
        ));
        weak
    });
    second.update(|_, cx| assert_eq!(window.entity(cx).unwrap(), root));
    drop(first);
    drop(second);
    drop(root);
    cx.quit();
    drop(cx);
    assert!(matches!(
        weak.try_read(|_| ()),
        Err(AppAccessError::Released)
    ));
}
