//! The arrangement: its tools, the ruler and a row for each track, with the
//! header of the track beside its regions.
use super::commands::TrackDrag;
use super::selection::{cycle_bar, marquee_shade};
use super::*;
use crate::theme::{self, CYCLE, HEADER, RULER};
use crate::timeline::TickKind;
use crate::widgets::lit;

/// Height of the tool strip above the ruler.
pub(super) const TOOLS: f32 = 36.;

/// A vertical line at `position` seconds in a view of `span` seconds from
/// `start`, drawn again as the playhead moves.
pub(super) fn playhead(
    position: State<f64>,
    start: f64,
    span: f64,
    marker: bool,
) -> impl View + Clone {
    let at = position.clone();
    Drawing::new(move |ctx, size| {
        let x = ((at.get() - start) / span) as f32 * size.width;
        if x < 0. || x >= size.width {
            return;
        }
        let palette = ColorPalette::current();
        let color = palette.primary();
        if marker {
            let top = size.height - 9.;
            ctx.fill_path(
                &[
                    Point::new(x - 5., top),
                    Point::new(x + 5., top),
                    Point::new(x, size.height),
                ],
                color,
            );
        } else {
            ctx.fill_rect(Rect::from_xywh(x - 0.75, 0., 1.5, size.height), color);
        }
    })
    .redraw_on(&position)
    .accessibility_hidden(true)
}

/// Where a click would cut a region of a track.
fn cut_line(
    cut: State<Option<(usize, f64)>>,
    index: usize,
    start: f64,
    span: f64,
) -> impl View + Clone {
    let at = cut.clone();
    Drawing::new(move |ctx, size| {
        let Some((_, seconds)) = at.get().filter(|(track, _)| *track == index) else {
            return;
        };
        let x = ((seconds - start) / span) as f32 * size.width;
        let ink = ColorPalette::current().text_primary();
        let mut y = 0.;
        while y < size.height {
            ctx.fill_rect(Rect::from_xywh(x - 0.75, y, 1.5, 5.), ink);
            y += 8.;
        }
        for (edge, inside) in [(0., 7.), (size.height, size.height - 7.)] {
            let mark = [
                Point::new(x - 5., edge),
                Point::new(x + 5., edge),
                Point::new(x, inside),
            ];
            ctx.fill_path(&mark, ink);
        }
    })
    .redraw_on(&cut)
    .accessibility_hidden(true)
}

impl Daw {
    fn snap_caption(&self) -> String {
        if self.snap.get() {
            format!(
                "Snap {}",
                self.snap_grid_for(&self.model.borrow().project).caption
            )
        } else {
            "Snap off".into()
        }
    }

    fn arrange_tools(&self) -> AnyView {
        let snap = self.clone();
        let follow = self.clone();
        let automation = self.clone();
        let start = self.view_start.get();
        let span = self.view_span.get();
        AnyView::new(
            row! {
                self.tool_button(false),
                self.tool_button(true),
                self.tool(Icon::Cut, "Split at the playhead · Cmd+T", |s| s.split()),
                lit::switch_text(&self.snap_caption(), self.snap.get(), move || {
                    snap.snap.set(!snap.snap.get())
                })
                .help("Snap to the grid of the display: notes and bars, 100 ms or one sample"),
                lit::tinted_text(
                    "Automation",
                    self.automation_shown.get(),
                    SystemColor::Green,
                    move || automation.toggle_automation(),
                )
                .help("Draw values of the mixer and of plug-ins along the tracks · A"),
                Spacer::new(),
                self.tool(Icon::ChevronLeft, "Scroll left", |s| {
                    s.scroll_timeline(-s.view_span.get() * 0.5)
                }),
                theme::digits(
                    format!("{} – {}", theme::time(start), theme::time(start + span)),
                    11.
                )
                .tone(TextTone::Secondary),
                self.tool(Icon::ChevronRight, "Scroll right", |s| {
                    s.scroll_timeline(s.view_span.get() * 0.5)
                }),
                lit::switch_text("Follow", self.follow_playhead.get(), move || {
                    follow.toggle_follow()
                })
                .help("Scroll to keep the playhead in view"),
                self.tool(Icon::ZoomOut, "Zoom out · −", |s| s.zoom(2.)),
                self.tool(Icon::ZoomIn, "Zoom in · +", |s| s.zoom(0.5)),
                self.tool_text("Fit", "Fit the project to the timeline · F", |s| s.fit())
            }
            .spacing(6.)
            .padding_insets(EdgeInsets::new(8., 0., 8., 0.))
            .frame_height(TOOLS),
        )
    }

