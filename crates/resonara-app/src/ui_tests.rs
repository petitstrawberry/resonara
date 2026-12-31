//! Tests that work the real window: controls are found by the name they give to
//! assistive technology and operated with the pointer and the keyboard.
use super::selection::Tool;
use super::tests::{Temp, assert_project, assert_snapshot, finish_io, project, wait_for_test_font};
use super::*;
use crate::theme::{GAP, ROW};
use scarlet_ui::accessibility::{AccessibilityNode, AccessibilityRole};
use scarlet_ui::event::KeyModifiers;

const WIDE: Size = Size::new(1280., 860.);

struct Screen {
    pipeline: scarlet_ui::RenderingPipeline,
}
impl Screen {
    fn new(app: &Daw, size: Size) -> Self {
        app.sync_content_size(size);
        Self::showing(app.clone(), size)
    }
    fn showing(view: impl View + Clone + 'static, size: Size) -> Self {
        wait_for_test_font();
        let mut pipeline = scarlet_ui::RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", view)
                .content_safe_area(SafeAreaEdges::NONE)
                .size(size)
                .create_element(),
        );
        pipeline.layout_initial();
        let mut screen = Self { pipeline };
        screen.settle();
        screen
    }
    /// Let measured sizes and changed state reach every view.
    fn settle(&mut self) {
        for _ in 0..8 {
            let _ = self.pipeline.render();
        }
        // Sheets and menus fade in.
        self.pipeline
            .advance_visual_animations(std::time::Duration::from_millis(300));
        let _ = self.pipeline.render();
    }
    fn nodes(&self) -> Vec<AccessibilityNode> {
        self.pipeline.accessibility_tree().nodes
    }
    /// The controls called `label`, from the left, without the static texts.
    fn all(&self, label: &str) -> Vec<AccessibilityNode> {
        let mut found: Vec<_> = self
            .nodes()
            .into_iter()
            .filter(|n| n.properties.label == label && n.properties.role != AccessibilityRole::Text)
            .collect();
        found.sort_by(|a, b| a.bounds.origin.x.total_cmp(&b.bounds.origin.x));
        found
    }
    fn has(&self, label: &str) -> bool {
        self.nodes().iter().any(|n| n.properties.label == label)
    }
    /// The only control called `label`.
    #[track_caller]
    fn one(&self, label: &str) -> AccessibilityNode {
        let mut found = self.all(label);
        assert_eq!(
            found.len(),
            1,
            "{label:?} among {:?}",
            self.nodes()
                .iter()
                .map(|n| n.properties.label.clone())
                .collect::<Vec<_>>()
        );
        found.remove(0)
    }
    /// A control of a pane: the first from the left, or the last.
    #[track_caller]
    fn first(&self, label: &str) -> AccessibilityNode {
        self.all(label).into_iter().next().expect(label)
    }
    #[track_caller]
    fn last(&self, label: &str) -> AccessibilityNode {
        self.all(label).pop().expect(label)
    }
    fn send(&mut self, event: Event) -> bool {
        let handled = self.pipeline.handle_event(&event);
        self.settle();
        handled
    }
    fn press(&mut self, p: Point) {
        self.send(Event::Mouse(MouseEvent::Moved { x: p.x, y: p.y }));
        self.send(Event::Mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x: p.x,
            y: p.y,
            click_count: 1,
        }));
    }
    fn drag_to(&mut self, p: Point) {
        self.send(Event::Mouse(MouseEvent::Moved { x: p.x, y: p.y }));
    }
    fn release(&mut self, p: Point) {
        self.send(Event::Mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x: p.x,
            y: p.y,
            click_count: 1,
        }));
    }
    fn click_at(&mut self, p: Point) {
        self.press(p);
        self.release(p);
    }
    #[track_caller]
    fn click(&mut self, label: &str) {
        let at = center(&self.one(label));
        self.click_at(at);
    }
    fn menu_at(&mut self, p: Point) {
        for event in [
            MouseEvent::ButtonPressed {
                button: MouseButton::Right,
                x: p.x,
                y: p.y,
                click_count: 1,
            },
            MouseEvent::ButtonReleased {
                button: MouseButton::Right,
                x: p.x,
                y: p.y,
                click_count: 1,
            },
        ] {
            self.send(Event::Mouse(event));
        }
    }
    fn key(&mut self, keycode: KeyCode) -> bool {
        self.chord(keycode, KeyModifiers::default())
    }
    fn chord(&mut self, keycode: KeyCode, modifiers: KeyModifiers) -> bool {
        self.send(Event::ModifiersChanged(modifiers));
        let handled = self.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        self.send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
        self.send(Event::ModifiersChanged(KeyModifiers::default()));
        handled
    }
    /// Type like the platform does: a key press with the text it makes.
    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.send(Event::Keyboard(KeyEvent::Pressed {
                keycode: KeyCode::Char(c),
                modifiers: KeyModifiers::default(),
            }));
            self.send(Event::Keyboard(KeyEvent::Char { c }));
        }
    }
    /// Replace the text of a field and submit it.
    #[track_caller]
    fn enter(&mut self, label: &str, text: &str) {
        self.click(label);
        self.chord(KeyCode::Char('a'), command());
        self.write(text);
        self.key(KeyCode::Enter);
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        self.pipeline.teardown();
    }
}

/// The modifier of shortcuts on this system.
fn command() -> KeyModifiers {
    KeyModifiers {
        super_key: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..KeyModifiers::default()
    }
}
fn center(node: &AccessibilityNode) -> Point {
    let b = node.bounds;
    Point::new(
        b.origin.x + b.size.width / 2.,
        b.origin.y + b.size.height / 2.,
    )
}
/// The place on a gain fader for a fraction of its travel.
fn on_fader(node: &AccessibilityNode, fraction: f32) -> Point {
    Point::new(
        center(node).x,
        node.bounds.origin.y + widgets::fader::y(fraction, node.bounds.size.height),
    )
}
fn undo_count(s: &Daw) -> usize {
    s.model.borrow().undo.len()
}

#[test]
fn every_gain_control_shares_one_value_and_a_drag_is_one_undo() {
    // The inspector, the track header and the mixer, from the left.
    for entry in ["inspector", "header", "mixer"] {
        let s = Daw::new(project());
        s.choose(0, Some(0));
        let mut ui = Screen::new(&s, WIDE);
        let place = |ui: &Screen, fraction: f32| match entry {
            "inspector" => on_fader(&ui.first("Gain of Track 0"), fraction),
            "mixer" => on_fader(&ui.last("Gain of Track 0"), fraction),
            _ => {
                let b = ui.one("Level of Track 0").bounds;
                Point::new(
                    b.origin.x + b.size.width * fraction,
                    b.origin.y + b.size.height / 2.,
                )
            }
        };
        let start = place(&ui, 0.3);
        ui.press(start);
        for fraction in [0.5, 0.65] {
            let to = place(&ui, fraction);
            ui.drag_to(to);
            let gain = s.model.borrow().project.tracks[0].gain;
            assert!(
                // The thumb of the slider takes some of its travel.
                (scale::gain_to_fraction(gain) - fraction).abs() < 0.07,
                "{entry} at {fraction}: {gain}"
            );
            for fader in ui.all("Gain of Track 0") {
                assert_eq!(fader.properties.value, theme::db(gain), "{entry}");
            }
            assert_eq!(ui.one("Level of Track 0").properties.value, theme::db(gain));
            assert_eq!(undo_count(&s), 0, "a drag stays one change");
        }
        let end = place(&ui, 0.65);
        ui.release(end);
        s.finish_mix();
        let gain = s.model.borrow().project.tracks[0].gain;
        assert_eq!(undo_count(&s), 1);
        assert_eq!(s.model.borrow().project.tracks[1].gain, 1.);
        s.undo(false);
        assert_eq!(s.model.borrow().project.tracks[0].gain, 1.);
        ui.settle();
        assert_eq!(ui.one("Level of Track 0").properties.value, "+0.0 dB");
        s.undo(true);
        assert!((s.model.borrow().project.tracks[0].gain - gain).abs() < 1e-6);
    }
}

#[test]
fn the_master_and_aux_faders_edit_their_own_gain() {
    let s = Daw::new(project());
    s.add_bus();
    let id = s.model.borrow().selected_bus.unwrap();
    let before = undo_count(&s);
    let mut ui = Screen::new(&s, WIDE);
    let to = on_fader(&ui.last("Master gain"), 0.5);
    ui.click_at(to);
    s.finish_mix();
    let master = s.master.get();
    assert!((scale::gain_to_fraction(master) - 0.5).abs() < 0.02);
    assert_eq!(s.model.borrow().project.master, master);
    assert_eq!(undo_count(&s), before + 1);
    let to = on_fader(&ui.first("Gain of Aux 1"), 0.4);
    ui.click_at(to);
    s.finish_mix();
    let gain = s.model.borrow().project.bus(id).unwrap().gain;
    assert!((scale::gain_to_fraction(gain) - 0.4).abs() < 0.02);
    assert_eq!(s.model.borrow().bus_channels[0].gain.get(), gain);
    s.undo(false);
    assert_eq!(s.model.borrow().project.bus(id).unwrap().gain, 1.);
    s.undo(false);
    assert_eq!(s.master.get(), 1.);
}

#[test]
fn a_click_on_a_mark_of_the_scale_sets_that_gain() {
    for (db, gain) in [
        (6., scale::mark_gain(6.)),
        (0., 1.),
        (-18., 10f32.powf(-0.9)),
    ] {
        let s = Daw::new(project());
        s.choose(1, None);
        s.mix(0, Some(0.7), None, None);
        s.finish_mix();
        let mut ui = Screen::new(&s, WIDE);
        // Track 0 is not selected, so only the mixer has its fader.
        let fader = ui.first("Gain of Track 0");
        let mut at = on_fader(&fader, scale::gain_fraction(db));
        at.x = fader.bounds.origin.x - 8.;
        ui.click_at(at);
        s.finish_mix();
        assert!(
            (s.model.borrow().project.tracks[0].gain - gain).abs() < 1e-5,
            "{db}"
        );
        assert_eq!(s.model.borrow().project.tracks[1].gain, 1.);
        assert_eq!(undo_count(&s), 2);
    }
}

