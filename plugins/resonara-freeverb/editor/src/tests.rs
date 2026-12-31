use super::*;
use crate::embedded::Embedded;
use scarlet_ui::{
    ColorScheme,
    accessibility::AccessibilityNode,
    buffer::Buffer,
    event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent},
};
use std::{cell::RefCell, rc::Rc, time::Duration};

/// The embedded editor, with what it sends to the host.
struct Screen {
    editor: Embedded,
    sent: Rc<RefCell<Vec<[f64; 5]>>>,
}

impl Screen {
    fn new(values: [f64; 5]) -> Self {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let log = sent.clone();
        let editor = Embedded::new(values, move |values| log.borrow_mut().push(values)).unwrap();
        let mut screen = Self { editor, sent };
        screen.settle();
        screen
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.editor.pipeline.render();
            self.editor
                .pipeline
                .advance_animations(Duration::from_secs(1));
        }
        self.editor.pipeline.render();
    }

    /// The control with this name. Its title before it can have the same.
    fn control(&self, name: &str) -> AccessibilityNode {
        let tree = self.editor.pipeline.accessibility_tree();
        let mut named = tree.nodes.into_iter().rev();
        named
            .find(|node| node.properties.label == name)
            .unwrap_or_else(|| panic!("no control is named {name}"))
    }

    fn at(&self, name: &str) -> Point {
        let node = self.control(name);
        let bounds = node.bounds;
        Point::new(
            bounds.left() + bounds.size.width / 2.,
            bounds.top() + bounds.size.height / 2.,
        )
    }

    fn mouse(&mut self, event: MouseEvent) {
        self.editor.event(&Event::Mouse(event));
        self.settle();
    }

    fn press(&mut self, at: Point, click_count: u8) {
        self.mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: at.x,
            y: at.y,
            click_count,
        });
    }

    fn release(&mut self, at: Point, click_count: u8) {
        self.mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: at.x,
            y: at.y,
            click_count,
        });
    }

    fn click(&mut self, name: &str) {
        let at = self.at(name);
        self.press(at, 1);
        self.release(at, 1);
    }

    fn key(&mut self, keycode: KeyCode, modifiers: KeyModifiers) {
        self.editor
            .event(&Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        self.settle();
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.editor.event(&Event::Keyboard(KeyEvent::Char { c }));
        }
        self.settle();
    }

    fn picture(&mut self) -> &Buffer {
        self.editor.pipeline.request_redraw();
        self.editor.pipeline.render().unwrap()
    }

    fn last(&self) -> Option<[f64; 5]> {
        self.sent.borrow().last().copied()
    }
}

const NONE: KeyModifiers = KeyModifiers::empty();

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn values_show_two_digits() {
    for (value, text) in [(0.2, "0.20"), (0.25, "0.25"), (1., "1.00"), (-0., "0.00")] {
        assert_eq!(format_value(value), text);
    }
}

#[test]
fn values_outside_the_range_are_no_editor() {
    assert!(FreeverbEditor::new([f64::INFINITY; 5]).is_none());
    assert!(FreeverbEditor::new([f64::NAN; 5]).is_none());
    assert!(FreeverbEditor::new([1.1; 5]).is_none());
}

#[test]
fn a_preset_is_chosen_while_the_values_are_its_own() {
    let editor = FreeverbEditor::new(DEFAULTS).unwrap();
    assert_eq!(editor.preset.get(), Some(Preset::Default));
    editor.set_values(Preset::Hall.values());
    assert_eq!(editor.preset.get(), Some(Preset::Hall));
    editor.parameters[2].set(0.8);
    assert_eq!(editor.preset.get(), None);
    editor.preset.set(Some(Preset::AuxSend));
    assert_eq!(editor.values(), [1., 0., 0.75, 0.45, 1.]);
    let from_f32 = Preset::Room.values().map(|value| f64::from(value as f32));
    assert_eq!(Preset::of(&from_f32), Some(Preset::Room));
}

#[test]
fn everything_fits_into_the_editor() {
    let screen = Screen::new(DEFAULTS);
    let tree = screen.editor.pipeline.accessibility_tree();
    let (mut right, mut bottom) = (0f32, 0f32);
    for node in &tree.nodes {
        // The window itself has a name as well.
        if !node.properties.label.is_empty() && node.bounds.size.width < WIDTH as f32 {
            right = right.max(node.bounds.right());
            bottom = bottom.max(node.bounds.bottom());
        }
    }
    assert!(right <= WIDTH as f32 - PADDING, "{right}");
    assert!(bottom <= HEIGHT as f32 - PADDING, "{bottom}");
}

#[test]
fn clicks_alone_send_nothing_and_keep_finer_values() {
    let mut screen = Screen::new([0.303, 0.997, 0.503, 0.504, 0.995]);
    for name in ["Wet", "Value of Wet", "Room size", "Value of Width", "Dry"] {
        screen.click(name);
    }
    assert_eq!(screen.last(), None);
}