    fn ruler_marks(&self, width: f32) -> AnyView {
        let start = self.view_start.get();
        let span = self.view_span.get();
        let m = self.model.borrow();
        let format = self.time_format.get();
        let grid = timeline::ruler_grid(
            format,
            start,
            span,
            width,
            m.project.tempo,
            m.project.sample_rate,
            m.project.time_signature,
        );
        let ticks = grid.ticks;
        let marks = Drawing::new(move |ctx, size| {
            let palette = ColorPalette::current();
            for tick in &ticks {
                let x = ((tick.seconds - start) / span) as f32 * size.width;
                if x < 0. || x >= size.width {
                    continue;
                }
                let length = tick.kind.length().min(size.height);
                let color = if matches!(tick.kind, TickKind::Bar | TickKind::Major) {
                    palette.text_secondary()
                } else {
                    palette.divider()
                };
                ctx.fill_rect(Rect::from_xywh(x, size.height - length, 1., length), color);
            }
        })
        .accessibility_hidden(true);
        let mut layers: Vec<Box<dyn View>> = vec![
            Box::new(
                cycle_bar(self.cycle.clone(), start, span, m.project.sample_rate)
                    .frame(width, RULER),
            ),
            Box::new(marks.frame(width, RULER)),
        ];
        let step = grid.label_step;
        let first = (start / step).floor() as i64;
        for i in first..=first + 12 {
            let seconds = i as f64 * step;
            let x = ((seconds - start) / span) as f32 * width;
            if x >= 0. && x < width - 85. {
                layers.push(Box::new(
                    theme::digits(
                        format.tick(
                            seconds,
                            m.project.tempo,
                            m.project.sample_rate,
                            m.project.time_signature,
                        ),
                        10.,
                    )
                    .tone(TextTone::Secondary)
                    .alignment(Alignment::Leading)
                    .frame(90., 14.)
                    .offset(x + 4., CYCLE),
                ));
            }
        }
        layers.push(Box::new(
            playhead(self.playhead.clone(), start, span, true).frame(width, RULER),
        ));
        let s = self.clone();
        AnyView::new(
            ZStack::new(layers)
                .alignment(Alignment::TopLeading)
                .frame(width, RULER)
                .clip()
                .on_drag_gesture(
                    DragGesture::new().minimum_distance(0.),
                    move |drag| {
                        let cycling = s.cycle_drag.get().is_some();
                        match drag.phase {
                            GesturePhase::Started if drag.start.y < CYCLE => {
                                s.cycle_press(drag.start.x);
                                s.cycle_move(drag.location.x);
                            }
                            GesturePhase::Started => {
                                s.region_editor.ruler_bounds.set(None);
                                s.ruler_press(drag.location.x, start, span, drag.size.width);
                            }
                            GesturePhase::Moved if cycling => s.cycle_move(drag.location.x),
                            GesturePhase::Moved => {
                                s.ruler_move(drag.location.x);
                            }
                            GesturePhase::Ended if cycling => s.cycle_release(),
                            GesturePhase::Ended => {
                                s.ruler_release(drag.location.x);
                            }
                            _ => {
                                s.cancel_cycle_drag();
                                s.cancel_ruler_drag();
                            }
                        }
                    },
                )
                .accessibility_label("Ruler")
                .help("Above: drag to set the cycle, click it to switch it · C. Below: move the playhead"),
        )
    }

    pub(super) fn ruler_row(&self, width: f32) -> AnyView {
        let count = self.model.borrow().project.tracks.len();
        AnyView::new(
            row! {
                row! {
                    theme::section_title("Tracks"),
                    theme::caption(format!("{count}")),
                    Spacer::new(),
                    self.tool(Icon::Plus, "Add an empty audio track", |s| {
                        let after = (!s.model.borrow().project.tracks.is_empty())
                            .then_some(s.model.borrow().selected);
                        s.add_track(after);
                    })
                }
                .spacing(6.)
                .padding_insets(EdgeInsets::new(12., 0., 6., 0.))
                .frame(HEADER, RULER),
                self.ruler_marks(width)
            }
            .spacing(0.)
            .frame_height(RULER),
        )
    }

