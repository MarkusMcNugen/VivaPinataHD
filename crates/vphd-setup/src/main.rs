//! Viva Pinata HD Setup: a small window, dressed like the game's own menus, that finds the game,
//! checks its build, and installs or removes the mod with the chosen picture settings.

#![windows_subsystem = "windows"]

use vphd_hardware as hardware;
mod install;
mod xlive;

use eframe::egui::{self, Color32, FontId, Pos2, RichText, Stroke, TextStyle, Vec2};
use std::path::PathBuf;

const SKY_TOP: Color32 = Color32::from_rgb(45, 111, 214);
const SKY_LOW: Color32 = Color32::from_rgb(143, 201, 245);
const GRASS: Color32 = Color32::from_rgb(107, 181, 42);
const GRASS_DARK: Color32 = Color32::from_rgb(78, 143, 28);
const PANEL: Color32 = Color32::from_rgb(205, 238, 249);
const PANEL_RIM: Color32 = Color32::from_rgb(95, 184, 232);
const ORANGE: Color32 = Color32::from_rgb(242, 140, 15);
const YELLOW: Color32 = Color32::from_rgb(255, 210, 31);
const OUTLINE: Color32 = Color32::from_rgb(122, 74, 0);
const SUN: Color32 = Color32::from_rgb(255, 226, 59);
const SUN_RING: Color32 = Color32::from_rgb(245, 184, 0);
const LEAF_GREEN: Color32 = Color32::from_rgb(92, 181, 49);
const LEAF_GREEN_DARK: Color32 = Color32::from_rgb(47, 107, 18);
const LEAF_RED: Color32 = Color32::from_rgb(224, 48, 30);
const LEAF_RED_DARK: Color32 = Color32::from_rgb(122, 18, 10);
const INK: Color32 = Color32::from_rgb(43, 26, 10);
/// Shown when the pointer rests on the sharpening checkbox, and in red under it while sharpening
/// and 3× supersampling are both chosen.
const SHARPEN_AT_3X: &str = "At 3× supersampling, sharpening hardly shows. The mod sharpens the large picture, and shrinking it to your screen smooths most of the sharpening away. At 2× or with supersampling off it shows clearly.";
const TITLE: [Color32; 6] = [
    Color32::from_rgb(226, 32, 123),
    Color32::from_rgb(255, 210, 31),
    Color32::from_rgb(32, 200, 210),
    Color32::from_rgb(92, 181, 49),
    Color32::from_rgb(242, 140, 15),
    Color32::from_rgb(142, 63, 191),
];

/// The window's width, which holds the widest option row (Shadows) with the panel's flags on both
/// sides, and its height before the first frame measures the page.
const WIDTH: f32 = 750.0;
const FIRST_HEIGHT: f32 = 940.0;
/// Room kept free at the bottom of the monitor for the taskbar.
const TASKBAR: f32 = 56.0;
/// Space below the log box, where the backdrop's grass shows.
const GRASS_ROOM: f32 = 64.0;
/// The log box's height, fixed so lines added during an install scroll instead of resizing the
/// window.
const LOG_HEIGHT: f32 = 110.0;

/// The window's inner height and top edge for a page `page` points tall on a monitor `monitor`
/// points tall, with `frame` points of title bar and borders: the whole page when it fits above the
/// taskbar, otherwise as much as fits (the page scrolls), centered in the room above the taskbar.
fn window_fit(page: f32, monitor: f32, frame: f32) -> (f32, f32) {
    let room = monitor - TASKBAR - frame;
    let height = page.min(room);
    (height, ((room - height) / 2.0).max(0.0))
}

/// `items` as an English list: "a", "a and b", "a, b and c".
fn and_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// `text` with its first letter capitalized.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Viva Piñata HD Setup").with_inner_size([WIDTH, FIRST_HEIGHT]).with_resizable(false),
        ..Default::default()
    };
    eframe::run_native("Viva Piñata HD Setup", options, Box::new(|cc| Ok(Box::new(Setup::new(cc)))))
}