#[test]
fn a_drag_turns_one_knob_and_escape_takes_it_back() {
    let before = [0.303, 0.997, 0.5, 0.504, 0.995];
    let mut screen = Screen::new(before);
    let at = screen.at("Room size");
    screen.press(at, 1);
    screen.mouse(MouseEvent::Moved {
        x: at.x,
        y: at.y - 30.,
    });
    let turned = screen.last().unwrap();
    assert!(near(turned[2], 0.75), "{turned:?}");
    for index in [0, 1, 3, 4] {
        assert_eq!(turned[index], before[index]);
    }
    // The host answers with what it got. The drag goes on from there.
    screen.editor.sync(turned);
    screen.mouse(MouseEvent::Moved {
        x: at.x,
        y: at.y - 36.,
    });
    assert!(near(screen.last().unwrap()[2], 0.8));
    screen.key(KeyCode::Escape, NONE);
    assert_eq!(screen.last(), Some(before));
    screen.release(at, 1);
    assert_eq!(screen.last(), Some(before));
}

#[test]
fn a_double_click_brings_back_the_opening_value() {
    let mut screen = Screen::new([0.303, 1., 0.5, 0.5, 1.]);
    screen.click("Wet");
    screen.key(KeyCode::Up, NONE);
    assert!(near(screen.last().unwrap()[0], 0.32), "{:?}", screen.last());
    let shift = KeyModifiers {
        shift: true,
        ..NONE
    };
    screen.key(KeyCode::Up, shift);
    assert!(near(screen.last().unwrap()[0], 0.33), "{:?}", screen.last());
    let at = screen.at("Wet");
    for count in [1, 2] {
        screen.press(at, count);
        screen.release(at, count);
    }
    assert!((screen.last().unwrap()[0] - 0.303).abs() < 0.005);
}

#[test]
fn a_typed_number_is_sent_and_stays_within_the_range() {
    let mut screen = Screen::new(DEFAULTS);
    let all = KeyModifiers {
        super_key: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..NONE
    };
    screen.click("Value of Damping");
    screen.key(KeyCode::Char('a'), all);
    screen.write("0.72");
    assert_eq!(screen.last(), Some([0.3, 1., 0.5, 0.72, 1.]));
    screen.key(KeyCode::Char('a'), all);
    screen.write("7");
    screen.key(KeyCode::Enter, NONE);
    assert_eq!(screen.last(), Some([0.3, 1., 0.5, 1., 1.]));
}

#[test]
fn a_preset_is_sent_once() {
    let mut screen = Screen::new(DEFAULTS);
    screen.click("Hall");
    assert_eq!(*screen.sent.borrow(), [Preset::Hall.values()]);
}

#[test]
fn changes_from_the_host_are_shown_and_not_sent_back() {
    let mut screen = Screen::new(DEFAULTS);
    screen.editor.sync(Preset::Room.values());
    screen.settle();
    assert_eq!(screen.last(), None);
    assert_eq!(screen.control("Wet").properties.value, "0.22");
}

#[test]
fn the_colors_follow_the_scheme() {
    let mut screen = Screen::new(DEFAULTS);
    let mut corner = |scheme| {
        screen.editor.set_scheme(scheme);
        screen.settle();
        screen.picture().data()[0]
    };
    assert!(corner(ColorScheme::Light) > 200);
    assert!(corner(ColorScheme::Dark) < 80);
}

/// Writes the editor in both schemes as PPM to the directory in
/// `FREEVERB_EDITOR_IMAGES`.
#[test]
#[ignore]
fn write_images() {
    let directory = std::env::var_os("FREEVERB_EDITOR_IMAGES").expect("FREEVERB_EDITOR_IMAGES");
    let mut screen = Screen::new([0.35, 1., 0.82, 0.45, 0.9]);
    screen.editor.pipeline.set_scale_milli(2000);
    for (name, scheme) in [("light", ColorScheme::Light), ("dark", ColorScheme::Dark)] {
        screen.editor.set_scheme(scheme);
        screen.settle();
        let buffer = screen.picture();
        let mut image = format!("P6 {} {} 255\n", buffer.width(), buffer.height()).into_bytes();
        for pixel in buffer.data().chunks_exact(4) {
            image.extend([pixel[2], pixel[1], pixel[0]]);
        }
        let path = std::path::Path::new(&directory).join(format!("{name}.ppm"));
        std::fs::write(path, image).unwrap();
    }
}

#[test]
fn the_picture_can_be_dragged_and_escape_takes_it_back() {
    let mut screen = Screen::new(DEFAULTS);
    let bounds = screen.control("Response").bounds;
    let end = |room| response::tests::tail_end(bounds, response::low_decay(room));
    let (at, to) = (end(0.5), end(0.8));
    let dragged = Some([0.3, 1., 0.8, 0.5, 1.]);
    screen.press(at, 1);
    screen.mouse(MouseEvent::Moved { x: to.x, y: to.y });
    assert_eq!(screen.last(), dragged);
    screen.key(KeyCode::Escape, NONE);
    assert_eq!(screen.last(), Some(DEFAULTS));
    screen.release(to, 1);
    screen.press(at, 1);
    screen.mouse(MouseEvent::Moved { x: to.x, y: to.y });
    screen.release(to, 1);
    assert_eq!(screen.last(), dragged);
}
