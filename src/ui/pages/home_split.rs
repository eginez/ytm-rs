//! This fork's Home: playlists and albums on the left, the picked one's songs on the right,
//! with no sidebar. Kept here so upstream's files only need a one-line hook or so each.

use egui::{Align2, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::{ListCtx, Rows, find_box_right, list, page_title, placeholder, play_all, select_pill, selection_bar};
use crate::backend::Req;
use crate::model::Target;
use crate::theme::{self, icon};
use crate::ui::widgets::{self, icon_button, paint_cover, pill};
use crate::ui::{Action, App, LIKED_MUSIC, LibTab, Page};

/// The split Home with no sidebar, in place of upstream's feed and sidebar.
pub const ENABLED: bool = true;

/// What the split Home remembers between launches.
pub struct State {
    /// The playlist or album shown on the right.
    pub playlist: String,
    pub is_album: bool,
    panel_open: bool,
    playlists_open: bool,
    albums_open: bool,
}

impl State {
    pub fn load(get: impl Fn(&str) -> Option<String>) -> Self {
        let open = |k| get(k).is_none_or(|v| v == "1");
        Self {
            playlist: get("home_playlist").filter(|s| !s.is_empty()).unwrap_or_else(|| LIKED_MUSIC.to_owned()),
            is_album: get("home_is_album").is_some_and(|v| v == "1"),
            panel_open: open("home_panel_open"),
            playlists_open: open("home_playlists_open"),
            albums_open: open("home_albums_open"),
        }
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
        storage.set_string("home_playlist", self.playlist.clone());
        storage.set_string("home_is_album", flag(self.is_album));
        storage.set_string("home_panel_open", flag(self.panel_open));
        storage.set_string("home_playlists_open", flag(self.playlists_open));
        storage.set_string("home_albums_open", flag(self.albums_open));
    }

    /// Another account: its Liked Music, not the last one's pick.
    pub fn reset(&mut self) {
        self.playlist = LIKED_MUSIC.to_owned();
        self.is_album = false;
    }
}

/// A visit to Home: loads the picked list, and returns what else to ask for.
pub fn visit(app: &mut App) -> Option<Req> {
    if !app.logged_in {
        return None;
    }
    let id = app.home_split.playlist.clone();
    app.visit_list(&id, app.home_split.is_album);
    app.library.is_none().then_some(Req::Library)
}

/// Whether there's something to show already.
pub fn cached(app: &App) -> bool {
    app.opened(&app.home_split.playlist).is_some()
}

/// Whether the page shown is Home with an album picked.
pub fn shows_album(app: &App) -> bool {
    ENABLED && app.page == Page::Home && app.home_split.is_album
}

/// Switch the list shown (or refresh it, if it already is).
fn select(app: &mut App, id: String, is_album: bool) {
    if app.home_split.playlist == id && app.home_split.is_album == is_album {
        app.refresh();
        return;
    }
    app.home_split.playlist = id.clone();
    app.home_split.is_album = is_album;
    app.selection.clear();
    app.load_failed = false;
    app.offline = false;
    app.page_load = app.next_load();
    app.visit_list(&id, is_album);
    app.loading = app.opened(&id).is_none();
}

/// The top bar's Home and Library buttons, which stand in for the sidebar's.
pub fn nav_buttons(app: &mut App, ui: &mut Ui) {
    let home_active = app.page == Page::Home;
    if icon_button(ui, icon::HOUSE, 18.0, crate::tr!("settings-home"), home_active).clicked() {
        if home_active {
            app.refresh();
        } else {
            app.actions.push(Action::Go(Page::Home));
        }
    }
    let lib_active = matches!(app.page, Page::Library(_));
    if icon_button(ui, icon::LIBRARY, 18.0, crate::tr!("nav-library"), lib_active).clicked() {
        if lib_active {
            app.refresh();
        } else {
            app.actions.push(Action::Go(Page::Library(LibTab::Playlists)));
        }
    }
}

pub fn view(app: &mut App, ui: &mut Ui, now: f64, insets: [f32; 2]) {
    if app.logged_in {
        split(app, ui, now, insets);
    } else {
        ui.add_space(insets[0]);
        signed_out(app, ui);
    }
}

fn signed_out(app: &mut App, ui: &mut Ui) {
    page_title(ui, crate::tr!("nav-playlists"));
    ui.add_space(12.0);
    ui.add_space(10.0);
    widgets::note(ui, crate::tr!("nav-library-sign-in"), egui::TextStyle::Body.resolve(ui.style()), theme::text_dim());
    ui.add_space(12.0);
    if pill(ui, crate::tr!("settings-sign-in-with-google"), Some(icon::CIRCLE_USER), true).clicked() {
        app.start_sign_in(ui.ctx());
    }
}

/// Split master-detail Home view: a collapsible, hideable Playlists + Albums column on the
/// left and the selected playlist or album's tracks on the right.
fn split(app: &mut App, ui: &mut Ui, now: f64, insets: [f32; 2]) {
    let area = ui.available_rect_before_wrap();
    ui.add_space(insets[0]);
    crate::ui::transfer::pick_banner(app, ui);

    let full_h = ui.available_height().max(0.0);
    let left_w = (area.width() * 0.24).clamp(175.0, 240.0);
    let accent = app.accent_color();
    let selected_id = app.home_split.playlist.clone();
    let selected_is_album = app.home_split.is_album;

    // Build the playlist entries: Liked songs first, then every playlist from Library.
    let mut playlists: Vec<(String, String)> = vec![(LIKED_MUSIC.to_owned(), LibTab::Songs.label().to_owned())];
    let mut albums: Vec<(String, String, String, Vec<crate::model::Thumb>)> = Vec::new();
    if let Some(lib) = &app.library {
        for c in &lib.playlists {
            if let Target::Playlist(id) = &c.target
                && id != LIKED_MUSIC
                && !playlists.iter().any(|(existing, _)| existing == id)
            {
                playlists.push((id.clone(), c.title.clone()));
            }
        }
        for c in &lib.albums {
            if let Target::Album(id) = &c.target
                && !albums.iter().any(|(existing, ..)| existing == id)
            {
                let artist = if c.links.is_empty() {
                    c.subtitle.strip_prefix("Album • ").unwrap_or(&c.subtitle).to_owned()
                } else {
                    c.links.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ")
                };
                albums.push((id.clone(), c.title.clone(), artist, c.thumbs.clone()));
            }
        }
    }
    let selected_title = app
        .opened(&selected_id)
        .map(|o| o.c.title.clone())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            if selected_is_album {
                albums.iter().find(|(id, ..)| *id == selected_id).map(|(_, t, ..)| t.clone())
            } else {
                playlists.iter().find(|(id, _)| *id == selected_id).map(|(_, t)| t.clone())
            }
        })
        .unwrap_or_else(|| LibTab::Songs.label().to_owned());

    let mut picked: Option<(String, bool)> = None;
    let mut right_scrolled = 0.0f32;
    let mut right_rect = area;

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;

        if app.home_split.panel_open {
            // Left pane: collapsible Playlists & Albums sections.
            ui.allocate_ui_with_layout(vec2(left_w, full_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                ui.set_min_width(left_w);
                ui.set_max_width(left_w);
                egui::ScrollArea::vertical().id_salt("home-playlists").auto_shrink(false).show(ui, |ui| {
                    ui.set_width((left_w - 10.0).max(0.0));
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(4.0);

                    let section_header = |ui: &mut Ui, label: &str, open: &mut bool| {
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
                        let color = theme::lerp_color(theme::text_dim(), theme::text(), h);
                        let chev = if *open { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT };
                        ui.painter().text(pos2(rect.left() + 6.0, rect.center().y), Align2::LEFT_CENTER, chev, theme::icon_font(12.0), color);
                        ui.painter().text(pos2(rect.left() + 22.0, rect.center().y), Align2::LEFT_CENTER, label.to_uppercase(), theme::semibold(11.5), color);
                        if resp.clicked() {
                            *open = !*open;
                        }
                    };

                    section_header(ui, crate::tr!("nav-playlists"), &mut app.home_split.playlists_open);
                    if app.home_split.playlists_open {
                        for (id, title) in &playlists {
                            let active = *id == selected_id && !selected_is_album;
                            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::click());
                            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                            let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
                            if active {
                                ui.painter().rect_filled(rect, theme::corner(8.0), theme::with_alpha(accent, 0.18));
                            } else if h > 0.01 {
                                ui.painter().rect_filled(rect, theme::corner(8.0), theme::glass(0.06 * h));
                            }
                            let color = if active { theme::text() } else { theme::lerp_color(theme::text_dim(), theme::text(), h) };
                            let font = if active { theme::semibold(13.5) } else { theme::regular(13.5) };
                            if active {
                                ui.painter().rect_filled(
                                    Rect::from_min_size(pos2(rect.left() + 2.0, rect.top() + 7.0), vec2(3.0, rect.height() - 14.0)),
                                    2.0,
                                    accent,
                                );
                            }
                            let galley = ui.painter().layout_no_wrap(title.clone(), font, color);
                            ui.painter().with_clip_rect(rect.shrink2(vec2(8.0, 0.0))).galley(pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0), galley, color);
                            if resp.double_clicked() {
                                picked = Some((id.clone(), false));
                                app.actions.push(Action::PlayCollection(Target::Playlist(id.clone()), false));
                            } else if resp.clicked() {
                                picked = Some((id.clone(), false));
                            }
                        }
                    }

                    ui.add_space(10.0);
                    section_header(ui, crate::tr!("nav-albums"), &mut app.home_split.albums_open);
                    if app.home_split.albums_open {
                        if albums.is_empty() && app.library.is_some() {
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add_space(12.0);
                                ui.label(RichText::new(crate::tr!("nav-empty")).font(theme::regular(12.5)).color(theme::text_dim()));
                            });
                        } else {
                            for (id, title, artist, thumbs) in &albums {
                                let active = *id == selected_id && selected_is_album;
                                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
                                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                                let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
                                if active {
                                    ui.painter().rect_filled(rect, theme::corner(8.0), theme::with_alpha(accent, 0.18));
                                } else if h > 0.01 {
                                    ui.painter().rect_filled(rect, theme::corner(8.0), theme::glass(0.06 * h));
                                }
                                if active {
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(pos2(rect.left() + 2.0, rect.top() + 8.0), vec2(3.0, rect.height() - 16.0)),
                                        2.0,
                                        accent,
                                    );
                                }
                                let art = Rect::from_min_size(pos2(rect.left() + 9.0, rect.center().y - 18.0), Vec2::splat(36.0));
                                paint_cover(ui, art, thumbs, theme::corner(6.0), 1.0);
                                let text_x = art.right() + 9.0;
                                let clip_rect = Rect::from_min_max(pos2(text_x, rect.top()), pos2(rect.right() - 6.0, rect.bottom()));
                                let title_color = if active { theme::text() } else { theme::lerp_color(theme::text_dim(), theme::text(), h.max(0.35)) };
                                let title_font = if active { theme::semibold(13.0) } else { theme::regular(13.0) };
                                let tg = ui.painter().layout_no_wrap(title.clone(), title_font, title_color);
                                let p = ui.painter().with_clip_rect(clip_rect);
                                if artist.is_empty() {
                                    p.galley(pos2(text_x, rect.center().y - tg.size().y / 2.0), tg, title_color);
                                } else {
                                    let tg_h = tg.size().y;
                                    let ag = ui.painter().layout_no_wrap(artist.clone(), theme::regular(11.5), theme::text_dim());
                                    let total_h = tg_h + 1.0 + ag.size().y;
                                    let y0 = rect.center().y - total_h / 2.0;
                                    p.galley(pos2(text_x, y0), tg, title_color);
                                    p.galley(pos2(text_x, y0 + tg_h + 1.0), ag, theme::text_dim());
                                }
                                if resp.double_clicked() {
                                    picked = Some((id.clone(), true));
                                    app.actions.push(Action::PlayCollection(Target::Album(id.clone()), false));
                                } else if resp.clicked() {
                                    picked = Some((id.clone(), true));
                                }
                            }
                        }
                    }

                    if app.library.is_none() {
                        ui.add_space(10.0);
                        widgets::loader(ui);
                    }
                    ui.add_space(40.0 + insets[1]);
                });
            });

            // Subtle vertical divider between playlists/albums and tracks.
            ui.add_space(8.0);
            let (div, _) = ui.allocate_exact_size(vec2(1.0, (full_h - insets[1]).max(0.0)), Sense::hover());
            ui.painter().rect_filled(div, 0.0, theme::glass(0.08));
            ui.add_space(16.0);
        }

        // Right pane: tracks of the selected playlist or album.
        let right_w = (ui.available_width() - 20.0).max(0.0);
        let right_out = ui.allocate_ui_with_layout(vec2(right_w, full_h), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.set_max_width(right_w);
            let rows = Rows::new(app, now);
            let count = app.opened(&selected_id).map(|o| o.c.tracks.len());
            ui.horizontal(|ui| {
                let (glyph, tip) = if app.home_split.panel_open {
                    (icon::CHEVRON_LEFT, crate::tr!("settings-collapse-sidebar"))
                } else {
                    (icon::CHEVRON_RIGHT, crate::tr!("nav-expand-sidebar"))
                };
                if widgets::icon_button(ui, glyph, 18.0, tip, false).clicked() {
                    app.home_split.panel_open = !app.home_split.panel_open;
                }
                ui.add_space(4.0);
                ui.label(RichText::new(&selected_title).font(theme::bold(22.0)).color(theme::text()));
                if let Some(n) = count {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("({n})")).font(theme::regular(14.0)).color(theme::text_dim()));
                }
            });
            ui.add_space(8.0);

            if app.opened(&selected_id).is_none() {
                placeholder(app, ui, now, 1, 48.0);
                return;
            }
            let more = app.receiving(&selected_id);
            let Some(o) = app.lists.get(&selected_id) else { return };
            app.find.hold(&app.page, !o.complete);
            let own = app.logged_in && o.c.owned && !o.c.is_album;
            let album_ctx = selected_is_album.then_some(&o.c);
            let tracks = &o.c.tracks;
            if !tracks.is_empty() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if pill(ui, crate::tr!("ui-play"), Some(icon::PLAY), true).clicked() {
                        app.actions.push(play_all(&app.find, &app.page, tracks));
                    }
                    if pill(ui, crate::tr!("ui-shuffle"), Some(icon::SHUFFLE), false).clicked() {
                        app.actions.push(Action::Shuffle(tracks.clone()));
                    }
                    select_pill(ui, &mut app.selection, &app.page);
                    find_box_right(ui, &mut app.find, &mut app.selection, &app.page, tracks);
                });
                ui.add_space(8.0);
            }

            let out = egui::ScrollArea::vertical().id_salt(("home-tracks", &selected_id)).auto_shrink(false).show(ui, |ui| {
                ui.set_max_width(right_w);
                ui.add_space(4.0);
                if tracks.is_empty() && o.complete {
                    ui.add_space(20.0);
                    ui.label(RichText::new(crate::tr!("nav-empty")).color(theme::text_dim()));
                } else {
                    list(
                        ui,
                        &rows,
                        &app.liked,
                        tracks,
                        !selected_is_album,
                        |i, _| Some(i + 1),
                        ListCtx { sel: &mut app.selection, find: &app.find, drag: &mut app.row_drag, movable: own, page: &app.page, own, album: album_ctx },
                        &mut app.actions,
                    );
                    if more {
                        widgets::skeleton_rows(ui, now, 3);
                    }
                }
                ui.add_space(40.0 + insets[1]);
            });
            right_scrolled = out.state.clamped_offset().y;
        });
        right_rect = right_out.response.rect;
    });

    if let Some((id, is_album)) = picked {
        select(app, id, is_album);
    }
    app.page_scrolled = right_scrolled;
    selection_bar(app, ui.ctx(), &app.page.clone(), right_rect);
}