struct Setup {
    game: Option<PathBuf>,
    status: Result<(&'static str, bool), String>,
    options: install::Options,
    log: Vec<(bool, String)>,
    /// The page height the window was last sized for.
    fitted: Option<f32>,
    /// The graphics card and screen, or why they could not be read.
    hardware: Result<hardware::Hardware, String>,
    /// The settings picked for this PC, which settings set to `auto` show.
    picks: hardware::Picks,
    /// The accounts the game has saved profiles for.
    accounts: Vec<xlive::Account>,
    /// Whether the game folder has an xlive setup this mod did not install.
    existing_xlive: bool,
    /// Whether XLiveLessNess is in the game folder now.
    xlln_present: bool,
    /// Install or keep XLiveLessNess (true), or keep the game folder's own xlive (false).
    use_xlln: bool,
    /// The player name as typed, before any code that keeps an account.
    player: String,
    /// The account whose saves XLiveLessNess keeps, or `None` for a new player.
    keep: Option<u64>,
    /// The logo at the window's top, or `None` when it could not be decoded and the name is
    /// drawn in text instead.
    logo: Option<egui::TextureHandle>,
}

impl Setup {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("comic".into(), std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/ComicNeue-Bold.ttf"))));
        if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            family.insert(0, "comic".into());
        }
        cc.egui_ctx.set_fonts(fonts);
        // The window's colors are drawn for egui's light theme; with Windows in dark mode egui would
        // otherwise give the player name box a near-black background under the window's dark ink.
        cc.egui_ctx.set_theme(egui::ThemePreference::Light);
        cc.egui_ctx.all_styles_mut(|style| {
            style.text_styles.insert(TextStyle::Body, FontId::proportional(18.0));
            style.text_styles.insert(TextStyle::Button, FontId::proportional(18.0));
            style.text_styles.insert(TextStyle::Heading, FontId::proportional(24.0));
            style.visuals.override_text_color = Some(INK);
            style.visuals.selection.bg_fill = ORANGE;
            style.spacing.item_spacing = Vec2::new(10.0, 8.0);
            let w = &mut style.visuals.widgets;
            for (state, rim) in [(&mut w.inactive, OUTLINE), (&mut w.hovered, ORANGE), (&mut w.active, ORANGE)] {
                state.weak_bg_fill = YELLOW;
                state.bg_fill = Color32::WHITE;
                state.bg_stroke = Stroke::new(2.0, rim);
                state.fg_stroke = Stroke::new(2.0, INK);
                state.corner_radius = egui::CornerRadius::same(10);
            }
            w.hovered.weak_bg_fill = Color32::from_rgb(255, 226, 90);
        });

        let (game, notes) = install::detect_game();
        let mut log: Vec<(bool, String)> = notes.into_iter().map(|n| (false, n)).collect();
        let status = match &game {
            Some(dir) => install::check_game(dir),
            None => Err("Viva Piñata was not found. Choose its folder.".into()),
        };
        if let Some(dir) = &game {
            log.push((true, format!("Found the game in {}.", dir.display())));
        }
        let hardware = hardware::detect();
        let picks = match &hardware {
            Ok(hw) => hardware::recommend(hw),
            Err(why) => {
                log.push((false, format!("{why} The settings start at those for a typical gaming PC.")));
                hardware::Picks::TYPICAL
            }
        };
        let logo = match logo_texture(&cc.egui_ctx) {
            Ok(texture) => Some(texture),
            Err(why) => {
                log.push((false, format!("{why} The window shows its name in text instead.")));
                None
            }
        };
        let options = install::Options {
            supersample: picks.supersample,
            shadow_scale: picks.shadow_scale,
            shadow_distance: picks.shadow_distance,
            detail_distance: picks.detail_distance,
            fur_shells: picks.fur_shells,
            ..install::Options::default()
        };
        let mut setup = Setup {
            game,
            status,
            options,
            log,
            fitted: None,
            hardware,
            picks,
            accounts: Vec::new(),
            existing_xlive: false,
            xlln_present: false,
            use_xlln: true,
            player: String::new(),
            keep: None,
            logo,
        };
        setup.load_settings();
        setup.load_xlive();
        setup
    }

