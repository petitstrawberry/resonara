//! The inspector: the name and signal path of the selected channel above its
//! fader, over the full height of the work area.
use super::*;
use crate::theme;
use resonara_core::Destination;

/// Height of the controls below the fader of the inspector, and above it.
const CONTROL_OVERHEAD: f32 = 118.;

impl Daw {
    fn rename_selected(&self, target: RoutingTarget, name: &str) {
        let value = self.track_name.get();
        let value = value.trim();
        if value == name {
            return;
        }
        self.edit("Rename channel", |m| {
            if value.is_empty() {
                return Err("Channel name cannot be empty".into());
            }
            match target {
                RoutingTarget::Track(i) => {
                    m.project
                        .tracks
                        .get_mut(i)
                        .ok_or("Track no longer exists")?
                        .name = value.into()
                }
                RoutingTarget::Bus(id) => {
                    m.project.bus_mut(id).ok_or("Aux no longer exists")?.name = value.into()
                }
            }
            Ok(())
        });
    }

    fn aux_options(&self, id: BusId) -> AnyView {
        let delete = self.clone();
        let open = self.clone();
        let shown = self.track_menu.bind_map(
            move |menu| menu.is_some_and(|m| m.bus == Some(id)),
            |menu, open| {
                if !open {
                    *menu = None;
                }
            },
        );
        AnyView::new(
            Button::icon_only(Icon::Dots)
                .icon_size(IconSize::Small)
                .header_style()
                .on_click(move || open.open_aux_menu(id, Point::ZERO))
                .popover(shown, move || {
                    let delete = delete.clone();
                    Menu::new(vec![MenuItemContent::new("Delete aux").callback(
                        move || delete.track_menu_action(workbench::TrackAction::Delete),
                    )])
                    .width(180.)
                })
                .help("Aux channel options")
                .accessibility_label("Aux channel options"),
        )
    }

    fn region_details(&self, m: &Model, track: usize) -> Vec<Box<dyn View>> {
        let t = &m.project.tracks[track];
        let Some((index, clip)) = m.clip.and_then(|c| t.clips.get(c).map(|clip| (c, clip))) else {
            return vec![];
        };
        let rate = m.project.sample_rate as f64;
        let trim = self.clone();
        let details = vstack! {
            theme::caption(format!(
                "Start {:.3} s · length {:.3} s",
                clip.start as f64 / rate,
                clip.frames as f64 / rate
            )),
            theme::section_title("Range · seconds"),
            row! {
                TextField::new(self.cursor.clone()).font_size(12.).frame_width(80.).accessibility_label("Start of the range"),
                theme::caption("to"),
                TextField::new(self.range_end.clone()).font_size(12.).frame_width(80.).accessibility_label("End of the range")
            }
            .spacing(6.),
            Button::new("Keep range on track")
                .font_size(12.)
                .on_click(move || trim.trim_range())
                .help("Keep only the audio inside the range")
        }
        .spacing(8.)
        .alignment(Alignment::Leading);
        let mut rows: Vec<Box<dyn View>> = vec![Box::new(DisclosureGroup::new(
            format!("Region {}", index + 1),
            self.inspector_details.clone(),
            details,
        ))];
        rows.push(Box::new(
            Rectangle::new().fill(SystemColor::Divider).frame_height(1.),
        ));
        rows
    }

    fn aux_inputs(m: &Model, id: BusId) -> Vec<Box<dyn View>> {
        let mut rows: Vec<Box<dyn View>> = vec![Box::new(theme::section_title("Inputs"))];
        let mut count = 0;
        for (name, routing) in m
            .project
            .tracks
            .iter()
            .map(|t| (&t.name, &t.routing))
            .chain(m.project.buses.iter().map(|b| (&b.name, &b.routing)))
        {
            let output = routing.output == Destination::Bus(id);
            let send = routing.sends.iter().any(|s| s.target == id);
            if output || send {
                rows.push(Box::new(theme::caption(format!(
                    "{} · {}",
                    theme::elide(name, 18),
                    if output { "output" } else { "send" }
                ))));
                count += 1;
            }
        }
        if count == 0 {
            rows.push(Box::new(theme::caption("No input routes yet")));
        }
        rows.push(Box::new(
            Rectangle::new().fill(SystemColor::Divider).frame_height(1.),
        ));
        rows
    }

