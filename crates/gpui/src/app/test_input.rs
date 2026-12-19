use crate::{
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    OperatingSystem, Pixels, Point,
};

pub(super) fn keystrokes(sequence: &str, os: OperatingSystem) -> impl Iterator<Item = Keystroke> {
    sequence.split_whitespace().map(move |source| {
        Keystroke::parse_with_os(source, os)
            .unwrap_or_else(|error| panic!("invalid test keystroke {source:?}: {error}"))
    })
}

pub(super) fn text(input: &str) -> impl Iterator<Item = Keystroke> {
    input.chars().map(|character| {
        let key = character.to_string();
        Keystroke {
            modifiers: Modifiers::default(),
            key_char: Some(key.clone()),
            key,
        }
    })
}

pub(super) fn mouse_move(
    position: Point<Pixels>,
    pressed_button: Option<MouseButton>,
    modifiers: Modifiers,
) -> MouseMoveEvent {
    MouseMoveEvent {
        position,
        pressed_button,
        modifiers,
    }
}

pub(super) fn mouse_down(
    position: Point<Pixels>,
    button: MouseButton,
    modifiers: Modifiers,
) -> MouseDownEvent {
    MouseDownEvent {
        position,
        button,
        modifiers,
        click_count: 1,
        first_mouse: false,
    }
}

pub(super) fn mouse_up(
    position: Point<Pixels>,
    button: MouseButton,
    modifiers: Modifiers,
) -> MouseUpEvent {
    MouseUpEvent {
        position,
        button,
        modifiers,
        click_count: 1,
    }
}