    /// Reads the saved accounts and the game folder's xlive setup, and starts the Games for
    /// Windows LIVE choices from them: an XLiveLessNess already there keeps its player (and the
    /// account its name opens); otherwise XLiveLessNess is chosen when there is no other setup
    /// or a saved account it can keep, with the Windows user name as the player name.
    fn load_xlive(&mut self) {
        let saves = match install::saves_dir() {
            Ok(saves) => saves,
            Err(e) => {
                self.log.push((false, e));
                return;
            }
        };
        match xlive::accounts(&saves) {
            Ok((found, notes)) => {
                self.accounts = found;
                self.log.extend(notes.into_iter().map(|n| (false, n)));
            }
            Err(e) => self.log.push((false, e)),
        }
        let Some(game) = self.game.clone() else { return };
        match install::foreign_xlive(&game) {
            Ok(found) => self.existing_xlive = found,
            Err(e) => self.log.push((false, e)),
        }
        let keepable = self.accounts.iter().find(|a| xlive::reachable(a.xuid)).map(|a| a.xuid);
        match install::xlln_player(&game) {
            Ok(Some(current)) => {
                self.xlln_present = true;
                self.use_xlln = true;
                let kept = self.accounts.iter().find(|a| a.xuid == xlive::xuid_of(&current)).map(|a| a.xuid);
                let prefix = current.get(..current.len().saturating_sub(xlive::CODE_LEN)).map(str::to_string);
                match (kept, prefix) {
                    (Some(xuid), Some(prefix)) if xlive::name_for(&prefix, xuid).as_deref() == Ok(current.as_str()) => {
                        self.keep = Some(xuid);
                        self.player = prefix;
                    }
                    (kept, _) => {
                        self.keep = None;
                        self.player = current;
                        if kept.is_some() {
                            self.log.push((true, format!("XLiveLessNess signs in as {}, the account of your saved profile.", self.player)));
                        }
                    }
                }
            }
            Ok(None) => {
                self.keep = keepable;
                self.use_xlln = !self.existing_xlive || keepable.is_some();
                let max = if self.keep.is_some() { xlive::MAX_NAME - xlive::CODE_LEN } else { xlive::MAX_NAME };
                self.player = match xlive::default_name(max) {
                    Ok(name) => name,
                    Err(note) => {
                        self.log.push((false, note));
                        "Player1".to_string()
                    }
                };
            }
            Err(e) => self.log.push((false, e)),
        }
    }

    /// The name XLiveLessNess signs in with: the typed name, plus the code that keeps the chosen
    /// account's saves.
    fn player_name(&self) -> Result<String, String> {
        if self.player.is_empty() {
            return Err("Type a player name.".into());
        }
        match self.keep {
            Some(xuid) => xlive::name_for(&self.player, xuid),
            None => Ok(self.player.clone()),
        }
    }

    /// What the install does about Games for Windows LIVE, or why it cannot go ahead.
    fn xlive_choice(&self) -> Result<install::XliveChoice, String> {
        if self.use_xlln { self.player_name().map(|name| install::XliveChoice::XliveLessNess { name }) } else { Ok(install::XliveChoice::Keep) }
    }