#[test]
fn a_pan_drag_is_one_undo_and_a_cancelled_one_leaves_nothing() {
    let s = Daw::new(project());
    let mut ui = Screen::new(&s, WIDE);
    let knob = center(&ui.last("Pan of Track 0"));
    let up = Point::new(knob.x, knob.y - 12.);
    ui.press(knob);
    ui.drag_to(up);
    ui.release(up);
    s.finish_mix();
    let pan = s.model.borrow().project.tracks[0].pan;
    assert!(pan > 0.05, "{pan}");
    assert_eq!(s.model.borrow().project.tracks[0].gain, 1.);
    assert_eq!(undo_count(&s), 1);
    ui.press(knob);
    ui.drag_to(Point::new(knob.x, knob.y - 40.));
    assert_ne!(s.model.borrow().project.tracks[0].pan, pan);
    ui.send(Event::Mouse(MouseEvent::ButtonCancelled {
        button: MouseButton::Left,
        x: knob.x,
        y: knob.y - 40.,
    }));
    s.finish_mix();
    assert!((s.model.borrow().project.tracks[0].pan - pan).abs() < 1e-6);
    assert_eq!(undo_count(&s), 1);
}

#[test]
fn escape_during_a_send_drag_restores_it_without_stopping_audio() {
    let s = Daw::new(project());
    s.add_bus();
    let id = s.model.borrow().selected_bus.unwrap();
    s.add_send(RoutingTarget::Track(0), id);
    s.choose(0, None);
    s.play();
    let controls = s.model.borrow().audio.as_ref().unwrap().controls.clone();
    let count = undo_count(&s);
    let mut ui = Screen::new(&s, WIDE);
    let name = "Level of send 1 of Track 0";
    let gain = |s: &Daw| s.model.borrow().project.tracks[0].routing.sends[0].gain;
    let old = gain(&s);
    let knob = center(&ui.first(name));
    let up = Point::new(knob.x, knob.y - 20.);
    ui.press(knob);
    ui.drag_to(up);
    assert!(gain(&s) > old);
    ui.key(KeyCode::Escape);
    assert!((gain(&s) - old).abs() < 1e-6);
    ui.release(up);
    s.finish_mix();
    assert_eq!(undo_count(&s), count);
    ui.press(knob);
    ui.drag_to(up);
    ui.release(up);
    s.finish_mix();
    assert!(gain(&s) > old);
    assert_eq!(undo_count(&s), count + 1);
    let m = s.model.borrow();
    assert!(Arc::ptr_eq(&controls, &m.audio.as_ref().unwrap().controls));
}

#[test]
fn mute_and_solo_buttons_say_and_change_their_state() {
    let s = Daw::new(project());
    let mut ui = Screen::new(&s, WIDE);
    let mute = center(&ui.last("Mute Track 1"));
    ui.click_at(mute);
    let solo = center(&ui.last("Solo Track 0"));
    ui.click_at(solo);
    let m = s.model.borrow().project.clone();
    assert_eq!([m.tracks[0].mute, m.tracks[1].mute], [false, true]);
    assert_eq!([m.tracks[0].solo, m.tracks[1].solo], [true, false]);
    for button in ui.all("Mute Track 1") {
        assert_eq!(button.properties.selected, Some(true));
    }
}

#[test]
fn faders_and_knobs_line_up_across_the_channels_at_every_size() {
    for size in [Size::new(1080., 720.), WIDE, Size::new(1600., 1100.)] {
        let s = Daw::new(project());
        for fraction in [0., 0.5, 0.9] {
            s.panel_fraction.set(fraction);
            let ui = Screen::new(&s, size);
            let faders: Vec<_> = ui
                .nodes()
                .into_iter()
                .filter(|n| {
                    n.properties.label.starts_with("Gain of") || n.properties.label == "Master gain"
                })
                .collect();
            assert_eq!(faders.len(), 5);
            for fader in &faders {
                let bottom = fader.bounds.origin.y + fader.bounds.size.height;
                assert!(bottom <= size.height - theme::GAP, "{size:?} {bottom}");
            }
            for fader in &faders[3..] {
                assert_eq!(
                    fader.bounds.size, faders[2].bounds.size,
                    "{size:?} {fraction}"
                );
                assert!((fader.bounds.origin.y - faders[2].bounds.origin.y).abs() < 0.01);
            }
            for track in ["Track 0", "Track 1"] {
                let knob = center(&ui.last(&format!("Pan of {track}")));
                let mute = center(&ui.last(&format!("Mute {track}")));
                let solo = center(&ui.last(&format!("Solo {track}")));
                assert!(((mute.x + solo.x) / 2. - knob.x).abs() < 0.01);
            }
        }
    }
}

#[test]
fn the_header_keeps_its_controls_apart_in_every_format_and_width() {
    for width in [1080., 1160., 1280., 1800.] {
        for format in [
            timeline::Format::Bars,
            timeline::Format::Seconds,
            timeline::Format::Samples,
        ] {
            let s = Daw::new(project());
            s.time_format.set(format);
            s.refresh(true);
            let ui = Screen::new(&s, Size::new(width, 860.));
            let mut right = 0.;
            for label in [
                "Undo",
                "Redo",
                "Return to start",
                "Play / stop",
                "Stop playback",
                "Metronome",
                "Position format",
                "Tempo",
                "Time signature",
                "Import mono or stereo audio",
                "Save the project",
                "Project menu",
                "Inspector",
                "Mixer",
                "Region editor",
            ] {
                let b = ui
                    .all(label)
                    .into_iter()
                    .find(|n| n.bounds.origin.y < 100.)
                    .expect(label)
                    .bounds;
                assert!(b.origin.x >= right, "{label} at {width}");
                right = b.origin.x + b.size.width;
            }
            assert!(right <= width - GAP);
            // The transport is in the middle of the window.
            let from = ui.one("Return to start").bounds.origin.x;
            let to = ui.one("Time signature").bounds;
            let middle = (from + to.origin.x + to.size.width) / 2.;
            assert!((middle - width / 2.).abs() < 12., "{middle} of {width}");
        }
    }
}

#[test]
fn tempo_and_time_signature_are_typed_without_reaching_the_shortcuts() {
    let s = Daw::new(project());
    let mut ui = Screen::new(&s, WIDE);
    let audio = s.model.borrow().project.tracks[0].clips[0].clone();
    ui.enter("Tempo", "90");
    assert_eq!(s.model.borrow().project.tempo, 90.);
    ui.enter("Time signature", "3/4");
    let meter = s.model.borrow().project.time_signature;
    assert_eq!((meter.numerator, meter.denominator), (3, 4));
    assert_eq!(undo_count(&s), 2);
    ui.enter("Tempo", "5");
    assert_eq!(s.model.borrow().project.tempo, 90.);
    assert_eq!(s.tempo_input.get(), "90");
    assert_eq!(
        s.model.borrow().project.tracks[0].clips[0].frames,
        audio.frames
    );
    assert!(s.model.borrow().audio.is_none());
    assert_eq!(s.model.borrow().project.tracks[0].clips.len(), 1);
    s.undo(false);
    s.undo(false);
    ui.settle();
    assert_eq!(s.tempo_input.get(), "120");
    assert_eq!(s.signature_input.get(), "4/4");
}

#[test]
fn letters_are_text_in_a_field_and_shortcuts_elsewhere() {
    let s = Daw::new(project());
    s.choose(0, None);
    let mut ui = Screen::new(&s, WIDE);
    ui.enter("Name of the channel", "mix c s");
    assert_eq!(s.model.borrow().project.tracks[0].name, "mix c s");
    assert!(!s.model.borrow().project.tracks[0].mute);
    assert!(!s.metronome.get());
    // The field gave up the focus when it was submitted.
    ui.key(KeyCode::Char('k'));
    assert!(s.metronome.get());
    ui.chord(KeyCode::Char('d'), command());
    assert_eq!(s.model.borrow().project.tracks.len(), 3);
}

#[test]
fn space_plays_and_stops_whatever_was_clicked_before() {
    let s = Daw::new(project());
    s.choose(0, None);
    let mut ui = Screen::new(&s, WIDE);
    let playing = |s: &Daw| s.model.borrow().audio.is_some();
    let toggles = |ui: &mut Screen, after: &str| {
        let undo = undo_count(&s);
        ui.key(KeyCode::Space);
        assert!(playing(&s), "Space did not play after {after}");
        ui.key(KeyCode::Space);
        assert!(!playing(&s), "Space did not stop after {after}");
        assert_eq!(undo_count(&s), undo, "Space also pressed {after}");
    };
    toggles(&mut ui, "the start");
    ui.enter("Tempo", "90");
    toggles(&mut ui, "a submitted field");
    for button in [
        "Automation",
        "Automation",
        "Region editor",
        "Mixer",
        "Metronome",
        "Hide the inspector",
    ] {
        let at = center(&ui.last(button));
        ui.click_at(at);
        toggles(&mut ui, button);
    }
    assert!(s.metronome.get());
    for control in ["Mute Track 1", "Solo Track 0", "Pan of Track 0"] {
        let at = center(&ui.last(control));
        ui.click_at(at);
        toggles(&mut ui, control);
    }
    let play = "Play / stop";
    ui.click(play);
    assert!(playing(&s));
    ui.key(KeyCode::Space);
    assert!(!playing(&s));
    ui.key(KeyCode::Home);
    assert_eq!(s.playhead.get(), 0.);
}

#[test]
fn a_held_space_toggles_once() {
    let s = Daw::new(project());
    let mut ui = Screen::new(&s, WIDE);
    ui.click("Automation");
    let space = |pressed| {
        let (keycode, modifiers) = (KeyCode::Space, KeyModifiers::default());
        Event::Keyboard(if pressed {
            KeyEvent::Pressed { keycode, modifiers }
        } else {
            KeyEvent::Released { keycode, modifiers }
        })
    };
    for _ in 0..4 {
        ui.send(space(true));
    }
    assert!(s.model.borrow().audio.is_some());
    ui.send(space(false));
    ui.key(KeyCode::Space);
    assert!(s.model.borrow().audio.is_none());
}