    pub(super) fn inspector_panel(&self) -> AnyView {
        let m = self.model.borrow();
        let target = m
            .selected_bus
            .map_or(RoutingTarget::Track(m.selected), RoutingTarget::Bus);
        let selected = match target {
            RoutingTarget::Track(i) => m.project.tracks.get(i).map(|t| {
                (
                    t.name.clone(),
                    t.gain,
                    t.pan,
                    t.mute,
                    Some(t.solo),
                    &m.channels[i],
                )
            }),
            RoutingTarget::Bus(id) => m.project.buses.iter().position(|b| b.id == id).map(|i| {
                let b = &m.project.buses[i];
                (
                    b.name.clone(),
                    b.gain,
                    b.pan,
                    b.mute,
                    None,
                    &m.bus_channels[i],
                )
            }),
        };
        let height = self.workspace_height();
        let title = row! {
            theme::section_title("Inspector"),
            Spacer::new(),
            self.tool(Icon::X, "Hide the inspector · I", |s| s.inspector.set(false))
        }
        .padding_insets(EdgeInsets::new(14., 0., 8., 0.))
        .frame_height(36.);
        let resize = self.clone();
        let panel = if let Some((name, gain, pan, mute, solo, channel)) = selected {
            let rename = self.clone();
            let current = name.clone();
            let field = TextField::new(self.track_name.clone())
                .font_size(13.)
                .on_submit(move || rename.rename_selected(target, &current))
                .blur_on_submit(true)
                .frame_width(f32::INFINITY)
                .accessibility_label("Name of the channel");
            let name_row: AnyView = match target {
                RoutingTarget::Track(_) => AnyView::new(field),
                RoutingTarget::Bus(id) => {
                    AnyView::new(row! { field, self.aux_options(id) }.spacing(4.))
                }
            };
            let kind = match target {
                RoutingTarget::Track(_) => "Audio track".to_owned(),
                RoutingTarget::Bus(id) => format!("Aux · input bus {}", id.0),
            };
            let mut rows: Vec<Box<dyn View>> = vec![
                Box::new(name_row),
                Box::new(theme::caption(kind).font_size(10.)),
                Box::new(Rectangle::new().fill(SystemColor::Divider).frame_height(1.)),
            ];
            rows.extend(match target {
                RoutingTarget::Track(i) => self.region_details(&m, i),
                RoutingTarget::Bus(id) => Self::aux_inputs(&m, id),
            });
            rows.push(Box::new(self.routing_rack(&m.project, target)));
            let fader_height = self.mixer_fader_height();
            let controls =
                self.channel_controls(target, &name, channel, gain, pan, mute, solo, fader_height);
            let scroll_height = (height - 36. - fader_height - CONTROL_OVERHEAD).max(0.);
            AnyView::new(
                vstack! {
                    title,
                    ScrollView::new(
                        VStack::new(rows)
                            .spacing(8.)
                            .alignment(Alignment::Leading)
                            .padding_insets(EdgeInsets::new(14., 0., 14., 12.)),
                    )
                    .vertical()
                    .frame_height(scroll_height),
                    Rectangle::new().fill(SystemColor::Divider).frame_height(1.),
                    row! { Spacer::new(), controls, Spacer::new() }
                        .padding_insets(EdgeInsets::new(0., 8., 0., 8.))
                        .frame_height(fader_height + CONTROL_OVERHEAD - 1.)
                }
                .spacing(0.)
                .frame_height(height),
            )
        } else {
            AnyView::new(
                vstack! { title, theme::caption("No track selected").padding(14.), Spacer::new() }
                    .alignment(Alignment::Leading)
                    .spacing(0.)
                    .frame_height(height),
            )
        };
        AnyView::new(panel.on_geometry_change(
            |g| g.size().width,
            move |width| {
                let fraction = width / (resize.size.get().width - 3. * theme::GAP).max(1.);
                if (fraction - resize.inspector_fraction.get()).abs() > 0.001 {
                    resize.inspector_fraction.set(fraction);
                }
            },
        ))
    }
}