    /// Sizes the window to a page `page` points tall, kept within the monitor, whenever that
    /// height changes; the first sizing also centers the window on the monitor.
    fn fit_window(&mut self, ctx: &egui::Context, page: f32) {
        let page = page.ceil();
        if self.fitted == Some(page) {
            return;
        }
        let (monitor, outer, inner) = ctx.input(|i| {
            let viewport = i.viewport();
            (viewport.monitor_size, viewport.outer_rect, viewport.inner_rect)
        });
        match (monitor, outer, inner) {
            (Some(monitor), Some(outer), Some(inner)) => {
                let (height, top) = window_fit(page, monitor.y, outer.height() - inner.height());
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(WIDTH, height)));
                if self.fitted.is_none() {
                    let left = ((monitor.x - outer.width()) / 2.0).max(0.0);
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(Pos2::new(left, top)));
                }
            }
            (None, _, _) | (_, None, _) | (_, _, None) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(WIDTH, page)));
            }
        }
        self.fitted = Some(page);
    }

    fn choose_folder(&mut self) {
        if let Some(dir) = rfd::FileDialog::new().set_title("Choose the Viva Piñata folder").pick_folder() {
            self.status = install::check_game(&dir);
            self.game = Some(dir);
            self.load_settings();
        }
    }

    /// Shows the settings the mod uses when it is installed in the game folder, with the settings
    /// set to `auto` at the values picked for this PC.
    fn load_settings(&mut self) {
        let Some(game) = self.game.clone() else { return };
        let shown = match install::installed(&game) {
            install::Installed::No => return,
            install::Installed::BySetup => "The mod is installed. The window shows its current settings.",
            install::Installed::Otherwise => {
                "The mod was installed without this setup, by a mod manager or by hand. The window shows its settings, and Save settings changes them. Remove the mod the same way it was added."
            }
        };
        match install::read_options(&game, &self.picks) {
            Ok(Some(found)) => {
                self.options = found.options;
                self.log.push((true, shown.into()));
                if !found.autos.is_empty() {
                    self.log.push((
                        true,
                        format!(
                            "{} {} set to Auto detection. The window shows what the mod picks for your graphics card, processor and screen, and Save settings writes those values into vphd.ini.",
                            capitalized(&and_list(&found.autos)),
                            if found.autos.len() == 1 { "is" } else { "are" }
                        ),
                    ));
                }
                self.log.extend(found.notes.into_iter().map(|n| (false, n)));
            }
            Ok(None) => self.log.push((false, "The mod is installed, but vphd.ini is missing. Save settings writes a new one.".into())),
            Err(e) => self.log.push((false, e)),
        }
    }

    fn run(&mut self, action: Action) {
        let Some(game) = self.game.clone() else { return };
        let result = match action {
            Action::Install => self.xlive_choice().and_then(|xlive| install::install(&game, &self.options, &xlive)),
            Action::Save => install::save_options(&game, &self.options).and_then(|mut lines| {
                if self.xlln_present && self.use_xlln {
                    lines.push(install::set_player(&game, &self.player_name()?)?);
                }
                Ok(lines)
            }),
            Action::Uninstall => install::uninstall(&game),
            Action::FourGb => install::give_four_gb(&game),
        };
        match result {
            Ok(lines) => self.log.extend(lines.into_iter().map(|l| (true, l))),
            Err(e) => self.log.push((false, e)),
        }
        self.status = install::check_game(&game);
        match install::xlln_player(&game) {
            Ok(found) => self.xlln_present = found.is_some(),
            Err(e) => self.log.push((false, e)),
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Install,
    Save,
    Uninstall,
    /// Set the game's large-address-aware flag only, for a mod a mod manager put in place.
    FourGb,
}

/// Sky-to-light vertical gradient over `rect`.
fn gradient(painter: &egui::Painter, rect: egui::Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// The game's backdrop: sky, sun and a strip of grass blades.
fn backdrop(painter: &egui::Painter, screen: egui::Rect) {
    gradient(painter, screen, SKY_TOP, SKY_LOW);
    let grass_top = screen.bottom() - 46.0;
    painter.rect_filled(egui::Rect::from_min_max(Pos2::new(screen.left(), grass_top), screen.right_bottom()), 0.0, GRASS);
    let mut x = screen.left();
    let mut i = 0u32;
    while x < screen.right() {
        let h = 14.0 + ((i * 37) % 17) as f32;
        let shade = if i.is_multiple_of(3) { GRASS_DARK } else { GRASS };
        painter.add(egui::Shape::convex_polygon(
            vec![Pos2::new(x, grass_top + 2.0), Pos2::new(x + 5.0, grass_top - h), Pos2::new(x + 10.0, grass_top + 2.0)],
            shade,
            Stroke::NONE,
        ));
        x += 8.0;
        i += 1;
    }
    let sun = Pos2::new(screen.right() - 58.0, screen.top() + 58.0);
    painter.circle(sun, 38.0, SUN, Stroke::new(5.0, SUN_RING));
    painter.circle_filled(sun + Vec2::new(-10.0, -10.0), 13.0, Color32::from_rgb(255, 241, 150));
}

/// One flag: a triangle from a base on the panel edge to an outward point, with a hole near the
/// base, alternating orange and yellow by `i`.
fn flag(shapes: &mut Vec<egui::Shape>, base_a: Pos2, base_b: Pos2, point: Pos2, i: usize) {
    let fill = if i.is_multiple_of(2) { ORANGE } else { YELLOW };
    shapes.push(egui::Shape::convex_polygon(vec![base_a, base_b, point], fill, Stroke::new(2.0, OUTLINE)));
    let mid = Pos2::new((base_a.x + base_b.x) / 2.0, (base_a.y + base_b.y) / 2.0);
    shapes.push(egui::Shape::circle_filled(mid + (point - mid) * 0.45, 3.0, Color32::from_rgb(70, 40, 0)));
}

/// The menus' border of flags around `rect`: bases tucked under the panel rim and points outward
/// on all four sides, clear of the rounded corners. Painted before the panel so the rim covers
/// the bases.
fn flag_border(rect: egui::Rect) -> Vec<egui::Shape> {
    const SIZE: f32 = 28.0;
    const DEPTH: f32 = 20.0;
    const TUCK: f32 = 6.0;
    const CORNER: f32 = 24.0;
    let mut shapes = Vec::new();
    let across = ((rect.width() - 2.0 * CORNER) / SIZE).floor() as usize;
    let x0 = rect.center().x - across as f32 * SIZE / 2.0;
    for i in 0..across {
        let (a, b) = (x0 + i as f32 * SIZE + 1.5, x0 + (i + 1) as f32 * SIZE - 1.5);
        let mid = (a + b) / 2.0;
        let (top, bottom) = (rect.top() + TUCK, rect.bottom() - TUCK);
        flag(&mut shapes, Pos2::new(a, top), Pos2::new(b, top), Pos2::new(mid, rect.top() - DEPTH), i);
        flag(&mut shapes, Pos2::new(a, bottom), Pos2::new(b, bottom), Pos2::new(mid, rect.bottom() + DEPTH), i + 1);
    }
    let down = ((rect.height() - 2.0 * CORNER) / SIZE).floor() as usize;
    let y0 = rect.center().y - down as f32 * SIZE / 2.0;
    for j in 0..down {
        let (a, b) = (y0 + j as f32 * SIZE + 1.5, y0 + (j + 1) as f32 * SIZE - 1.5);
        let mid = (a + b) / 2.0;
        let (left, right) = (rect.left() + TUCK, rect.right() - TUCK);
        flag(&mut shapes, Pos2::new(left, a), Pos2::new(left, b), Pos2::new(rect.left() - DEPTH, mid), j + 1);
        flag(&mut shapes, Pos2::new(right, a), Pos2::new(right, b), Pos2::new(rect.right() + DEPTH, mid), j);
    }
    shapes
}

/// The Viva Piñata HD logo, an RGBA PNG at twice the size the window draws it.
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

/// The size the window draws the logo at, in points.
const LOGO_SIZE: Vec2 = Vec2::new(360.0, 114.5);

/// The embedded logo as a texture, or why it could not be decoded.
fn logo_texture(ctx: &egui::Context) -> Result<egui::TextureHandle, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(LOGO_PNG));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| format!("The logo cannot be read: {e}."))?;
    let Some(size) = reader.output_buffer_size() else { return Err("The logo is too large to decode.".into()) };
    let mut rgba = vec![0; size];
    let info = reader.next_frame(&mut rgba).map_err(|e| format!("The logo cannot be decoded: {e}."))?;
    if info.color_type != png::ColorType::Rgba {
        return Err(format!("The logo decodes as {:?}, not RGBA.", info.color_type));
    }
    rgba.truncate(info.buffer_size());
    let image = egui::ColorImage::from_rgba_unmultiplied([info.width as usize, info.height as usize], &rgba);
    Ok(ctx.load_texture("logo", image, egui::TextureOptions::LINEAR))
}