#[test]
fn space_is_text_in_a_field_and_presses_a_button_chosen_with_tab() {
    let s = Daw::new(project());
    s.choose(0, None);
    let mut ui = Screen::new(&s, WIDE);
    ui.click("Automation");
    ui.click("Name of the channel");
    ui.chord(KeyCode::Char('a'), command());
    for (keycode, c) in [
        (KeyCode::Char('a'), 'a'),
        (KeyCode::Space, ' '),
        (KeyCode::Char('b'), 'b'),
    ] {
        let modifiers = KeyModifiers::default();
        ui.send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
        ui.send(Event::Keyboard(KeyEvent::Char { c }));
        ui.send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
    }
    ui.key(KeyCode::Enter);
    assert_eq!(s.model.borrow().project.tracks[0].name, "a b");
    assert!(s.model.borrow().audio.is_none());

    ui.click("Automation");
    ui.key(KeyCode::Tab);
    ui.key(KeyCode::Space);
    assert!(s.model.borrow().audio.is_none());
}

#[test]
fn the_save_shortcut_opens_the_sheet_with_an_unchanged_name() {
    let s = Daw::new(project());
    let mut ui = Screen::new(&s, WIDE);
    s.filename.set("song.resonara".into());
    s.open_fallback(FileAction::Save);
    ui.settle();
    let name = s.filename.get();
    // Shortcuts of the window do not work behind a sheet.
    ui.chord(KeyCode::Char('d'), command());
    assert_eq!(s.model.borrow().project.tracks.len(), 2);
    assert_eq!(s.filename.get(), name);
    ui.key(KeyCode::Escape);
    assert!(s.dialog.get() == Dialog::None);
}

#[test]
fn the_menu_of_a_track_works_on_the_track_under_the_pointer() {
    let s = Daw::new(project());
    s.choose(1, Some(0));
    let mut ui = Screen::new(&s, WIDE);
    let at = |ui: &Screen, track: &str| {
        let b = ui.one(&format!("Level of {track}")).bounds;
        Point::new(b.origin.x + 80., b.origin.y - 22.)
    };
    let p = at(&ui, "Track 0");
    ui.menu_at(p);
    assert!(undo_count(&s) == 0);
    ui.click("Duplicate track");
    {
        let m = s.model.borrow();
        assert_eq!(m.project.tracks.len(), 3);
        assert_eq!(m.project.tracks[1].name, "Track 0 copy");
        assert!(Arc::ptr_eq(
            &m.project.tracks[0].clips[0].samples,
            &m.project.tracks[1].clips[0].samples
        ));
    }
    let p = at(&ui, "Track 1");
    ui.menu_at(p);
    ui.click("Delete track");
    assert_eq!(s.model.borrow().project.tracks.len(), 2);
    assert!(
        s.model
            .borrow()
            .project
            .tracks
            .iter()
            .all(|t| t.name != "Track 1")
    );
    s.undo(false);
    s.undo(false);
    assert_project(&s.model.borrow().project, &project());
    ui.settle();
    let p = at(&ui, "Track 0");
    ui.menu_at(p);
    assert!(ui.has("Duplicate track"));
    ui.key(KeyCode::Escape);
    assert!(!ui.has("Duplicate track"));
    assert_project(&s.model.borrow().project, &project());
}

#[test]
fn a_track_header_dragged_to_another_row_moves_the_track() {
    let s = Daw::new(project());
    s.choose(0, Some(0));
    let mut ui = Screen::new(&s, WIDE);
    let from = ui.one("Level of Track 0").bounds;
    let from = Point::new(from.origin.x + 80., from.origin.y - 22.);
    ui.press(from);
    for step in 1..=8 {
        ui.drag_to(Point::new(from.x, from.y + step as f32 * ROW / 8.));
    }
    assert_eq!(s.track_over.get(), Some(1));
    ui.release(Point::new(from.x, from.y + ROW));
    let names: Vec<_> = {
        let m = s.model.borrow();
        m.project.tracks.iter().map(|t| t.name.clone()).collect()
    };
    assert_eq!(names, ["Track 1", "Track 0"]);
    assert_eq!(s.model.borrow().selected, 1);
    assert_eq!(s.track_over.get(), None);
    s.undo(false);
    assert_project(&s.model.borrow().project, &project());
}

#[test]
fn an_empty_project_offers_to_import_or_to_add_a_track() {
    let s = Daw::new(Project::default());
    let mut ui = Screen::new(&s, WIDE);
    assert!(ui.has("Import audio…"));
    ui.click("Add empty track");
    assert_eq!(s.model.borrow().project.tracks.len(), 1);
    ui.click("Add an empty audio track");
    assert_eq!(s.model.borrow().project.tracks.len(), 2);
    assert!(s.model.borrow().project.tracks[1].clips.is_empty());
    s.undo(false);
    s.undo(false);
    ui.settle();
    assert!(ui.has("Add empty track"));
}

#[test]
fn the_ruler_follows_the_pointer_and_escape_brings_the_playhead_back() {
    let s = Daw::new(project());
    s.snap.set(false);
    s.seek(0.4);
    s.view_start.set(0.2);
    s.view_span.set(0.8);
    s.refresh(true);
    let mut ui = Screen::new(&s, WIDE);
    let mesh = s.model.borrow().channels[0].mesh.clone();
    let b = ui.one("Ruler").bounds;
    let at = |fraction: f32| {
        Point::new(
            b.origin.x + b.size.width * fraction,
            b.origin.y + b.size.height * 0.8,
        )
    };
    ui.press(at(0.5));
    assert!((s.playhead.get() - 0.6).abs() < 1e-3);
    ui.drag_to(at(0.75));
    assert!((s.playhead.get() - 0.8).abs() < 1e-3);
    ui.drag_to(at(-0.9));
    assert_eq!(s.playhead.get(), 0.2, "the playhead stays in view");
    assert!(Arc::ptr_eq(&mesh, &s.model.borrow().channels[0].mesh));
    ui.key(KeyCode::Escape);
    assert!((s.playhead.get() - 0.4).abs() < 1e-6);
    ui.release(at(0.75));
    assert!((s.playhead.get() - 0.4).abs() < 1e-6);
    assert_eq!(undo_count(&s), 0);
    s.snap.set(true);
    s.view_start.set(0.);
    s.view_span.set(1.);
    s.refresh(true);
    ui.settle();
    ui.click_at(at(0.61));
    assert_eq!(s.playhead.get(), 0.625);
}

#[test]
fn a_region_is_moved_and_trimmed_with_the_pointer() {
    // Region of one second from 0.2 s in a view of two seconds.
    for (grab, by, expected) in [
        (0.35, 0.1, (3200, 400, 8000)),
        (0.1025, 0.1, (3200, 2000, 6400)),
        (0.5975, -0.1, (1600, 400, 6400)),
    ] {
        let s = Daw::new(project());
        s.snap.set(false);
        s.choose(0, Some(0));
        s.view_start.set(0.);
        s.view_span.set(2.);
        s.refresh(true);
        let before = Daw::snapshot(&s.model.borrow());
        let mut ui = Screen::new(&s, WIDE);
        let lane = ui.one("Regions of Track 0").bounds;
        let at = |fraction: f32| {
            Point::new(
                lane.origin.x + lane.size.width * fraction,
                lane.origin.y + lane.size.height * 0.6,
            )
        };
        ui.press(at(grab));
        ui.drag_to(at(grab + by));
        ui.key(KeyCode::Escape);
        ui.release(at(grab + by));
        assert_snapshot(&s.model.borrow(), &before);
        ui.press(at(grab));
        ui.drag_to(at(grab + by));
        ui.release(at(grab + by));
        let clip = s.model.borrow().project.tracks[0].clips[0].clone();
        for (value, wanted) in [
            (clip.start as i64, expected.0),
            (clip.source_offset as i64, expected.1),
            (clip.frames as i64, expected.2),
        ] {
            assert!(
                (value - wanted).abs() <= 25,
                "{grab}: {clip:?}",
                clip = (clip.start, clip.source_offset, clip.frames)
            );
        }
        assert_eq!(undo_count(&s), 1);
        s.undo(false);
        assert_project(&s.model.borrow().project, &before.project);
    }
}

#[test]
fn the_wheel_scrolls_the_timeline_sideways_and_the_tracks_down() {
    use scarlet_ui::event::{ScrollSource, WheelPhase};
    let mut p = project();
    let track = p.tracks[0].clone();
    while p.tracks.len() < 12 {
        p.tracks.push(track.clone());
    }
    let s = Daw::new(p);
    s.view_start.set(1.);
    s.refresh(true);
    let mut ui = Screen::new(&s, WIDE);
    let ruler = ui.one("Ruler").bounds;
    let mut wheel = |delta_x, delta_y| {
        ui.send(Event::Mouse(MouseEvent::Wheel {
            delta_x,
            delta_y,
            x: ruler.origin.x + 200.,
            y: ruler.origin.y + 80.,
            phase: WheelPhase::Started,
            source: ScrollSource::Trackpad,
        }))
    };
    assert!(wheel(-30., 0.));
    let expected = 1. + 30. / f64::from(ruler.size.width) * s.view_span.get();
    assert!((s.view_start.get() - expected).abs() < 1e-3);
    let start = s.view_start.get();
    assert!(wheel(0., -60.));
    assert_eq!(s.view_start.get(), start);
}

#[test]
fn the_tabs_and_header_switch_the_lower_pane() {
    let s = Daw::new(project());
    s.choose(0, Some(0));
    let mut ui = Screen::new(&s, WIDE);
    ui.click("Editor");
    assert_eq!(s.panel_mode(), lower_panel::PanelTab::Editor);
    assert!(ui.has("Waveform"));
    assert_eq!(s.model.borrow().clip, Some(0));
    let header = center(&ui.first("Region editor"));
    let mixer = ui
        .all("Mixer")
        .into_iter()
        .find(|n| n.properties.role == AccessibilityRole::RadioButton)
        .unwrap();
    ui.click_at(center(&mixer));
    assert_eq!(s.panel_mode(), lower_panel::PanelTab::Mixer);
    ui.click_at(header);
    assert_eq!(s.panel_mode(), lower_panel::PanelTab::Editor);
    ui.click_at(header);
    assert!(!s.panel_visible.get());
    assert!(!ui.has("Waveform"));
    assert_eq!(undo_count(&s), 0);
}

