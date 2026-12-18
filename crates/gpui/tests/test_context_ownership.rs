#![cfg(feature = "test-support")]

use gpui::{AppAccessError, Empty, TestAppContext, WindowContext as _};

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
