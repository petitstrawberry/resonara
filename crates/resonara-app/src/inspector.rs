//! The inspector: the details of the selected channel and its region above the
//! strips of the channel and of the one that it goes to.
use super::*;
use crate::theme;
use resonara_core::Destination;

/// Height of the title, and the least room for the details and for the strips.
pub(super) const TITLE: f32 = 36.;
const DETAILS_MIN: f32 = 96.;
const STRIPS_MIN: f32 = 220.;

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
                RoutingTarget::Master => return Err("The stereo output has no other name".into()),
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
                self.keeps_space(TextField::new(self.cursor.clone()).font_size(12.).frame_width(80.).accessibility_label("Start of the range")),
                theme::caption("to"),
                self.keeps_space(TextField::new(self.range_end.clone()).font_size(12.).frame_width(80.).accessibility_label("End of the range"))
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
            RoutingTarget::Track(i) => m.project.tracks.get(i).map(|t| t.name.clone()),
            RoutingTarget::Bus(id) => m.project.bus(id).map(|b| b.name.clone()),
            RoutingTarget::Master => None,
        };
        let height = self.workspace_height();
        let title = row! {
            theme::section_title("Inspector"),
            Spacer::new(),
            self.tool(Icon::X, "Hide the inspector · I", |s| s.inspector.set(false))
        }
        .padding_insets(EdgeInsets::new(14., 0., 8., 0.))
        .frame_height(TITLE);
        let resize = self.clone();
        let panel = if let Some(name) = selected {
            let rename = self.clone();
            let field = TextField::new(self.track_name.clone())
                .font_size(13.)
                .on_submit(move || rename.rename_selected(target, &name))
                .blur_on_submit(true)
                .frame_width(f32::INFINITY)
                .accessibility_label("Name of the channel");
            let field = self.keeps_space(field);
            let name_row: AnyView = match target {
                RoutingTarget::Track(_) | RoutingTarget::Master => AnyView::new(field),
                RoutingTarget::Bus(id) => {
                    AnyView::new(row! { field, self.aux_options(id) }.spacing(4.))
                }
            };
            let kind = match target {
                RoutingTarget::Track(_) => "Audio track".to_owned(),
                RoutingTarget::Bus(id) => format!("Aux · input bus {}", id.0),
                RoutingTarget::Master => "Stereo output".to_owned(),
            };
            let mut rows: Vec<Box<dyn View>> = vec![
                Box::new(name_row),
                Box::new(theme::caption(kind).font_size(10.)),
                Box::new(Rectangle::new().fill(SystemColor::Divider).frame_height(1.)),
            ];
            rows.extend(match target {
                RoutingTarget::Track(i) => self.region_details(&m, i),
                RoutingTarget::Bus(id) => Self::aux_inputs(&m, id),
                RoutingTarget::Master => vec![],
            });
            let available = (height - TITLE - theme::GAP).max(1.);
            let last = (available - STRIPS_MIN).max(0.);
            let details = match self.inspector_split.get() {
                share if share > 0. => available * share,
                _ => available - self.inspector_strips_height(target),
            }
            .clamp(DETAILS_MIN.min(last), last);
            let split = self.inspector_split.clone();
            let strips = self.clone();
            AnyView::new(
                vstack! {
                    title,
                    SplitView::new(
                        AnyView::new(
                            ScrollView::new(
                                VStack::new(rows)
                                    .spacing(8.)
                                    .alignment(Alignment::Leading)
                                    .padding_insets(EdgeInsets::new(14., 0., 14., 12.)),
                            )
                            .vertical()
                            .on_geometry_change(
                                |g| g.size().height,
                                move |now| {
                                    if (now - details).abs() > 0.5 {
                                        split.set(now / available);
                                    }
                                },
                            ),
                        ),
                        AnyView::new(GeometryReader::new(move |size| {
                            strips.inspector_strips(target, size.height)
                        })),
                    )
                    .axis(SplitAxis::Vertical)
                    .fraction(details / available)
                    .min_first(DETAILS_MIN)
                    .min_second(STRIPS_MIN)
                    .divider_thickness(theme::GAP)
                    .divider_colors(SystemColor::Divider.with_opacity(0.5), SystemColor::Divider)
                    .frame_height(height - TITLE)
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