#[test]
fn hiding_the_lower_pane_gives_its_room_to_the_arrangement() {
    for (inspector, empty) in [(true, false), (false, true)] {
        let s = Daw::new(if empty { Project::default() } else { project() });
        s.inspector.set(inspector);
        let mut ui = Screen::new(&s, WIDE);
        let split = s.panel_fraction.get();
        let before = s.arrangement_size.get().height;
        let lower = s.workspace_height() - before - GAP;
        assert!(lower >= theme::PANE_MIN - 3., "{lower}");
        s.panel_visible.set(false);
        ui.settle();
        let full = s.arrangement_size.get().height;
        assert!((full - s.workspace_height()).abs() <= 2.);
        assert_eq!(s.panel_fraction.get(), split);
        s.panel_visible.set(true);
        ui.settle();
        assert!((s.arrangement_size.get().height - before).abs() <= 1.);
    }
}

#[test]
fn the_output_menu_makes_an_aux_and_connects_it() {
    let s = Daw::new(project());
    s.choose(0, None);
    let mut ui = Screen::new(&s, WIDE);
    let output = center(&ui.first("Output of Track 0"));
    ui.click_at(output);
    ui.click("New bus → aux");
    let m = s.model.borrow();
    assert_eq!(m.project.buses.len(), 1);
    assert_eq!(
        m.project.tracks[0].routing.output,
        resonara_core::Destination::Bus(m.project.buses[0].id)
    );
    drop(m);
    assert!(s.routing_menu.get().is_none());
}

#[test]
fn inserts_are_added_bypassed_and_reordered_in_a_strip() {
    let s = Daw::new(project());
    s.choose(0, None);
    let mut ui = Screen::new(&s, WIDE);
    for kind in ["Delay", "Low-pass"] {
        let free = center(&ui.first("Add an insert to Track 0"));
        ui.click_at(free);
        ui.click(kind);
        if s.dialog.get() != Dialog::None {
            ui.key(KeyCode::Escape);
        }
    }
    let slots = |ui: &Screen| [1, 2].map(|n| center(&ui.first(&format!("Insert {n} of Track 0"))));
    let [first, second] = slots(&ui);
    let power = center(&ui.first("Enable insert 1 of Track 0"));
    ui.click_at(power);
    let bypass = |s: &Daw| -> Vec<bool> {
        s.model.borrow().project.tracks[0]
            .routing
            .inserts
            .iter()
            .map(|i| i.bypass)
            .collect()
    };
    assert_eq!(bypass(&s), [true, false]);
    assert!((second.y - first.y - 22.).abs() < 0.1);
    ui.press(first);
    for step in 1..=6 {
        ui.drag_to(Point::new(
            first.x,
            first.y + (second.y - first.y) * step as f32 / 6.,
        ));
    }
    ui.release(second);
    assert_eq!(bypass(&s), [false, true]);
    s.undo(false);
    assert_eq!(bypass(&s), [true, false]);
}

#[test]
fn the_inspector_shows_the_output_or_the_send_that_was_clicked() {
    let s = Daw::new(project());
    s.add_bus();
    s.add_bus();
    let ids: Vec<_> = s
        .model
        .borrow()
        .project
        .buses
        .iter()
        .map(|b| b.id)
        .collect();
    for track in [0, 1] {
        s.set_output(
            RoutingTarget::Track(track),
            resonara_core::Destination::Bus(ids[0]),
        );
        s.add_send(RoutingTarget::Track(track), ids[1]);
    }
    s.choose(0, None);
    let mut ui = Screen::new(&s, WIDE);
    // Every channel is once in the mixer; the inspector adds its two.
    let shown = |ui: &Screen| {
        ["Track 0", "Track 1", "Aux 1", "Aux 2"]
            .into_iter()
            .filter(|name| ui.all(&format!("Gain of {name}")).len() == 2)
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&ui), ["Track 0", "Aux 1"]);
    let power = center(&ui.first("Enable send 1 of Track 0"));
    ui.click_at(power);
    assert!(!s.model.borrow().project.tracks[0].routing.sends[0].enabled);
    assert!(s.dialog.get() == Dialog::None);
    assert_eq!(shown(&ui), ["Track 0", "Aux 1"]);
    let send = center(&ui.first("Send 1 of Track 0"));
    ui.click_at(send);
    assert!(s.dialog.get() == Dialog::SendActions(RoutingTarget::Track(0), 0));
    ui.key(KeyCode::Escape);
    assert!(s.dialog.get() == Dialog::None);
    assert_eq!(shown(&ui), ["Track 0", "Aux 2"]);
    let output = center(&ui.first("Output of Track 0"));
    ui.click_at(output);
    ui.key(KeyCode::Escape);
    assert_eq!(shown(&ui), ["Track 0", "Aux 1"]);
    // A send in the mixer selects its channel.
    s.panel_fraction.set(0.3);
    ui.settle();
    let send = center(&ui.last("Send 1 of Track 1"));
    ui.click_at(send);
    ui.key(KeyCode::Escape);
    assert_eq!(shown(&ui), ["Track 1", "Aux 2"]);
    s.choose(0, None);
    ui.settle();
    assert_eq!(shown(&ui), ["Track 0", "Aux 1"]);
}

#[test]
fn the_stereo_output_takes_inserts_but_no_sends() {
    let s = Daw::new(project());
    // Beside the selected track, whose output it is.
    s.choose(0, None);
    let mut ui = Screen::new(&s, WIDE);
    assert!(ui.all("Add a send to Stereo Out").is_empty());
    let free = center(&ui.first("Add an insert to Stereo Out"));
    ui.click_at(free);
    ui.click("Low-pass");
    if s.dialog.get() != Dialog::None {
        ui.key(KeyCode::Escape);
    }
    let inserts = |s: &Daw| s.model.borrow().project.master_routing.inserts.clone();
    assert_eq!(inserts(&s).len(), 1);
    let power = center(&ui.first("Enable insert 1 of Stereo Out"));
    ui.click_at(power);
    assert!(inserts(&s)[0].bypass);
    s.undo(false);
    assert!(!inserts(&s)[0].bypass);
    s.undo(false);
    assert!(inserts(&s).is_empty());
}

#[test]
fn a_side_chain_is_chosen_from_the_channels_that_cannot_feed_back() {
    use resonara_core::SidechainSource;
    let mut song = project();
    let mut other = song.tracks[0].clone();
    other.name = "Kick".into();
    song.tracks.truncate(1);
    song.tracks.push(other);
    let s = Daw::new(song);
    let target = RoutingTarget::Track(0);
    s.add_insert(
        target,
        resonara_core::InsertKind::Clap {
            plugin: resonara_core::ClapInsert {
                library: "missing.clap".into(),
                plugin_id: "org.example.missing".into(),
                name: "Ducker".into(),
                parameters: vec![],
                state: vec![],
            },
        },
    );
    s.choose(0, None);
    let mut ui = Screen::new(&s, WIDE);
    s.insert_action(target, 0, 7);
    ui.settle();
    ui.click("02 Kick");
    let source = |s: &Daw| s.model.borrow().project.tracks[0].routing.inserts[0].sidechain;
    assert_eq!(source(&s), Some(SidechainSource::Track(1)));
    assert!(s.dialog.get() == Dialog::None);
    s.move_track(1, 0);
    let listener = s.model.borrow().project.tracks[1].routing.inserts[0].sidechain;
    assert_eq!(listener, Some(SidechainSource::Track(0)));
    s.undo(false);
    s.insert_action(target, 0, 7);
    ui.settle();
    ui.click("None");
    assert_eq!(source(&s), None);
}

#[test]
fn an_insert_value_sheet_is_cancelled_or_submitted() {
    let s = Daw::new(project());
    let target = RoutingTarget::Track(0);
    s.add_insert(target, resonara_core::InsertKind::Gain { gain: 0.5 });
    s.choose(0, None);
    let before = Daw::snapshot(&s.model.borrow());
    let mut ui = Screen::new(&s, WIDE);
    s.open_insert_editor(target, 0);
    ui.settle();
    s.routing_value.set("-30".into());
    ui.click("Cancel");
    assert!(s.dialog.get() == Dialog::None);
    assert_snapshot(&s.model.borrow(), &before);
    s.open_insert_editor(target, 0);
    ui.settle();
    ui.chord(KeyCode::Char('a'), command());
    ui.write("-6");
    ui.key(KeyCode::Enter);
    assert!(s.dialog.get() == Dialog::None, "{}", s.dialog_error.get());
    let m = s.model.borrow();
    let resonara_core::InsertKind::Gain { gain } = m.project.tracks[0].routing.inserts[0].kind
    else {
        panic!("a gain insert");
    };
    assert!((gain - 10f32.powf(-0.3)).abs() < 1e-5);
}

#[test]
fn the_plugin_sheet_shows_editable_and_read_only_parameters() {
    let s = Daw::new(project());
    let target = RoutingTarget::Track(0);
    let parameters = ["Editable", "Read only", "Internal"]
        .iter()
        .enumerate()
        .map(|(id, name)| resonara_core::ClapParameter {
            id: id as u32,
            name: (*name).into(),
            min: 0.,
            max: 2.,
            value: 1.,
            stepped: false,
            read_only: id == 1,
            hidden: id == 2,
        })
        .collect();
    s.add_insert(
        target,
        resonara_core::InsertKind::Clap {
            plugin: resonara_core::ClapInsert {
                library: "missing-editor-fixture.clap".into(),
                plugin_id: "org.resonara.test.editor".into(),
                name: "Editor fixture".into(),
                state: vec![],
                parameters,
            },
        },
    );
    s.open_insert_editor(target, 0);
    let ui = Screen::new(&s, WIDE);
    ui.one("Value of Editable");
    assert!(ui.has("Read only"));
    assert!(ui.all("Value of Read only").is_empty());
    assert!(!ui.has("Internal"));
}

#[test]
fn dropped_audio_files_become_tracks_one_after_the_other() {
    use scarlet_ui::{DroppedFile, DroppedFiles};
    let temp = Temp::new();
    let mut files = vec![];
    for name in ["one.wav", "two.wav", "notes.txt"] {
        let path = temp.0.join(name);
        project().export_wav(&path).unwrap();
        files.push(DroppedFile::from_path(path));
    }
    let s = Daw::new(Project::default());
    s.drop_files(&DroppedFiles::new(files));
    finish_io(&s);
    finish_io(&s);
    let m = s.model.borrow();
    let names: Vec<_> = m.project.tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["one", "two"]);
    assert_eq!(s.toasts.get().len(), 2);
}