    fn source_kind(track: &resonara_core::Track) -> &'static str {
        if track.clips.is_empty() {
            "Audio"
        } else if track.clips.iter().all(|c| c.source_channels == 1) {
            "Mono"
        } else if track.clips.iter().all(|c| c.source_channels == 2) {
            "Stereo"
        } else {
            "Mixed"
        }
    }

    fn track_menu(&self, index: usize) -> Menu {
        let add = self.clone();
        let duplicate = self.clone();
        let delete = self.clone();
        let act = move |s: &Self, action: workbench::TrackAction| {
            s.open_track_menu(Some(index), Point::ZERO);
            s.track_menu_action(action);
        };
        let act2 = act.clone();
        let act3 = act.clone();
        let (up, down) = (self.clone(), self.clone());
        let count = self.model.borrow().project.tracks.len();
        Menu::new(vec![
            MenuItemContent::new("Add audio track")
                .callback(move || act(&add, workbench::TrackAction::Add)),
            MenuItemContent::new("Duplicate track")
                .shortcut("⌘D")
                .callback(move || act2(&duplicate, workbench::TrackAction::Duplicate)),
            MenuItemContent::separator(),
            MenuItemContent::new("Move up")
                .enabled(index > 0)
                .callback(move || up.move_track(index, index.saturating_sub(1))),
            MenuItemContent::new("Move down")
                .enabled(index + 1 < count)
                .callback(move || down.move_track(index, index + 1)),
            MenuItemContent::separator(),
            MenuItemContent::new("Delete track")
                .callback(move || act3(&delete, workbench::TrackAction::Delete)),
        ])
    }

    fn track_header(&self, index: usize) -> AnyView {
        let m = self.model.borrow();
        let t = &m.project.tracks[index];
        let c = &m.channels[index];
        let selected = index == m.selected && m.selected_bus.is_none();
        let select = self.clone();
        let mute = self.clone();
        let solo = self.clone();
        let gain = self.clone();
        let fill: AdaptiveColor = if selected {
            theme::selection()
        } else {
            Color::CLEAR.into()
        };
        let level = AnyView::new(
            row! {
                Slider::new(c.gain_normalized.clone())
                    .min(0.)
                    .max(1.)
                    .dragging_state(c.dragging_gain.clone())
                    .on_change(move |v| gain.mix_normalized(index, v))
                    .tint(SystemColor::TextSecondary)
                    .frame_width(72.)
                    .accessibility_label(format!("Level of {}", t.name))
                    .accessibility_value(c.gain_text.get()),
                Text::from_state(c.gain_text.clone())
                    .font_size(10.)
                    .monospaced_digits()
                    .tone(TextTone::Secondary)
                    .alignment(Alignment::Trailing)
                    .frame(48., 22.)
            }
            .spacing(5.),
        );
        let muted = self.is_on(t, resonara_core::AutomationTarget::Mute);
        let soloed = self.is_on(t, resonara_core::AutomationTarget::Solo);
        let mut rows: Vec<Box<dyn View>> = vec![
            Box::new(
                row! {
                    theme::digits(format!("{:02}", index + 1), 11.).tone(TextTone::Secondary),
                    Text::new(theme::elide(&t.name, 20)).font_size(12.).bold(),
                    Spacer::new(),
                    theme::caption(Self::source_kind(t)).font_size(10.)
                }
                .spacing(6.),
            ),
            Box::new(
                row! {
                    lit::lit_text("M", muted, SystemColor::Orange, move || {
                        mute.mix(index, None, None, Some(false))
                    })
                    .frame(26., 22.)
                    .help("Mute · M")
                    .accessibility_label(format!("Mute {}", t.name)),
                    lit::lit_text("S", soloed, SystemColor::Yellow, move || {
                        solo.mix(index, None, None, Some(true))
                    })
                    .frame(26., 22.)
                    .help("Solo")
                    .accessibility_label(format!("Solo {}", t.name)),
                    level
                }
                .spacing(5.),
            ),
        ];
        if self.automation_shown.get() {
            rows.push(Box::new(self.automation_controls(index, 0)));
        }
        AnyView::new(
            row! {
                Rectangle::new().fill(theme::track_color(index)).frame(3., self.row.get() - 12.),
                VStack::new(rows)
                .spacing(if self.automation_shown.get() { 6. } else { 8. })
                    .alignment(Alignment::Leading)
                .padding_insets(EdgeInsets::new(9., 0., 10., 0.))
            }
            .spacing(0.)
            .padding_insets(EdgeInsets::new(6., 0., 0., 0.))
            .frame(HEADER, self.row.get())
            .background(fill)
            .on_click(move || select.choose(index, None))
            .context_menu(self.track_menu(index))
            .draggable(TrackDrag(index)),
        )
    }

    fn track_lane(&self, index: usize, width: f32) -> AnyView {
        let m = self.model.borrow();
        let t = &m.project.tracks[index];
        let c = &m.channels[index];
        let group = m.chosen();
        let start = self.view_start.get();
        let span = self.view_span.get();
        let mut layers: Vec<Box<dyn View>> = vec![
            Box::new(SgfxCanvas::from_state(
                c.canvas,
                width,
                self.row.get(),
                c.frame.clone(),
            )),
            Box::new(
                playhead(self.playhead.clone(), start, span, false).frame(width, self.row.get()),
            ),
        ];
        for (ci, clip) in t.clips.iter().enumerate() {
            let Some(projection) =
                wave::project_clip(clip, width, start, span, m.project.sample_rate)
            else {
                continue;
            };
            let visible = (projection.right - projection.left - 12.).max(0.);
            if visible > 40. {
                let chosen = group.contains(&(index, ci));
                let name = Text::new(t.name.clone()).font_size(11.);
                let name = if chosen { name.bold() } else { name };
                layers.push(Box::new(
                    name.color(SystemColor::Text)
                        .alignment(Alignment::Leading)
                        .frame(visible, 16.)
                        .clip()
                        .offset(projection.left + 6., 7.),
                ));
            }
            if clip.source_channels == 2 && visible > 24. {
                for lane in wave::lanes(clip.source_channels, self.row.get()) {
                    layers.push(Box::new(
                        Text::new(if lane.channel == 0 { "L" } else { "R" })
                            .font_size(8.)
                            .color(SystemColor::TextSecondary)
                            .frame(8., 10.)
                            .offset(projection.left + 4., lane.top),
                    ));
                }
            }
        }
        layers.push(Box::new(
            marquee_shade(self.marquee.clone(), index, start, span).frame(width, self.row.get()),
        ));
        layers.push(Box::new(
            cut_line(self.cut.clone(), index, start, span).frame(width, self.row.get()),
        ));
        let automating = self.automation_shown.get();
        if automating {
            layers.extend(self.automation_layers(index, 0, width));
        }
        let hover = self.clone();
        let zoom = self.clone();
        let menu = self.clone();
        layers.push(Box::new(PointerWatch::layer(
            Size::new(width, self.row.get()),
            move |at, up, modifiers| zoom.wheel_zoom(at.x, up, modifiers),
            move |at| menu.menu_press(index, at.x),
        )));
        let s = self.clone();
        AnyView::new(
            ZStack::new(layers)
                .alignment(Alignment::TopLeading)
                .frame(width, self.row.get())
                .clip()
                .on_pointer_hover(move |phase| match phase {
                    HoverPhase::Active(at) if !automating => {
                        hover.hover_lane(Some((index, at.position.x)), at.modifiers)
                    }
                    _ => hover.hover_lane(None, Default::default()),
                })
                .on_drag_gesture(
                    DragGesture::new().minimum_distance(0.),
                    move |drag| match drag.phase {
                        GesturePhase::Started => {
                            let clicks = drag.click_count as u32;
                            if automating {
                                s.point_press(index, 0, drag.start, clicks, drag.modifiers);
                                return;
                            }
                            s.lane_press(index, drag.start, clicks, drag.modifiers);
                            if drag.location != drag.start {
                                s.lane_move(drag.location, drag.modifiers);
                            }
                        }
                        GesturePhase::Moved => {
                            if !s.point_move(drag.location) {
                                s.lane_move(drag.location, drag.modifiers);
                            }
                        }
                        GesturePhase::Ended => {
                            if !s.point_release() {
                                s.lane_release();
                            }
                        }
                        _ => {
                            s.cancel_point_drag();
                            s.cancel_marquee();
                            s.cancel_drag();
                        }
                    },
                )
                .context_menu(if automating {
                    self.automation_menu(index, 0)
                } else {
                    self.region_menu()
                })
                .accessibility_label(format!("Regions of {}", t.name)),
        )
    }

    pub(super) fn track_row(&self, index: usize) -> AnyView {
        if index >= self.model.borrow().project.tracks.len() {
            return AnyView::new(Spacer::new().frame(1., self.row.get()));
        }
        let width = self.timeline_width();
        let height = self.track_height(index);
        let mut rows: Vec<Box<dyn View>> = vec![Box::new(
            row! { self.track_header(index), self.track_lane(index, width) }.spacing(0.),
        )];
        for lane in self.shown_lanes(index) {
            rows.push(Box::new(self.lane_row(index, lane, width)));
        }
        let (moved, over) = (self.clone(), self.clone());
        // Where a dragged track would go.
        let mark = if self.track_over.get() == Some(index) {
            Rectangle::new()
                .fill(SystemColor::Primary.with_opacity(0.12))
                .frame(HEADER + width, height)
        } else {
            Rectangle::new().fill(Color::CLEAR).frame(0., 0.)
        };
        AnyView::new(
            ZStack::new(vec![
                Box::new(VStack::new(rows).spacing(0.).alignment(Alignment::Leading))
                    as Box<dyn View>,
                Box::new(mark),
            ])
            .alignment(Alignment::TopLeading)
            .frame(HEADER + width, height)
            .drop_destination(move |track: TrackDrag, _| {
                moved.track_over.set(None);
                moved.move_track(track.0, index);
            })
            .accepts(move |track| track.0 != index)
            .on_targeted(move |on| {
                if on {
                    over.track_over.set(Some(index));
                } else if over.track_over.get() == Some(index) {
                    over.track_over.set(None);
                }
            }),
        )
    }

    fn empty_arrangement(&self, width: f32, height: f32) -> AnyView {
        let import = self.clone();
        let add = self.clone();
        AnyView::new(
            vstack! {
                IconView::new(Icon::FileMusic)
                    .size(IconSize::Large)
                    .color(SystemColor::TextTertiary),
                Text::new("Drop audio files here").font_size(20.).bold(),
                theme::caption("WAV, MP3, FLAC, AIFF, OGG, M4A, AAC or CAF · each file becomes a track"),
                row! {
                    Button::new("Import audio…")
                        .background_color(SystemColor::Primary)
                        .text_color(Color::WHITE)
                        .enabled(!self.busy())
                        .on_click(move || import.open_dialog(FileAction::Import))
                        .help("Import an audio file · Ctrl/Cmd+I"),
                    Button::new("Add empty track")
                        .enabled(!self.busy())
                        .on_click(move || add.add_track(None))
                }
                .spacing(8.)
            }
            .spacing(12.)
            .alignment(Alignment::Center)
            .frame(width, height),
        )
    }

    pub(super) fn arrangement(&self) -> AnyView {
        let size = self.arrangement_size.get();
        let width = self.timeline_width();
        let count = self.model.borrow().project.tracks.len();
        let rows_height = (size.height - TOOLS - RULER - 1.).max(100.);
        let content = if count == 0 {
            self.empty_arrangement(size.width, rows_height)
        } else {
            let rows = self.clone();
            let row = self.row.get();
            let total: f32 = (0..count).map(|track| self.track_height(track)).sum();
            let build = move |i| rows.track_row(i);
            // Tracks with lanes under them are higher than the others.
            let stack = if self.automation_shown.get() {
                LazyVStack::fitting(count, row, build)
            } else {
                LazyVStack::new(count, row, build)
            };
            AnyView::new(
                ScrollView::new(stack)
                    .vertical()
                    .content_size(HEADER + width, total)
                    .frame(size.width, rows_height),
            )
        };
        let layout = AnyView::new(
            vstack! {
                self.arrange_tools(),
                Rectangle::new().fill(SystemColor::Divider).frame_height(1.),
                self.ruler_row(width),
                content
            }
            .spacing(0.)
            .alignment(Alignment::TopLeading),
        );
        let wheel = self.clone();
        let (dropped, accepts, over) = (self.clone(), self.clone(), self.clone());
        let edge: AdaptiveColor = if self.files_over.get() {
            SystemColor::Primary.into()
        } else {
            Color::CLEAR.into()
        };
        let resize = self.clone();
        AnyView::new(
            PointerWatch::wheel(layout, move |dx| wheel.scroll_wheel(dx))
                .on_pointer_hover(keep_place(Area::Timeline, self.pointer.clone()))
                .frame(f32::INFINITY, f32::INFINITY)
                .border_rounded(edge, 2., theme::PANEL_RADIUS)
                .drop_destination(move |files: DroppedFiles, _| {
                    dropped.files_over.set(false);
                    dropped.drop_files(&files);
                })
                .accepts(move |files| accepts.takes_files(files))
                .on_targeted(move |on| over.files_over.set(on))
                .on_geometry_change(
                    |g| g.size(),
                    move |size| {
                        let old = resize.arrangement_size.get();
                        if (old.width - size.width).abs() > 1.
                            || (old.height - size.height).abs() > 1.
                        {
                            resize.arrangement_size.set(size);
                            if resize.panel_visible.get() {
                                let full = (resize.workspace_height() - theme::GAP).max(1.);
                                let share = size.height / full;
                                let resized = resize.panel_basis.replace(full) != full;
                                // Only a moved divider is kept; until then the pane
                                // has its first height in every window.
                                if !resized && (share - resize.pane_split()).abs() * full > 3. {
                                    resize.panel_fraction.set(share.clamp(0.1, 0.9));
                                }
                            }
                            resize.refresh(true);
                        }
                    },
                ),
        )
    }
}