/// "Viva Piñata HD" in the logo's colors, every letter outlined in dark ink like the game's logo.
fn title(ui: &mut egui::Ui) {
    let job = |color_of: &dyn Fn(usize, char) -> Color32| {
        let mut job = egui::text::LayoutJob::default();
        for (i, ch) in "Viva Piñata HD".chars().enumerate() {
            let format = egui::TextFormat { font_id: FontId::proportional(46.0), color: color_of(i, ch), ..Default::default() };
            job.append(&ch.to_string(), 0.0, format);
        }
        job
    };
    let colored = ui.painter().layout_job(job(&|i, ch| if ch == ' ' { Color32::TRANSPARENT } else { TITLE[i % TITLE.len()] }));
    let outline = ui.painter().layout_job(job(&|_, _| INK));
    let (rect, _) = ui.allocate_exact_size(colored.size() + Vec2::splat(8.0), egui::Sense::hover());
    let origin = rect.min + Vec2::splat(4.0);
    for (dx, dy) in [(-2.5, 0.0), (2.5, 0.0), (0.0, -2.5), (0.0, 2.5), (-1.8, -1.8), (1.8, -1.8), (-1.8, 1.8), (1.8, 1.8)] {
        ui.painter().galley(origin + Vec2::new(dx, dy), outline.clone(), INK);
    }
    ui.painter().galley(origin, colored, INK);
}