#[test]
fn deleting_offers_to_undo_and_the_offer_ends_with_the_next_edit() {
    let s = Daw::new(project());
    s.choose(0, Some(0));
    let mut ui = Screen::new(&s, WIDE);
    s.delete(true);
    ui.settle();
    assert_eq!(s.model.borrow().project.tracks.len(), 1);
    let undo = ui.last("Undo");
    ui.click_at(center(&undo));
    assert_project(&s.model.borrow().project, &project());
    s.delete(true);
    s.add_track(None);
    ui.settle();
    let undo = ui.last("Undo");
    ui.click_at(center(&undo));
    assert_eq!(s.model.borrow().project.tracks.len(), 2);
    assert_eq!(s.model.borrow().project.tracks[0].name, "Track 1");
}

#[test]
fn an_export_asks_for_its_samples_first_and_tells_what_it_clipped() {
    use commands::Command;
    let temp = Temp::new();
    let s = Daw::new(project());
    let mut ui = Screen::new(&s, WIDE);
    s.run_command(Command::Export);
    ui.settle();
    assert!(ui.has("Dither"));
    ui.click("32-bit float");
    ui.settle();
    assert!(!ui.has("Dither"));
    ui.click("16-bit");
    ui.settle();
    assert!(ui.has("Dither"));
    ui.click("Choose file…");
    assert!(matches!(
        s.dialog.get(),
        Dialog::File(FileAction::Export) | Dialog::Native(FileAction::Export)
    ));
    let path = temp.0.join("mix.wav");
    tests::submit(&s, FileAction::Export, &path);
    finish_io(&s);
    let bits = u16::from_le_bytes(std::fs::read(&path).unwrap()[34..36].try_into().unwrap());
    assert_eq!(bits, 16);
    assert_eq!(s.toasts.get().len(), 1);

    let mut loud = project();
    for clip in &mut loud.tracks[0].clips {
        clip.samples = std::sync::Arc::new(vec![[4.; 2]; clip.samples.len()]);
    }
    let s = Daw::new(loud);
    tests::submit(&s, FileAction::Export, &temp.0.join("loud.wav"));
    finish_io(&s);
    assert_eq!(s.toasts.get().len(), 2);
}

#[test]
fn automation_is_drawn_on_the_track_and_moves_its_controls() {
    use resonara_core::AutomationTarget;
    let s = Daw::new(project());
    let mut ui = Screen::new(&s, WIDE);
    // Before, the row belongs to the regions.
    let row = s.row.get();
    let lane = ui.one("Regions of Track 0").bounds;
    ui.click_at(Point::new(lane.origin.x + 100., lane.origin.y + 40.));
    assert!(s.model.borrow().project.tracks[0].automation.is_empty());
    assert!(ui.all("Automation of Track 0").is_empty());
    s.choose(0, Some(0));
    ui.key(KeyCode::Char('a'));
    assert!(s.automation_shown.get());
    assert_eq!(s.row.get(), row + automation::CONTROLS);
    ui.key(KeyCode::Delete);
    let b = ui.one("Regions of Track 0").bounds;
    let at = |x: f32, y: f32| Point::new(b.origin.x + x, b.origin.y + y);
    let points = |s: &Daw| {
        let m = s.model.borrow();
        let lanes = &m.project.tracks[0].automation;
        lanes
            .first()
            .map_or(vec![], |lane| lane.curve.points.clone())
    };
    // The first point is at the pointer, the second is pulled down.
    ui.click_at(at(100., 28.));
    assert_eq!(points(&s).len(), 1);
    assert!(points(&s)[0].value > 1.9);
    ui.press(at(300., 28.));
    ui.drag_to(at(300., 96.));
    ui.drag_to(at(20., 96.));
    ui.release(at(20., 96.));
    let two = points(&s);
    assert_eq!(two.len(), 2);
    assert_eq!(two[1].at, two[0].at);
    assert!(two[1].value < 0.1);
    s.undo(false);
    assert_eq!(points(&s).len(), 1);
    s.undo(true);
    assert_eq!(points(&s), two);
    assert_eq!(
        s.model.borrow().project.tracks[0].clips.len(),
        project().tracks[0].clips.len()
    );

    // The controls show the value at the playhead and cannot leave it.
    let gain = |s: &Daw| s.model.borrow().channels[0].gain.get();
    s.seek(0.);
    assert!(gain(&s) > 1.9);
    s.seek(1000.);
    assert_eq!(gain(&s), two[1].value);
    let before = s.model.borrow().project.tracks[0].gain;
    s.mix(0, Some(0.3), None, None);
    s.finish_mix();
    assert_eq!(s.model.borrow().project.tracks[0].gain, before);
    assert_eq!(gain(&s), two[1].value);
    ui.settle();
    ui.click("Automation of Track 0");
    assert!(
        !s.model.borrow().project.tracks[0].automation[0]
            .curve
            .enabled
    );
    assert_eq!(gain(&s), before);

    // An abandoned move leaves nothing behind.
    ui.press(at(400., 20.));
    ui.drag_to(at(420., 40.));
    assert_eq!(points(&s).len(), 3);
    assert!(s.cancel_point_drag());
    assert_eq!(points(&s), two);
    ui.release(at(420., 40.));
    // Pan has a line of its own.
    let pan = s.model.borrow().channels[0].automation.clone();
    pan.set(AutomationTarget::Pan);
    s.changed();
    ui.settle();
    ui.click_at(at(200., 28.));
    let m = s.model.borrow();
    let lanes = &m.project.tracks[0].automation;
    assert_eq!((lanes.len(), lanes[1].target), (2, AutomationTarget::Pan));
    assert_eq!(lanes[1].curve.points[0].value, 1.);
    drop(m);
    ui.click("Automation");
    assert!(!s.automation_shown.get());
    assert_eq!(s.row.get(), row);
}

#[test]
fn a_parameter_is_chosen_and_drawn_and_follows_its_insert() {
    use resonara_core::{AutomationTarget, ClapInsert, Insert, InsertKind};
    let mut p = project();
    let insert = |name: &str| Insert {
        kind: InsertKind::Clap {
            plugin: ClapInsert {
                library: "missing.clap".into(),
                plugin_id: name.into(),
                name: name.into(),
                state: vec![],
                parameters: vec![resonara_core::ClapParameter {
                    id: 4,
                    name: "Threshold".into(),
                    min: -60.,
                    max: 0.,
                    value: -6.,
                    stepped: false,
                    read_only: false,
                    hidden: false,
                }],
            },
        },
        bypass: false,
        sidechain: None,
        automation: Default::default(),
        bypass_automation: Default::default(),
    };
    p.tracks[0].routing.inserts = vec![insert("First"), insert("Second")];
    let s = Daw::new(p);
    let mut ui = Screen::new(&s, WIDE);
    s.toggle_automation();
    ui.settle();
    ui.click("Automated value of Track 0");
    let item = |ui: &Screen, label: &str| {
        let nodes = ui.nodes();
        let found = nodes.into_iter().find(|n| {
            n.properties.role == AccessibilityRole::MenuItem && n.properties.label == label
        });
        center(&found.unwrap_or_else(|| panic!("no item {label}")))
    };
    let at = item(&ui, "First…");
    ui.click_at(at);
    assert!(s.dialog.get() == Dialog::ParameterPicker(0, 0, 0));
    ui.settle();
    ui.click("Automate Threshold");
    assert!(s.dialog.get() == Dialog::None);
    ui.settle();
    let shown = |s: &Daw| s.model.borrow().channels[0].automation.get();
    let target = |insert| AutomationTarget::Parameter { insert, id: 4 };
    assert_eq!(shown(&s), target(0));
    let text = |s: &Daw| s.model.borrow().channels[0].parameter_text.get();
    assert_eq!(text(&s), "-6.00");

    let b = ui.one("Regions of Track 0").bounds;
    ui.click_at(Point::new(b.origin.x + 100., b.origin.y + 28.));
    let value = |s: &Daw, insert| {
        let m = s.model.borrow();
        let curve = m.project.tracks[0].curve(target(insert));
        curve.map(|curve| curve.points[0].value)
    };
    assert!(value(&s, 0).unwrap() > -2.);
    assert_ne!(text(&s), "-6.00");
    // The mixer is not touched by it.
    assert!(!s.automated(0, AutomationTarget::Volume));
    s.move_insert_to(RoutingTarget::Track(0), 0, 1);
    assert_eq!(shown(&s), target(1));
    assert!(value(&s, 0).is_none() && value(&s, 1).is_some());
    s.remove_insert(RoutingTarget::Track(0), 0);
    assert_eq!(shown(&s), target(0));
    assert!(value(&s, 0).is_some());
    s.remove_insert(RoutingTarget::Track(0), 0);
    assert_eq!(shown(&s), AutomationTarget::Volume);
    s.undo(false);
    assert!(value(&s, 0).is_some());
}

#[test]
fn switches_and_sends_are_automated_and_their_controls_follow() {
    use resonara_core::{AutomationPoint, AutomationTarget, Insert, InsertKind};
    let mut p = project();
    let bus = p.add_bus("Room", resonara_core::BusKind::Aux);
    let other = p.add_bus("Hall", resonara_core::BusKind::Aux);
    p.tracks[0].routing.inserts.push(Insert {
        kind: InsertKind::Gain { gain: 1. },
        bypass: false,
        sidechain: None,
        automation: Default::default(),
        bypass_automation: Default::default(),
    });
    let s = Daw::new(p);
    let target = RoutingTarget::Track(0);
    s.add_send(target, bus);
    let mut ui = Screen::new(&s, WIDE);
    s.toggle_automation();
    ui.settle();
    let choose = |ui: &mut Screen, label: &str| {
        ui.click("Automated value of Track 0");
        let nodes = ui.nodes();
        let found = nodes.into_iter().find(|n| {
            n.properties.role == AccessibilityRole::MenuItem && n.properties.label == label
        });
        let at = center(&found.unwrap_or_else(|| panic!("no item {label}")));
        ui.click_at(at);
        ui.settle();
    };
    let shown = |s: &Daw| s.model.borrow().channels[0].automation.get();
    let text = |s: &Daw| s.model.borrow().channels[0].parameter_text.get();
    // Above the middle a switch is on, below it is off.
    for (label, target, on, off) in [
        ("Mute", AutomationTarget::Mute, "Muted", "Unmuted"),
        ("Solo", AutomationTarget::Solo, "Solo", "No solo"),
        (
            "Room · Send mute",
            AutomationTarget::SendMute(bus),
            "Muted",
            "Unmuted",
        ),
        (
            "Gain · Bypass",
            AutomationTarget::Bypass { insert: 0 },
            "Bypassed",
            "Active",
        ),
    ] {
        choose(&mut ui, label);
        assert_eq!(shown(&s), target);
        assert_eq!(text(&s), off);
        let b = ui.one("Regions of Track 0").bounds;
        ui.click_at(Point::new(b.origin.x + 100., b.origin.y + 40.));
        ui.click_at(Point::new(b.origin.x + 300., b.origin.y + 95.));
        let m = s.model.borrow();
        let points = &m.project.tracks[0].curve(target).unwrap().points;
        let values: Vec<_> = points.iter().map(|point| point.value).collect();
        assert_eq!(values, [1., 0.], "{label}");
        drop(m);
        s.seek(0.);
        assert_eq!(text(&s), on);
        s.seek(1000.);
        assert_eq!(text(&s), off);
        let is_on = |s: &Daw| s.is_on(&s.model.borrow().project.tracks[0], target);
        assert!(!is_on(&s));
        s.seek(0.);
        assert!(is_on(&s));
    }
    // The buttons leave it to the automation.
    let before = s.model.borrow().project.clone();
    s.mix(0, None, None, Some(false));
    s.mix(0, None, None, Some(true));
    s.toggle_insert(target, 0);
    s.edit_send(target, 0, routing::SendEdit::Enable);
    assert_project(&s.model.borrow().project, &before);

    choose(&mut ui, "Room · Send level");
    let level = AutomationTarget::SendLevel(bus);
    s.edit("Draw", |m| {
        let curve = m.project.tracks[0].curve_mut(level).unwrap();
        curve.points = vec![
            AutomationPoint { at: 0, value: 1. },
            AutomationPoint { at: 10, value: 0. },
        ];
        Ok(())
    });
    ui.settle();
    let knob = |s: &Daw| s.send_controls.borrow()[&(target, 0)].gain.get();
    assert_eq!(knob(&s), 1.);
    s.seek(1000.);
    assert_eq!(knob(&s), 0.);
    s.send_gain(target, 0, 0.7);
    assert_eq!(knob(&s), 0.);
    // The lines stay with the send when it goes elsewhere.
    s.choose_send_destination(target, Some(0), 1);
    assert_eq!(shown(&s), AutomationTarget::SendLevel(other));
    let m = s.model.borrow();
    let send = &m.project.tracks[0].routing.sends[0];
    assert_eq!((send.target, send.gain), (other, 0.25));
    assert_eq!(send.automation.level.points.len(), 2);
    drop(m);
    s.edit_send(target, 0, routing::SendEdit::Remove);
    ui.settle();
    assert!(ui.has("Automated value of Track 0"));
}

#[test]
fn a_track_shows_several_lanes_of_automation() {
    use resonara_core::AutomationTarget::{Mute, Pan, Volume};
    let mut p = project();
    let mut more = p.tracks[0].clone();
    more.name = "Last".into();
    p.tracks.push(more);
    let s = Daw::new(p);
    s.panel_visible.set(false);
    let mut ui = Screen::new(&s, WIDE);
    s.toggle_automation();
    ui.settle();
    let row = s.row.get();
    let below = |ui: &Screen| ui.one("Regions of Track 1").bounds.origin.y;
    let first = ui.one("Regions of Track 0").bounds;
    assert_eq!(below(&ui), first.origin.y + row);
    ui.click("Add a lane to Track 0");
    ui.click("Add a lane to Track 0");
    let targets = |s: &Daw, track: usize| {
        let m = s.model.borrow();
        let lanes = m.channels[track].lanes.borrow();
        lanes.iter().map(|lane| lane.target).collect::<Vec<_>>()
    };
    assert_eq!(targets(&s, 0), [Pan, Mute]);
    assert_eq!(below(&ui), first.origin.y + s.track_height(0));
    assert!(s.track_height(0) > row + 100.);
    assert_eq!(s.track_height(1), row);

    // Each lane draws its own line, from its top to its bottom.
    let lane = |ui: &Screen, lane: usize| ui.one(&format!("Lane {lane} of Track 0")).bounds;
    let b = lane(&ui, 1);
    assert_eq!(b.origin.y, first.origin.y + row);
    ui.press(Point::new(b.origin.x + 200., b.origin.y + 20.));
    ui.drag_to(Point::new(b.origin.x + 210., b.origin.y + b.size.height));
    ui.release(Point::new(b.origin.x + 210., b.origin.y + b.size.height));
    let b = lane(&ui, 2);
    ui.click_at(Point::new(b.origin.x + 100., b.origin.y + 10.));
    let values = |s: &Daw, target| -> Vec<f32> {
        let m = s.model.borrow();
        let curve = m.project.tracks[0].curve(target);
        curve.map_or(vec![], |c| c.points.iter().map(|p| p.value).collect())
    };
    assert!(values(&s, Volume).is_empty());
    assert_eq!(values(&s, Pan), [-1.]);
    assert_eq!(values(&s, Mute), [1.]);
    ui.click("Automation of lane 2 of Track 0");
    assert!(!s.is_on(&s.model.borrow().project.tracks[0], Mute));

    // Lanes go with their track, and those of a new one are its own.
    s.move_track(0, 1);
    assert_eq!((targets(&s, 0), targets(&s, 1)), (vec![], vec![Pan, Mute]));
    s.add_track(Some(0));
    assert_eq!((targets(&s, 1), targets(&s, 2)), (vec![], vec![Pan, Mute]));
    s.delete(true);
    s.move_track(1, 0);
    assert_eq!((targets(&s, 0), targets(&s, 1)), (vec![Pan, Mute], vec![]));
    ui.settle();
    // Closing a lane keeps its line, which is found again.
    ui.click("Close lane 1 of Track 0");
    assert_eq!(targets(&s, 0), [Mute]);
    assert_eq!(values(&s, Pan), [-1.]);
    ui.click("Add a lane to Track 0");
    assert_eq!(targets(&s, 0), [Mute, Pan]);
    ui.key(KeyCode::Char('a'));
    assert_eq!(s.track_height(0), s.row.get());
    assert!(ui.all("Lane 1 of Track 0").is_empty());
    ui.key(KeyCode::Char('a'));
    assert_eq!(targets(&s, 0), [Mute, Pan]);
}

#[test]
fn commands_of_the_menu_bar_reach_the_application() {
    use commands::Command;
    let s = Daw::new(project());
    s.choose(0, Some(0));
    s.run_command(Command::MoveTrackDown);
    assert_eq!(s.model.borrow().project.tracks[1].name, "Track 0");
    s.run_command(Command::Undo);
    assert_project(&s.model.borrow().project, &project());
    s.run_command(Command::Editor);
    assert_eq!(s.panel_mode(), lower_panel::PanelTab::Editor);
    s.run_command(Command::Metronome);
    assert!(s.metronome.get());
    s.run_command(Command::DuplicateTrack);
    s.run_command(Command::DeleteTrack);
    assert_eq!(s.model.borrow().project.tracks.len(), 2);
    s.run_command(Command::Help);
    assert!(s.dialog.get() == Dialog::Help);
}

#[test]
fn the_editor_ruler_stays_in_the_region_and_escape_restores_the_playhead() {
    let s = Daw::new(project());
    s.choose(0, Some(0));
    s.show_panel(lower_panel::PanelTab::Editor);
    let mut ui = Screen::new(&s, WIDE);
    let b = ui.one("Editor ruler").bounds;
    let at = |fraction: f32| {
        Point::new(
            b.origin.x + b.size.width * fraction,
            b.origin.y + b.size.height / 2.,
        )
    };
    // The region lasts from 0.2 to 1.2 seconds.
    ui.press(at(0.4));
    assert!((s.playhead.get() - 0.6).abs() < 0.002);
    ui.drag_to(at(1.3));
    assert!((s.playhead.get() - 1.2).abs() < 1e-9);
    ui.key(KeyCode::Escape);
    assert_eq!(s.playhead.get(), 0.);
    ui.release(at(1.3));
    assert_eq!(s.playhead.get(), 0.);
    ui.click_at(at(0.4));
    assert!((s.playhead.get() - 0.6).abs() < 0.002);
    assert_eq!(s.region_editor.selection.get(), Default::default());
    assert_eq!(undo_count(&s), 0);
}

#[test]
fn a_selection_in_the_waveform_is_copied_from_its_menu_and_pasted() {
    let s = Daw::new(project());
    s.choose(0, Some(0));
    s.show_panel(lower_panel::PanelTab::Editor);
    let mut ui = Screen::new(&s, WIDE);
    let b = ui.one("Waveform").bounds;
    let at = |fraction: f32| {
        Point::new(
            b.origin.x + b.size.width * fraction,
            b.origin.y + b.size.height / 2.,
        )
    };
    ui.press(at(0.25));
    ui.drag_to(at(0.5));
    ui.release(at(0.5));
    let range = s.region_editor.selection.get().range();
    assert!((range.len() as i64 - 2000).abs() < 40, "{range:?}");
    ui.menu_at(at(0.3));
    assert_eq!(s.region_editor.selection.get().range(), range);
    let copy = ui
        .nodes()
        .into_iter()
        .find(|n| {
            n.properties.role == AccessibilityRole::MenuItem
                && n.properties.label.starts_with("Copy")
        })
        .expect("a copy item");
    ui.click_at(center(&copy));
    s.seek(2.);
    s.editor_paste();
    let m = s.model.borrow();
    let clips = &m.project.tracks[0].clips;
    assert_eq!((clips.len(), clips[1].start), (2, 16000));
    assert_eq!(clips[1].frames, range.len());
}

#[test]
fn an_insert_that_is_not_installed_is_told_when_playback_starts() {
    let s = Daw::new(project());
    s.add_insert(
        RoutingTarget::Track(0),
        resonara_core::InsertKind::Clap {
            plugin: resonara_core::ClapInsert {
                library: "missing.clap".into(),
                plugin_id: "org.example.missing".into(),
                name: "Missing effect".into(),
                parameters: vec![],
                state: vec![],
            },
        },
    );
    s.play();
    let toasts = s.toasts.get();
    assert!(
        toasts
            .iter()
            .any(|toast| toast.text().contains("are unavailable"))
    );
    s.stop_audio(true);
}