fn leaf_button(ui: &mut egui::Ui, text: &str, fill: Color32, rim: Color32, enabled: bool) -> bool {
    let button = egui::Button::new(RichText::new(text).size(22.0).color(Color32::WHITE))
        .fill(fill)
        .stroke(Stroke::new(3.0, rim))
        .corner_radius(20)
        .min_size(Vec2::new(180.0, 48.0));
    ui.add_enabled(enabled, button).clicked()
}

/// A row of choices for a fractional multiple: the presets, and the current value as one more
/// choice while it is none of them (a value written into vphd.ini by hand).
fn multiple_row(ui: &mut egui::Ui, label: &str, value: &mut f32, presets: &[(f32, &str)]) {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        let custom = (!presets.iter().any(|&(v, _)| v == *value)).then_some(*value);
        for &(v, text) in presets {
            ui.radio_value(value, v, text);
        }
        if let Some(v) = custom {
            ui.radio_value(value, v, format!("{v}× (from vphd.ini)"));
        }
    });
}

impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        backdrop(&ctx.layer_painter(egui::LayerId::background()), ctx.viewport_rect());
        let logo = self.logo.as_ref().map(|texture| texture.id());
        let mut page = |ui: &mut egui::Ui| {
            match logo {
                Some(id) => {
                    ui.add(egui::Image::from_texture(egui::load::SizedTexture::new(id, LOGO_SIZE)));
                }
                None => title(ui),
            }
            ui.add_space(28.0);
            let flags = ui.painter().add(egui::Shape::Noop);
            let panel = egui::Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(4.0, PANEL_RIM))
                .corner_radius(22)
                .inner_margin(egui::Margin { left: 22, right: 22, top: 18, bottom: 18 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.heading("Game folder");
                    ui.horizontal_wrapped(|ui| {
                        let shown =self.game.as_ref().map_or("not found".to_string(), |p| p.display().to_string());
                        ui.label(RichText::new(shown).size(15.0));
                        if ui.button("Browse…").clicked() {
                            self.choose_folder();
                        }
                    });
                    match &self.status {
                        Ok((build, large)) => ui.label(
                            RichText::new(format!(
                                "✔ Viva Piñata {build} is supported.{}",
                                if *large { " It can use 4 GB of memory for the HD textures." } else { "" }
                            ))
                            .color(LEAF_GREEN_DARK),
                        ),
                        Err(why) => ui.label(RichText::new(format!("✖ {why}")).color(LEAF_RED_DARK)),
                    };
                    let fresh = self.game.as_deref().map_or(install::Installed::No, install::installed) == install::Installed::No;
                    match &self.hardware {
                        Ok(hw) if fresh => ui.label(RichText::new(format!("{} The settings below are chosen for this PC.", hw.describe())).size(15.0)),
                        Ok(hw) => ui.label(RichText::new(hw.describe()).size(15.0)),
                        Err(why) => ui.label(RichText::new("This PC's hardware could not be read, so the settings start at those for a typical gaming PC.").size(15.0)).on_hover_text(why),
                    };
                    ui.add_space(8.0);
                    ui.heading("Picture");
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Supersampling:");
                        for (value, text) in [(1, "Off"), (2, "2×"), (3, "3×")] {
                            ui.radio_value(&mut self.options.supersample, value, text);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Texture filtering:");
                        for (value, text) in [(1, "Off"), (4, "4×"), (8, "8×"), (16, "16×")] {
                            ui.radio_value(&mut self.options.anisotropy, value, text);
                        }
                    });
                    multiple_row(
                        ui,
                        "Model detail distance:",
                        &mut self.options.detail_distance,
                        &[(1.0, "Game"), (2.0, "2× farther"), (4.0, "4×"), (8.0, "8×"), (16.0, "16×")],
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Shadows:");
                        for (value, text) in [(1, "Game"), (2, "Sharper (2×)"), (3, "Sharpest (3×)"), (4, "Ultra (4×)")] {
                            ui.radio_value(&mut self.options.shadow_scale, value, text);
                        }
                    });
                    multiple_row(
                        ui,
                        "Shadow distance:",
                        &mut self.options.shadow_distance,
                        &[(1.0, "Game"), (2.0, "2× farther"), (3.0, "3×"), (4.0, "4×")],
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Piñata fur:");
                        ui.radio_value(&mut self.options.fur_shells, 16, "Game (16 layers)");
                        ui.radio_value(&mut self.options.fur_shells, 32, "Fuller (32)");
                        ui.radio_value(&mut self.options.fur_shells, 64, "Fullest (64)");
                    });
                    ui.checkbox(&mut self.options.precise_timer, "Smooth 60 fps");
                    ui.checkbox(&mut self.options.soft_shadows, "Soft shadow edges (smooth instead of stepped)");
                    ui.checkbox(&mut self.options.sharp_text, "Sharp menu text");
                    ui.checkbox(&mut self.options.smooth_post_upscale, "Smooth bloom and depth of field");
                    ui.checkbox(&mut self.options.translate_cursor, "Keep the cursor lined up while supersampling");
                    ui.checkbox(&mut self.options.ambient_occlusion, "Ambient occlusion: soft shade in creases and corners (Optional ReShade)");
                    ui.checkbox(&mut self.options.sharpen, "Sharpening: AMD's contrast-adaptive sharpening (Optional ReShade)")
                        .on_hover_text(SHARPEN_AT_3X);
                    if self.options.sharpen && self.options.supersample >= 3 {
                        ui.label(RichText::new(SHARPEN_AT_3X).color(LEAF_RED));
                    }
                    let state = self.game.as_deref().map_or(install::Installed::No, install::installed);
                    if state == install::Installed::No || self.xlln_present {
                        ui.add_space(8.0);
                        ui.heading("Games for Windows LIVE");
                        if state == install::Installed::No && self.existing_xlive {
                            ui.radio_value(&mut self.use_xlln, true, "XLiveLessNess, offline");
                            ui.radio_value(&mut self.use_xlln, false, "Keep my current xlive.dll");
                        }
                        if self.use_xlln {
                            let limit = if self.keep.is_some() { xlive::MAX_NAME - xlive::CODE_LEN } else { xlive::MAX_NAME };
                            ui.horizontal(|ui| {
                                ui.label("Player name:");
                                let typed = ui.add(egui::TextEdit::singleline(&mut self.player).char_limit(limit).desired_width(200.0));
                                if typed.changed() {
                                    self.player.retain(|c| c.is_ascii_alphanumeric());
                                }
                            });
                            let keepable = self.accounts.iter().any(|a| xlive::reachable(a.xuid));
                            for account in &self.accounts {
                                if xlive::reachable(account.xuid) {
                                    ui.radio_value(&mut self.keep, Some(account.xuid), format!("Keep the saves of account {:016X}", account.xuid));
                                } else {
                                    ui.label(
                                        RichText::new(format!(
                                            "Account {:016X} is an online Games for Windows LIVE account. XLiveLessNess cannot open its saves.",
                                            account.xuid
                                        ))
                                        .size(15.0),
                                    );
                                }
                            }
                            if keepable {
                                ui.radio_value(&mut self.keep, None, "Start as a new player");
                            }
                            if self.keep.is_some() && self.player.len() > xlive::MAX_NAME - xlive::CODE_LEN {
                                self.player.truncate(xlive::MAX_NAME - xlive::CODE_LEN);
                            }
                            match self.player_name() {
                                Ok(name) => ui.label(RichText::new(format!("The game shows the player name {name}.")).size(15.0)),
                                Err(why) => ui.label(RichText::new(why).size(15.0).color(LEAF_RED_DARK)),
                            };
                        }
                    }
                    ui.add_space(10.0);
                    let ready = self.status.is_ok() && self.xlive_choice().is_ok();
                    ui.horizontal(|ui| {
                        match state {
                            install::Installed::BySetup | install::Installed::Otherwise => {
                                if leaf_button(ui, "Save settings", LEAF_GREEN, LEAF_GREEN_DARK, ready) {
                                    self.run(Action::Save);
                                }
                            }
                            install::Installed::No => {
                                if leaf_button(ui, "Install", LEAF_GREEN, LEAF_GREEN_DARK, ready) {
                                    self.run(Action::Install);
                                }
                            }
                        }
                        if leaf_button(ui, "Uninstall", LEAF_RED, LEAF_RED_DARK, state == install::Installed::BySetup) {
                            self.run(Action::Uninstall);
                        }
                    });
                    let reinstall = match state {
                        install::Installed::BySetup => Some("Reinstall files"),
                        install::Installed::Otherwise | install::Installed::No => None,
                    };
                    // A mod installed otherwise gets the 4 GB button while the game lacks the flag;
                    // for a game this setup cannot use, it is disabled and names the reason.
                    let four_gb: Option<Result<(), String>> = match (&self.status, state) {
                        (Ok((_, false)), install::Installed::Otherwise) => Some(Ok(())),
                        (Err(why), install::Installed::Otherwise) => Some(Err(why.clone())),
                        (Ok((_, true)), _) | (_, install::Installed::No | install::Installed::BySetup) => None,
                    };
                    if reinstall.is_some() || four_gb.is_some() {
                        ui.horizontal(|ui| {
                            if let Some(text) = reinstall
                                && ui.add_enabled(ready, egui::Button::new(text)).clicked()
                            {
                                self.run(Action::Install);
                            }
                            match &four_gb {
                                Some(Ok(())) => {
                                    if ui.button("Give the game 4 GB of memory").clicked() {
                                        self.run(Action::FourGb);
                                    }
                                }
                                Some(Err(why)) => {
                                    ui.add_enabled(false, egui::Button::new("Give the game 4 GB of memory")).on_disabled_hover_text(why);
                                }
                                None => {}
                            }
                        });
                    }
                });
            ui.painter().set(flags, egui::Shape::Vec(flag_border(panel.response.rect)));
            ui.add_space(32.0);
            egui::Frame::new().fill(Color32::from_rgba_unmultiplied(255, 255, 255, 200)).corner_radius(14).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(LOG_HEIGHT);
                egui::ScrollArea::vertical().max_height(LOG_HEIGHT).stick_to_bottom(true).show(ui, |ui| {
                    for (ok, line) in &self.log {
                        let color = if *ok { INK } else { LEAF_RED_DARK };
                        ui.label(RichText::new(line).size(15.0).color(color));
                    }
                });
            });
            ui.add_space(GRASS_ROOM);
        };
        let margin = egui::Margin { left: 38, right: 38, top: 16, bottom: 0 };
        let height = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| egui::Frame::NONE.inner_margin(margin).show(ui, &mut page)).content_size.y)
            .inner;
        self.fit_window(&ctx, height);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_holds_the_whole_page_when_it_fits_and_as_much_as_fits_when_not() {
        assert_eq!(window_fit(900.0, 1440.0, 40.0), (900.0, 222.0), "the whole page, centered above the taskbar");
        assert_eq!(window_fit(900.0, 864.0, 40.0), (768.0, 0.0), "a 1080p screen at 125%: the page scrolls in a window at the top");
    }

    #[test]
    fn settings_are_listed_as_an_english_sentence_starts() {
        assert_eq!(capitalized(&and_list(&["piñata fur"])), "Piñata fur");
        assert_eq!(capitalized(&and_list(&["supersampling", "shadows"])), "Supersampling and shadows");
        assert_eq!(and_list(&["supersampling", "shadows", "piñata fur"]), "supersampling, shadows and piñata fur");
        assert_eq!(capitalized(""), "");
    }
}