/// A screen with one region from 1 to 3 seconds on its first track, and the
/// point of a time on that track.
fn cut_fixture() -> (Daw, Screen, impl Fn(f64) -> Point) {
    region_fixture(false)
}
fn region_fixture(both: bool) -> (Daw, Screen, impl Fn(f64) -> Point) {
    let mut p = project();
    let rate = u64::from(p.sample_rate);
    let clip = &mut p.tracks[0].clips[0];
    clip.start = rate;
    clip.source_offset = 0;
    clip.frames = 2 * rate as usize;
    clip.samples = Arc::new(vec![[0.1; 2]; clip.frames]);
    clip.edit = Default::default();
    p.tracks[0].clips.truncate(1);
    if both {
        p.tracks[1].clips = p.tracks[0].clips.clone();
    }
    let s = Daw::new(p);
    s.snap.set(false);
    s.view_start.set(0.);
    s.view_span.set(4.);
    s.refresh(true);
    let ui = Screen::new(&s, WIDE);
    let lane = ui.one("Regions of Track 0").bounds;
    let at = move |seconds: f64| {
        Point::new(
            lane.origin.x + (seconds / 4.) as f32 * lane.size.width,
            lane.origin.y + 40.,
        )
    };
    (s, ui, at)
}
fn starts(s: &Daw) -> Vec<f64> {
    let m = s.model.borrow();
    let mut starts: Vec<_> = m.project.tracks[0]
        .clips
        .iter()
        .map(|c| c.start as f64 / f64::from(m.project.sample_rate))
        .collect();
    starts.sort_by(f64::total_cmp);
    starts
}
fn shift() -> KeyModifiers {
    KeyModifiers {
        shift: true,
        ..KeyModifiers::default()
    }
}
fn alt() -> KeyModifiers {
    KeyModifiers {
        alt: true,
        ..KeyModifiers::default()
    }
}

#[test]
fn holding_command_shows_the_cut_and_a_click_splits_there() {
    let (s, mut ui, at) = cut_fixture();
    let playhead = s.playhead.get();
    ui.drag_to(at(2.));
    assert_eq!(s.cut.get(), None);
    ui.send(Event::ModifiersChanged(command()));
    ui.drag_to(at(1.5));
    let (track, seconds) = s.cut.get().expect("the cut is shown");
    assert!(track == 0 && (seconds - 1.5).abs() < 0.01);
    ui.click_at(at(1.5));
    let cut = starts(&s);
    assert!(cut.len() == 2 && (cut[1] - 1.5).abs() < 0.01, "{cut:?}");
    assert_eq!(undo_count(&s), 1);
    assert_eq!(s.playhead.get(), playhead);
    // Outside regions there is nothing to cut.
    ui.drag_to(at(3.5));
    assert_eq!(s.cut.get(), None);
    ui.send(Event::ModifiersChanged(KeyModifiers::default()));
    ui.drag_to(at(2.));
    assert_eq!(s.cut.get(), None);
    ui.click_at(at(2.));
    assert_eq!(starts(&s).len(), 2);
}

#[test]
fn the_scissors_cut_repeatedly_until_escape() {
    let (s, mut ui, at) = cut_fixture();
    ui.key(KeyCode::Char('t'));
    ui.key(KeyCode::Char('i'));
    for seconds in [1.5, 2.5] {
        ui.click_at(at(seconds));
    }
    assert_eq!(starts(&s).len(), 3);
    ui.key(KeyCode::Escape);
    assert_eq!((s.tool.get(), s.cut.get()), (Tool::Pointer, None));
    ui.click_at(at(2.));
    assert_eq!(starts(&s).len(), 3);
}

#[test]
fn a_cut_keeps_playing_and_leaves_the_grid_when_it_misses_the_region() {
    let (s, mut ui, at) = cut_fixture();
    s.snap.set(true);
    s.play();
    let controls = s.model.borrow().audio.as_ref().unwrap().controls.clone();
    let seek = controls.seek.load(Ordering::Relaxed);
    ui.key(KeyCode::Char('t'));
    ui.key(KeyCode::Char('i'));
    // The nearest grid line is the start of the region.
    ui.click_at(at(1.004));
    let cut = starts(&s);
    assert!(cut.len() == 2 && cut[1] > 1. && cut[1] < 1.02, "{cut:?}");
    assert_eq!(controls.seek.load(Ordering::Relaxed), seek);
    assert!(controls.playing.load(Ordering::Relaxed));
}

fn rounded_starts(s: &Daw) -> Vec<f64> {
    starts(s)
        .iter()
        .map(|at| (at * 10.).round() / 10.)
        .collect()
}
fn chosen(s: &Daw) -> Vec<(usize, usize)> {
    let mut chosen = s.model.borrow().chosen();
    chosen.sort();
    chosen
}
/// The fixture with a second region from 1 to 3 seconds, on the next track.
fn group_fixture() -> (Daw, Screen, impl Fn(usize, f64) -> Point) {
    let (s, ui, at) = region_fixture(true);
    let on = move |track: usize, seconds| {
        let p = at(seconds);
        Point::new(p.x, p.y + track as f32 * ROW)
    };
    (s, ui, on)
}

#[test]
fn a_rectangle_selects_the_regions_it_touches() {
    let (s, mut ui, at) = group_fixture();
    ui.press(at(0, 0.5));
    ui.drag_to(at(0, 1.5));
    assert_eq!(chosen(&s), [(0, 0)]);
    ui.drag_to(at(1, 1.5));
    assert_eq!(chosen(&s), [(0, 0), (1, 0)]);
    ui.drag_to(at(1, 0.7));
    assert_eq!(chosen(&s), []);
    ui.drag_to(at(1, 1.5));
    ui.release(at(1, 1.5));
    assert_eq!(chosen(&s), [(0, 0), (1, 0)]);
    assert!(s.marquee.get().is_none());
    assert_eq!((undo_count(&s), s.playhead.get()), (0, 0.));
    // A click beside the regions moves the playhead and selects nothing.
    ui.click_at(at(0, 0.5));
    assert_eq!(chosen(&s), []);
    assert!((s.playhead.get() - 0.5).abs() < 0.02);
    // Escape gives the rectangle up.
    ui.press(at(0, 0.5));
    ui.drag_to(at(0, 1.5));
    ui.key(KeyCode::Escape);
    ui.release(at(0, 1.5));
    assert_eq!(chosen(&s), []);
}

#[test]
fn shift_adds_and_removes_regions_and_a_click_chooses_one() {
    let (s, mut ui, at) = group_fixture();
    ui.click_at(at(0, 2.));
    ui.send(Event::ModifiersChanged(shift()));
    ui.click_at(at(1, 2.));
    assert_eq!(chosen(&s), [(0, 0), (1, 0)]);
    ui.click_at(at(1, 2.));
    assert_eq!(chosen(&s), [(0, 0)]);
    ui.click_at(at(1, 2.));
    ui.send(Event::ModifiersChanged(KeyModifiers::default()));
    ui.click_at(at(1, 2.));
    assert_eq!(chosen(&s), [(1, 0)]);
}

#[test]
fn a_group_is_moved_copied_repeated_and_deleted() {
    let (s, mut ui, at) = group_fixture();
    ui.chord(KeyCode::Char('a'), command());
    ui.press(at(0, 2.));
    ui.drag_to(at(0, 2.5));
    ui.release(at(0, 2.5));
    assert_eq!(rounded_starts(&s), [1.5]);
    assert_eq!(chosen(&s), [(0, 0), (1, 0)]);
    assert_eq!(undo_count(&s), 1);
    s.undo(false);
    // The same with Option leaves the regions where they were.
    ui.chord(KeyCode::Char('a'), command());
    ui.press(at(0, 2.));
    ui.send(Event::ModifiersChanged(alt()));
    ui.drag_to(at(0, 2.5));
    ui.release(at(0, 2.5));
    ui.send(Event::ModifiersChanged(KeyModifiers::default()));
    assert_eq!(rounded_starts(&s), [1., 1.5]);
    assert_eq!(s.model.borrow().project.tracks[1].clips.len(), 2);
    s.undo(false);
    ui.chord(KeyCode::Char('a'), command());
    ui.chord(KeyCode::Char('r'), command());
    assert_eq!(rounded_starts(&s), [1., 3.]);
    assert_eq!(chosen(&s).len(), 2);
    ui.key(KeyCode::Delete);
    assert_eq!(rounded_starts(&s), [1.]);
    assert_eq!(s.model.borrow().project.tracks[1].clips.len(), 1);
    ui.chord(KeyCode::Char('a'), command());
    ui.chord(KeyCode::Char('c'), command());
    s.choose(0, None);
    s.seek(3.5);
    ui.chord(KeyCode::Char('v'), command());
    assert_eq!(rounded_starts(&s), [1., 3.5]);
    assert_eq!(s.model.borrow().project.tracks[1].clips.len(), 2);
}

#[test]
fn a_region_goes_to_another_track_and_escape_brings_it_back() {
    let (s, mut ui, at) = cut_fixture();
    let before = Daw::snapshot(&s.model.borrow());
    let count = |s: &Daw, track: usize| s.model.borrow().project.tracks[track].clips.len();
    let (first, second) = (count(&s, 0), count(&s, 1));
    let mut below = at(2.);
    below.y += ROW;
    ui.press(at(2.));
    ui.drag_to(below);
    assert_eq!((count(&s, 0), count(&s, 1)), (first - 1, second + 1));
    ui.key(KeyCode::Escape);
    ui.release(below);
    assert_project(&s.model.borrow().project, &before.project);
    ui.press(at(2.));
    ui.drag_to(below);
    ui.release(below);
    assert_eq!((count(&s, 0), count(&s, 1)), (first - 1, second + 1));
    assert_eq!((s.model.borrow().selected, undo_count(&s)), (1, 1));
}

#[test]
fn the_tools_are_chosen_with_letters_and_menus() {
    let (s, mut ui, at) = cut_fixture();
    ui.key(KeyCode::Char('t'));
    assert_eq!(s.tool_menu.get(), Some(false));
    ui.key(KeyCode::Char('e'));
    assert_eq!((s.tool.get(), s.tool_menu.get()), (Tool::Eraser, None));
    ui.click_at(at(2.));
    assert!(starts(&s).is_empty());
    s.undo(false);
    ui.settle();
    // A notice has Escape while it is shown.
    s.toasts.set(vec![]);
    ui.settle();
    ui.key(KeyCode::Escape);
    assert_eq!(s.tool.get(), Tool::Pointer);
    ui.click("Command-click tool");
    assert_eq!(s.tool_menu.get(), Some(true));
    ui.click("Eraser");
    assert_eq!(s.command_tool.get(), Tool::Eraser);
    ui.send(Event::ModifiersChanged(command()));
    ui.click_at(at(2.));
    assert!(starts(&s).is_empty());
}

#[test]
fn a_higher_mixer_shows_more_of_its_controls_at_the_same_size() {
    let s = Daw::new(project());
    let mut ui = Screen::new(&s, WIDE);
    let mut seen = vec![];
    for (fraction, shown) in [(0.05, true), (0.95, false)] {
        s.panel_fraction.set(fraction);
        ui.settle();
        let edge = WIDE.height - s.pane_height();
        let bounds = [
            "Gain of Track 1",
            "Add an insert to Track 1",
            "Output of Track 1",
        ]
        .map(|label| ui.last(label).bounds);
        assert_eq!(bounds[1].origin.y > edge, shown, "{bounds:?} {edge}");
        seen.push(bounds);
    }
    for (one, other) in seen[0].iter().zip(&seen[1]) {
        assert_eq!(one.size, other.size);
        assert!((one.origin.y - other.origin.y).abs() < 0.01);
    }
    assert_eq!(seen[0][0].size.height, theme::FADER_HEIGHT);
    // A hidden control does not take clicks above the pane.
    let hidden = seen[1][1];
    ui.click_at(Point::new(hidden.origin.x + 10., hidden.origin.y + 5.));
    assert!(s.dialog.get() == Dialog::None);
    // It can be scrolled to.
    let output = seen[1][2];
    ui.send(Event::Mouse(MouseEvent::Wheel {
        delta_x: 0.,
        delta_y: 1000.,
        x: output.origin.x + 5.,
        y: WIDE.height - s.pane_height() + 60.,
        phase: scarlet_ui::event::WheelPhase::Moved,
        source: scarlet_ui::event::ScrollSource::Trackpad,
    }));
    ui.settle();
    let insert = ui.last("Add an insert to Track 1").bounds;
    assert!(insert.origin.y > WIDE.height - s.pane_height());
    // A larger window gives its room to the arrangement.
    let height = s.pane_height();
    s.sync_content_size(Size::new(WIDE.width, WIDE.height + 200.));
    ui.settle();
    assert!((s.pane_height() - height).abs() < 2.);
}

#[test]
fn the_window_of_the_mixer_has_every_channel_and_its_own_menus() {
    let s = Daw::new(project());
    let size = super::mixer::WINDOW;
    let mut ui = Screen::showing(
        super::mixer::MixerWindow(s.at(super::mixer::Place::Window)),
        size,
    );
    ui.settle();
    for label in ["Gain of Track 0", "Gain of Track 1", "Master gain"] {
        let fader = ui.one(label).bounds;
        assert_eq!(fader.size.height, theme::FADER_HEIGHT);
        assert!(fader.origin.y + fader.size.height < size.height);
    }
    ui.click("Add an insert to Track 1");
    ui.click("Delay");
    assert_eq!(s.model.borrow().project.tracks[1].routing.inserts.len(), 1);
    ui.key(KeyCode::Escape);
    ui.click("Mute Track 1");
    assert!(s.model.borrow().project.tracks[1].mute);
}

#[test]
fn the_lower_pane_keeps_its_height_between_its_tabs() {
    let s = Daw::new(project());
    s.choose(0, Some(0));
    let mut ui = Screen::new(&s, WIDE);
    for fraction in [0., 0.4, 1.] {
        s.panel_fraction.set(fraction);
        ui.settle();
        let mixer = s.arrangement_size.get();
        ui.key(KeyCode::Char('e'));
        ui.settle();
        assert_eq!(s.panel_mode(), lower_panel::PanelTab::Editor);
        assert_eq!(s.arrangement_size.get(), mixer);
        ui.key(KeyCode::Char('x'));
        ui.settle();
        assert_eq!(s.panel_mode(), lower_panel::PanelTab::Mixer);
    }
}

#[test]
fn the_cycle_is_drawn_switched_and_played() {
    let (s, mut ui, _) = cut_fixture();
    let strip = ui.one("Ruler").bounds;
    let at = |seconds: f64| {
        Point::new(
            strip.origin.x + (seconds / 4.) as f32 * strip.size.width,
            strip.origin.y + 7.,
        )
    };
    let shown = |s: &Daw| {
        let p = &s.model.borrow().project;
        p.cycle.map(|c| {
            let tenth = |f: u64| (f as f64 / f64::from(p.sample_rate) * 10.).round() / 10.;
            (tenth(c.start), tenth(c.end), c.enabled)
        })
    };
    ui.press(at(1.));
    ui.drag_to(at(2.));
    assert_eq!(shown(&s), None);
    ui.release(at(2.));
    assert_eq!(shown(&s), Some((1., 2., true)));
    // Its end, its place, and a click.
    ui.press(at(2.));
    ui.drag_to(at(1.5));
    ui.release(at(1.5));
    ui.press(at(1.2));
    ui.drag_to(at(2.2));
    ui.release(at(2.2));
    assert_eq!(shown(&s), Some((2., 2.5, true)));
    ui.click_at(at(2.2));
    assert_eq!(shown(&s), Some((2., 2.5, false)));
    ui.key(KeyCode::Char('c'));
    assert_eq!(shown(&s), Some((2., 2.5, true)));
    assert_eq!(undo_count(&s), 5);
    s.seek(2.4);
    s.play();
    {
        let m = s.model.borrow();
        let audio = m.audio.as_ref().unwrap();
        audio.render(m.project.sample_rate as usize / 5);
        let position = audio.controls.position.load(Ordering::Relaxed) as f64;
        let seconds = position / f64::from(m.project.sample_rate);
        assert!((seconds - 2.1).abs() < 0.02, "{seconds}");
    }
}

#[test]
fn gestures_and_the_wheel_zoom_around_the_pointer() {
    use scarlet_ui::event::{ScrollSource, WheelPhase};
    let (s, mut ui, at) = cut_fixture();
    let under = |s: &Daw| s.view_start.get() + s.view_span.get() * 0.5;
    ui.drag_to(at(2.));
    s.pinch(2., false);
    assert!((s.view_span.get() - 2.).abs() < 1e-9);
    assert!((under(&s) - 2.).abs() < 0.01);
    s.pinch(2., true);
    assert_eq!(s.row.get(), ROW * 2.);
    ui.settle();
    assert_eq!(ui.one("Regions of Track 0").bounds.size.height, ROW * 2.);
    let wheel = |ui: &mut Screen, modifiers, delta_y| {
        ui.send(Event::ModifiersChanged(modifiers));
        let p = at(2.);
        ui.send(Event::Mouse(MouseEvent::Wheel {
            delta_x: 0.,
            delta_y,
            x: p.x,
            y: p.y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Wheel,
        }));
    };
    wheel(&mut ui, command(), 240.);
    assert!((s.view_span.get() - 1.).abs() < 1e-9);
    wheel(&mut ui, alt(), -240.);
    assert_eq!(s.row.get(), ROW);
    wheel(&mut ui, KeyModifiers::default(), 60.);
    assert!((s.view_span.get() - 1.).abs() < 1e-9);
    // Two fingers twice: to the region, and back to everything.
    s.choose(0, Some(0));
    s.smart_zoom();
    assert!((s.view_span.get() - 2.2).abs() < 1e-9);
    s.smart_zoom();
    assert_eq!(s.view_start.get(), 0.);
    // Beside the timeline nothing happens.
    ui.drag_to(Point::new(5., 5.));
    let span = s.view_span.get();
    s.pinch(2., false);
    assert_eq!(s.view_span.get(), span);
}

#[test]
fn a_moved_divider_has_its_panes_in_place_in_the_same_frame() {
    for editor in [false, true] {
        let s = Daw::new(project());
        s.choose(0, Some(0));
        let mut ui = Screen::new(&s, WIDE);
        if editor {
            ui.key(KeyCode::Char('e'));
        }
        let places = |ui: &Screen| {
            ui.nodes()
                .into_iter()
                .map(|n| {
                    let b = n.bounds;
                    let edges = [b.origin.x, b.origin.y, b.size.width, b.size.height];
                    (n.properties.label, edges.map(f32::round))
                })
                .collect::<Vec<_>>()
        };
        let shares = |s: &Daw| {
            [&s.panel_fraction, &s.inspector_split, &s.inspector_fraction].map(|share| share.get())
        };
        let fader = |ui: &Screen| ui.first("Gain of Track 0").bounds;
        let bottom = fader(&ui).origin.y;
        let side = WIDE.width - GAP - s.arrangement_size.get().width - GAP / 2.;
        let lower = WIDE.height - s.pane_height() - GAP * 1.5;
        let strips = WIDE.height - GAP * 1.5 - s.inspector_strips_height(RoutingTarget::Track(0));
        for (start, down) in [
            (Point::new(WIDE.width * 0.6, lower), true),
            (Point::new(fader(&ui).origin.x, strips), true),
            (Point::new(side, 300.), false),
        ] {
            let before = shares(&s);
            ui.press(start);
            for step in [-12., -55., -31., 20., 38.] {
                let (x, y) = if down {
                    (start.x, start.y + step)
                } else {
                    (start.x - step, start.y)
                };
                ui.pipeline
                    .handle_event(&Event::Mouse(MouseEvent::Moved { x, y }));
                let _ = ui.pipeline.render();
                let first = places(&ui);
                assert_ne!(shares(&s), before, "{start:?} is not on a divider");
                assert_eq!(fader(&ui).origin.y, bottom);
                for _ in 0..3 {
                    let _ = ui.pipeline.render();
                }
                for (now, later) in first.iter().zip(&places(&ui)) {
                    assert_eq!(now, later, "{start:?} {step}");
                }
            }
            ui.release(start);
        }
    }
}
