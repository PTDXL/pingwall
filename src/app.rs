use crate::alerts;
use crate::config::{Config, Favorite, PopupMode, StartupMode, Theme};
use crate::engine::{self, Handle, Hop, Msg, ProbeKind, Settings, Status};
use crossbeam_channel::{Receiver, Sender};
use egui::{
    vec2, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, Rect,
    RichText, ScrollArea, Sense, TextEdit, UiBuilder, ViewportBuilder, ViewportCommand, ViewportId,
};
use std::collections::VecDeque;
use std::time::Instant;

const MAX_LINES: usize = 1000;

pub struct Probe {
    pub id: u64,
    pub run_id: u64,
    pub host: String,
    pub label: Option<String>,
    pub kind: ProbeKind,
    pub status: Status,
    pub major: Option<bool>, // Some(true)=up, Some(false)=down
    pub lines: VecDeque<String>,
    pub text: String,
    pub sent: u64,
    pub recv: u64,
    pub lost: u64,
    pub stat_changed: f64,
    pub handle: Option<Handle>,
    pub running_host: String,
    pub edit_host: bool,
    pub focus_host: bool,
    pub isolated: bool,
}

impl Probe {
    fn new(id: u64, host: String, label: Option<String>) -> Self {
        Probe {
            id,
            run_id: 0,
            host,
            label,
            kind: ProbeKind::Ping,
            status: Status::Inactive,
            major: None,
            lines: VecDeque::new(),
            text: String::new(),
            sent: 0,
            recv: 0,
            lost: 0,
            stat_changed: -10.0,
            handle: None,
            running_host: String::new(),
            edit_host: false,
            focus_host: false,
            isolated: false,
        }
    }
    pub fn running(&self) -> bool {
        self.handle.is_some()
    }
    pub fn is_comment(&self) -> bool {
        self.host.trim_start().starts_with('#')
    }
    fn push_line(&mut self, s: String) {
        self.lines.push_back(s);
        if self.lines.len() > MAX_LINES {
            self.lines.pop_front();
            self.text = self.lines.iter().cloned().collect::<Vec<_>>().join("\n");
        } else {
            if !self.text.is_empty() {
                self.text.push('\n');
            }
            self.text.push_str(self.lines.back().unwrap());
        }
    }
    fn clear_output(&mut self) {
        self.lines.clear();
        self.text.clear();
        self.sent = 0;
        self.recv = 0;
        self.lost = 0;
    }
    /// Line as it appears in multi-input / favorites: "host # label".
    fn as_line(&self) -> String {
        match &self.label {
            Some(l) if !self.is_comment() => format!("{} # {}", self.host.trim(), l),
            _ => self.host.trim().to_string(),
        }
    }
}

/// Parse a multi-input / favorite line into (host, label).
fn parse_line(line: &str) -> Option<(String, Option<String>)> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    if t.starts_with('#') {
        return Some((t.to_string(), None));
    }
    match t.split_once('#') {
        Some((h, l)) if !h.trim().is_empty() => {
            let l = l.trim();
            Some((h.trim().to_string(), (!l.is_empty()).then(|| l.to_string())))
        }
        _ => Some((t.to_string(), None)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Up,
    Down,
    Start,
    Stop,
}

impl EventKind {
    fn name(self) -> &'static str {
        match self {
            EventKind::Up => "Up",
            EventKind::Down => "Down",
            EventKind::Start => "Start",
            EventKind::Stop => "Stop",
        }
    }
}

pub struct HistEntry {
    pub time: jiff::ZonedDateTime,
    pub host: String,
    pub alias: String,
    pub kind: EventKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OptTab {
    Monitoring,
    Advanced,
    Popups,
    Email,
    Sounds,
    Logging,
    Window,
    Startup,
    Appearance,
}

const TABS: [(OptTab, &str); 9] = [
    (OptTab::Monitoring, "Monitoring"),
    (OptTab::Advanced, "Advanced"),
    (OptTab::Popups, "Popups"),
    (OptTab::Email, "Email"),
    (OptTab::Sounds, "Sounds"),
    (OptTab::Logging, "Logging"),
    (OptTab::Window, "Window"),
    (OptTab::Startup, "Startup"),
    (OptTab::Appearance, "Appearance"),
];

struct OptionsState {
    draft: Config,
    tab: OptTab,
    save_defaults: bool,
    error: Option<String>,
    email_test: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    email_result: Option<String>,
    edit_theme: usize,
}

#[derive(Default)]
struct TraceWin {
    open: bool,
    host: String,
    run_id: u64,
    handle: Option<Handle>,
    hops: Vec<Hop>,
    status: Option<Status>,
    message: String,
}

#[derive(Default)]
struct FloodWin {
    open: bool,
    host: String,
    run_id: u64,
    handle: Option<Handle>,
    sent: u64,
    recv: u64,
    started: Option<Instant>,
    stopped_after: Option<f64>,
    message: String,
}

#[derive(Default)]
struct HistoryWin {
    open: bool,
    filter: String,
    show: [bool; 4],
    sort_col: usize,
    sort_desc: bool,
    message: String,
}

#[derive(Default)]
struct FavMgr {
    open: bool,
    selected: Option<usize>,
    hosts_text: String,
}

#[derive(Default)]
struct AliasMgr {
    open: bool,
    new_host: String,
    new_alias: String,
}

pub struct App {
    pub cfg: Config,
    probes: Vec<Probe>,
    columns: usize,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    next_id: u64,
    history: Vec<HistEntry>,
    options: Option<OptionsState>,
    multi: Option<String>,
    history_win: HistoryWin,
    help_open: bool,
    fav_mgr: FavMgr,
    alias_mgr: AliasMgr,
    save_fav: Option<(String, String)>,
    alias_edit: Option<(String, String)>,
    type_menu: Option<(u64, egui::Pos2)>,
    trace: TraceWin,
    flood: FloodWin,
    drag: Option<usize>,
    toast: Option<(String, f64)>,
    applied_on_top: Option<bool>,
    applied_dark: Option<bool>,
    ctx: egui::Context,
    shot_sent: bool,
}

pub struct StartArgs {
    pub hosts: Vec<String>,
    pub interval: Option<u32>,
    pub timeout: Option<u32>,
    pub minimized: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, mut cfg: Config, args: StartArgs) -> Self {
        if let Some(i) = args.interval {
            cfg.ping_interval = i.max(1);
            cfg.interval_unit = crate::config::IntervalUnit::Seconds;
        }
        if let Some(w) = args.timeout {
            cfg.ping_timeout = w.clamp(1, 99);
        }
        if args.minimized {
            cc.egui_ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        let (tx, rx) = crossbeam_channel::unbounded();
        let mut app = App {
            cfg,
            probes: Vec::new(),
            columns: 2,
            tx,
            rx,
            next_id: 1,
            history: Vec::new(),
            options: None,
            multi: None,
            history_win: HistoryWin {
                show: [true; 4],
                sort_desc: true,
                ..Default::default()
            },
            help_open: false,
            fav_mgr: FavMgr::default(),
            alias_mgr: AliasMgr::default(),
            save_fav: None,
            alias_edit: None,
            type_menu: None,
            trace: TraceWin::default(),
            flood: FloodWin::default(),
            drag: None,
            toast: None,
            applied_on_top: None,
            applied_dark: None,
            ctx: cc.egui_ctx.clone(),
            shot_sent: false,
        };
        if !args.hosts.is_empty() {
            app.set_probes_from_lines(&args.hosts.join("\n"), None);
        } else {
            match app.cfg.startup_mode {
                StartupMode::EmptyProbes => {
                    for _ in 0..app.cfg.startup_probes.clamp(1, 99) {
                        app.add_probe(String::new(), None);
                    }
                    app.columns = app.cfg.startup_columns.clamp(1, 10);
                }
                StartupMode::MultiInput => {
                    app.add_probe(String::new(), None);
                    app.multi = Some(String::new());
                }
                StartupMode::Favorite => {
                    let name = app.cfg.startup_favorite.clone();
                    if !app.load_favorite(&name) {
                        app.add_probe(String::new(), None);
                    }
                }
            }
        }
        app
    }

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn add_probe(&mut self, host: String, label: Option<String>) -> usize {
        let id = self.new_id();
        self.probes.push(Probe::new(id, host, label));
        self.probes.len() - 1
    }

    fn display_name(&self, p: &Probe) -> Option<String> {
        p.label.clone().or_else(|| self.cfg.alias_for(&p.host).cloned())
    }

    fn record(&mut self, host: &str, kind: EventKind) {
        let alias = self.cfg.alias_for(host).cloned().unwrap_or_default();
        alerts::log_status(&self.cfg, host, &alias, kind.name());
        self.history.push(HistEntry {
            time: jiff::ZonedDateTime::now(),
            host: host.to_string(),
            alias,
            kind,
        });
    }

    fn start(&mut self, i: usize) {
        let host = self.probes[i].host.trim().to_string();
        if host.is_empty() || self.probes[i].is_comment() || self.probes[i].running() {
            return;
        }
        let run_id = self.new_id();
        let settings = Settings::from_config(&self.cfg);
        let p = &mut self.probes[i];
        p.clear_output();
        p.status = Status::Inactive;
        p.major = None;
        p.run_id = run_id;
        p.running_host = host.clone();
        p.edit_host = false;
        p.handle = Some(engine::spawn(run_id, p.kind, host.clone(), settings, self.tx.clone(), self.ctx.clone()));
        if p.kind == ProbeKind::Ping {
            self.record(&host, EventKind::Start);
        }
    }

    fn stop(&mut self, i: usize) {
        let p = &mut self.probes[i];
        if let Some(h) = p.handle.take() {
            h.stop();
            p.run_id = 0;
            if p.kind == ProbeKind::Ping {
                p.status = Status::Inactive;
                let host = p.running_host.clone();
                self.record(&host, EventKind::Stop);
            }
        }
    }

    fn toggle(&mut self, i: usize) {
        if self.probes[i].running() {
            self.stop(i)
        } else {
            self.start(i)
        }
    }

    fn active_count(&self) -> usize {
        self.probes.iter().filter(|p| p.running() && p.kind == ProbeKind::Ping).count()
    }

    fn start_stop_all(&mut self) {
        if self.active_count() > 0 {
            for i in 0..self.probes.len() {
                if self.probes[i].kind == ProbeKind::Ping {
                    self.stop(i);
                }
            }
        } else {
            for i in 0..self.probes.len() {
                if self.probes[i].kind == ProbeKind::Ping {
                    self.start(i);
                }
            }
        }
    }

    fn probes_as_text(&self) -> String {
        self.probes
            .iter()
            .filter(|p| !p.host.trim().is_empty())
            .map(|p| p.as_line())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn set_probes_from_lines(&mut self, text: &str, columns: Option<usize>) {
        for i in 0..self.probes.len() {
            self.stop(i);
        }
        self.probes.clear();
        let lines: Vec<_> = text.lines().filter_map(parse_line).collect();
        for (h, l) in lines {
            let i = self.add_probe(h, l);
            self.start(i);
        }
        if self.probes.is_empty() {
            self.add_probe(String::new(), None);
        }
        let n = self.probes.len();
        self.columns = columns
            .unwrap_or_else(|| (n as f64).sqrt().ceil() as usize)
            .clamp(1, 10);
    }

    fn load_favorite(&mut self, name: &str) -> bool {
        if let Some(f) = self.cfg.favorites.iter().find(|f| f.name == name).cloned() {
            self.set_probes_from_lines(&f.hosts.join("\n"), Some(f.columns));
            true
        } else {
            false
        }
    }

    fn save_cfg(&mut self) {
        if let Err(e) = self.cfg.save() {
            self.toast(format!("Could not save settings: {e}"));
        }
    }

    fn toast(&mut self, s: String) {
        self.toast = Some((s, self.ctx.input(|i| i.time)));
    }

    // ------------------------------------------------------------------ messages

    fn drain(&mut self, now: f64) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Line(id, s) => {
                    if id == self.trace.run_id {
                        self.trace.message = s;
                    } else if id == self.flood.run_id {
                        self.flood.message = s;
                    } else if let Some(p) = self.probes.iter_mut().find(|p| p.run_id == id) {
                        alerts::log_output(&self.cfg, &p.running_host, &s);
                        p.push_line(s);
                    }
                }
                Msg::Stats(id, s, r, l) => {
                    if let Some(p) = self.probes.iter_mut().find(|p| p.run_id == id) {
                        if (s, r, l) != (p.sent, p.recv, p.lost) {
                            p.stat_changed = now;
                        }
                        p.sent = s;
                        p.recv = r;
                        p.lost = l;
                    }
                }
                Msg::Status(id, st) => {
                    if id == self.trace.run_id {
                        self.trace.status = Some(st);
                    } else if let Some(i) = self.probes.iter().position(|p| p.run_id == id) {
                        self.on_status(i, st);
                    }
                }
                Msg::Hop(id, hop) => {
                    if id == self.trace.run_id {
                        self.trace.hops.push(hop);
                    }
                }
                Msg::Flood(id, s, r) => {
                    if id == self.flood.run_id {
                        self.flood.sent = s;
                        self.flood.recv = r;
                    }
                }
                Msg::Stopped(id) => {
                    if id == self.trace.run_id {
                        self.trace.handle = None;
                    } else if id == self.flood.run_id {
                        self.flood.handle = None;
                    } else if let Some(p) = self.probes.iter_mut().find(|p| p.run_id == id) {
                        // DNS / traceroute probes end on their own and keep their result color.
                        p.handle = None;
                    }
                }
            }
        }
    }

    fn on_status(&mut self, i: usize, st: Status) {
        let p = &mut self.probes[i];
        p.status = st;
        if p.kind != ProbeKind::Ping {
            return;
        }
        let major = match st {
            Status::Up | Status::Slow => Some(true),
            Status::Down => Some(false),
            _ => None,
        };
        let Some(m) = major else { return };
        if p.major == Some(m) {
            return;
        }
        let was_down = p.major == Some(false);
        p.major = Some(m);
        let host = p.running_host.clone();
        let name = self.display_name(&self.probes[i]).unwrap_or_else(|| host.clone());
        self.record(&host, if m { EventKind::Up } else { EventKind::Down });
        // Alerts: on going down, and on coming back up after being down.
        if m && !was_down {
            return;
        }
        let word = if m { "up" } else { "down" };
        let show_popup = match self.cfg.popup_mode {
            PopupMode::Always => true,
            PopupMode::Never => false,
            PopupMode::WhenMinimized => self.ctx.input(|i| {
                let v = i.viewport();
                v.minimized == Some(true) || v.focused == Some(false)
            }),
        };
        if show_popup {
            let close = self.cfg.popup_auto_close.then_some(self.cfg.popup_close_secs.max(1));
            let title = format!("{name} 🠖 {word}");
            let ts = jiff::ZonedDateTime::now().strftime("%H:%M:%S");
            let body = if name != host { format!("{host} is {word} ({ts})") } else { format!("Host is {word} ({ts})") };
            alerts::popup(&title, &body, close);
        }
        if m && self.cfg.sound_up {
            alerts::play_sound(&self.cfg.sound_up_file, true);
        }
        if !m && self.cfg.sound_down {
            alerts::play_sound(&self.cfg.sound_down_file, false);
        }
        if self.cfg.email_enabled {
            let ts = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S");
            let subject = format!("PingWall: {name} is {word}");
            let body = format!("{name} ({host}) changed status to {word} at {ts}.\n\n-- PingWall");
            let _ = alerts::send_email(&self.cfg, subject, body);
        }
    }

    // ------------------------------------------------------------------ keyboard

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{KeyboardShortcut, Modifiers};
        let ks = |m, k| KeyboardShortcut::new(m, k);
        let n = Modifiers::NONE;
        let c = Modifiers::COMMAND;
        if ctx.input_mut(|i| i.consume_shortcut(&ks(n, Key::F1))) {
            self.help_open = true;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&ks(n, Key::F2))) {
            self.open_multi();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&ks(n, Key::F10))) {
            self.open_options();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&ks(n, Key::F12))) {
            self.history_win.open = true;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&ks(c, Key::T))) {
            self.trace.open = true;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&ks(c, Key::F))) {
            self.flood.open = true;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&ks(c, Key::N))) {
            new_instance();
        }
    }

    fn open_multi(&mut self) {
        self.multi = Some(self.probes_as_text());
    }

    fn open_options(&mut self) {
        let edit_theme = self.cfg.themes.iter().position(|t| t.name == self.cfg.theme).unwrap_or(0);
        self.options = Some(OptionsState {
            draft: self.cfg.clone(),
            tab: OptTab::Monitoring,
            save_defaults: true,
            error: None,
            email_test: None,
            email_result: None,
            edit_theme,
        });
    }

    // ------------------------------------------------------------------ toolbar

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if ui.button("➕ Add").on_hover_text("Add a probe").clicked() {
                self.add_probe(String::new(), None);
            }
            ui.separator();
            ui.label("Columns:");
            ui.add(egui::Slider::new(&mut self.columns, 1..=10).step_by(1.0));
            ui.separator();
            let active = self.active_count();
            let label = if active == 0 { "▶ Start All" } else { "■ Stop All" };
            if ui.button(label).clicked() {
                self.start_stop_all();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(RichText::new(" ☰ ").size(16.0), |ui| self.main_menu(ui));
            });
        });
    }

    fn main_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(220.0);
        if ui.add(Button::new("⚙ Options").shortcut_text("F10")).clicked() {
            self.open_options();
            ui.close();
        }
        if ui.add(Button::new("☰ Multi-input").shortcut_text("F2")).clicked() {
            self.open_multi();
            ui.close();
        }
        if ui.add(Button::new("🕓 Status history").shortcut_text("F12")).clicked() {
            self.history_win.open = true;
            ui.close();
        }
        ui.separator();
        ui.menu_button("★ Favorites", |ui| {
            ui.set_min_width(200.0);
            if ui.button("Save to favorites…").clicked() {
                self.save_fav = Some((String::new(), String::new()));
                ui.close();
            }
            if ui.button("Manage favorites…").clicked() {
                self.fav_mgr.open = true;
                ui.close();
            }
            if !self.cfg.favorites.is_empty() {
                ui.separator();
            }
            let mut groups: Vec<String> = self.cfg.favorites.iter().map(|f| f.group.clone()).collect();
            groups.sort();
            groups.dedup();
            let mut load = None;
            for g in groups {
                let favs: Vec<String> = self
                    .cfg
                    .favorites
                    .iter()
                    .filter(|f| f.group == g)
                    .map(|f| f.name.clone())
                    .collect();
                if g.is_empty() {
                    for f in favs {
                        if ui.button(&f).clicked() {
                            load = Some(f);
                            ui.close();
                        }
                    }
                } else {
                    ui.menu_button(format!("📁 {g}"), |ui| {
                        for f in favs {
                            if ui.button(&f).clicked() {
                                load = Some(f);
                                ui.close();
                            }
                        }
                    });
                }
            }
            if let Some(f) = load {
                self.load_favorite(&f);
            }
        });
        ui.menu_button("🏷 Aliases", |ui| {
            ui.set_min_width(200.0);
            if ui.button("Manage aliases…").clicked() {
                self.alias_mgr.open = true;
                ui.close();
            }
            if !self.cfg.aliases.is_empty() {
                ui.separator();
            }
            let mut add = None;
            for (h, a) in &self.cfg.aliases {
                if ui.button(format!("{a}  ({h})")).clicked() {
                    add = Some(h.clone());
                    ui.close();
                }
            }
            if let Some(h) = add {
                // Reuse an empty probe if there is one, like the original.
                let i = match self.probes.iter().position(|p| p.host.trim().is_empty() && !p.running()) {
                    Some(i) => {
                        self.probes[i].host = h;
                        i
                    }
                    None => self.add_probe(h, None),
                };
                self.start(i);
            }
        });
        ui.menu_button("💬 Popup alerts", |ui| {
            let mut m = self.cfg.popup_mode;
            ui.radio_value(&mut m, PopupMode::Never, "Never");
            ui.radio_value(&mut m, PopupMode::WhenMinimized, "When minimized");
            ui.radio_value(&mut m, PopupMode::Always, "Always");
            if m != self.cfg.popup_mode {
                self.cfg.popup_mode = m;
                self.save_cfg();
            }
        });
        ui.separator();
        if ui.add(Button::new("⤳ Traceroute").shortcut_text("Ctrl+T")).clicked() {
            self.trace.open = true;
            ui.close();
        }
        if ui.add(Button::new("🌊 Flood host").shortcut_text("Ctrl+F")).clicked() {
            self.flood.open = true;
            ui.close();
        }
        if ui.add(Button::new("🗗 New window").shortcut_text("Ctrl+N")).clicked() {
            new_instance();
            ui.close();
        }
        ui.separator();
        if ui.add(Button::new("❓ Help").shortcut_text("F1")).clicked() {
            self.help_open = true;
            ui.close();
        }
    }

    // ------------------------------------------------------------------ grid

    fn grid(&mut self, ui: &mut egui::Ui, theme: &Theme, now: f64) {
        let n = self.probes.len();
        let avail = ui.available_rect_before_wrap();
        ui.allocate_rect(avail, Sense::hover());
        if n == 0 {
            return;
        }
        let cols = self.columns.clamp(1, 10).min(n);
        let rows = n.div_ceil(cols);
        let w = avail.width() / cols as f32;
        let h = avail.height() / rows as f32;
        let sp = self.cfg.probe_spacing.clamp(0.0, 20.0);
        let mut rects = Vec::with_capacity(n);
        let mut actions = Vec::new();
        for i in 0..n {
            let (r, c) = (i / cols, i % cols);
            let rect = Rect::from_min_size(
                avail.min + vec2(c as f32 * w, r as f32 * h),
                vec2(w, h),
            )
            .shrink(sp);
            rects.push(rect);
            if let Some(a) = self.tile(ui, i, rect, theme, now) {
                actions.push((i, a));
            }
        }

        // Drag to reorder.
        if let Some(from) = self.drag {
            if let Some(pos) = ui.ctx().pointer_interact_pos() {
                if let Some(to) = rects.iter().position(|r| r.contains(pos)) {
                    if to != from {
                        ui.painter().rect_stroke(
                            rects[to],
                            4.0,
                            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if ui.input(|i| i.pointer.any_released()) {
                        let p = self.probes.remove(from);
                        self.probes.insert(to, p);
                        self.drag = None;
                    }
                }
            }
            if !ui.input(|i| i.pointer.any_down()) {
                self.drag = None;
            }
        }

        for (i, a) in actions.into_iter().rev() {
            match a {
                TileAction::Toggle => self.toggle(i),
                TileAction::Close => {
                    self.stop(i);
                    self.probes.remove(i);
                }
                TileAction::Alias => {
                    let h = self.probes[i].host.trim().to_string();
                    let cur = self.cfg.alias_for(&h).cloned().unwrap_or_default();
                    self.alias_edit = Some((h, cur));
                }
                TileAction::Isolate => self.probes[i].isolated = true,
                TileAction::TypeMenu(pos) => self.type_menu = Some((self.probes[i].id, pos)),
                TileAction::Drag => self.drag = Some(i),
            }
        }
    }

    fn tile(&mut self, ui: &mut egui::Ui, i: usize, rect: Rect, theme: &Theme, now: f64) -> Option<TileAction> {
        let hovered = ui.rect_contains_pointer(rect);
        let alias = self.display_name(&self.probes[i]);
        let p = &mut self.probes[i];
        let comment = p.is_comment() && !p.edit_host;
        let (bg, fg) = if comment {
            theme.comment
        } else {
            match p.status {
                Status::Inactive => theme.inactive,
                Status::Up => theme.up,
                Status::Down => theme.down,
                Status::Slow => theme.slow,
                Status::Indeterminate => theme.indeterminate,
                Status::Error => theme.error,
            }
        };
        let bg = rgba(bg);
        let fg = rgba(fg);
        ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
        let mut action = None;
        let inner = rect.shrink2(vec2(6.0, 3.0));

        if comment {
            let resp = ui.interact(rect, ui.scope_id().with(("comment", p.id)), Sense::click());
            let text = p.host.trim_start().trim_start_matches('#').trim();
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(15.0),
                fg,
            );
            if hovered {
                self.title_bar(ui, i, rect, fg, &mut action, false);
            }
            if resp.clicked() {
                let p = &mut self.probes[i];
                p.edit_host = true;
                p.focus_host = true;
            }
            return action;
        }

        let p = &mut self.probes[i];
        let width = inner.width();
        let show_stats = p.kind == ProbeKind::Ping && p.sent > 0;
        let title_h = 16.0;
        let bottom_h = 26.0;
        let stats_h = if show_stats { 17.0 } else { 0.0 };
        let out_font = if width < 280.0 { 11.5 } else { 12.0 };
        let bottom_rect = Rect::from_min_max(egui::pos2(inner.min.x, inner.max.y - bottom_h), inner.max);
        let stats_rect = Rect::from_min_max(
            egui::pos2(inner.min.x, bottom_rect.min.y - stats_h),
            egui::pos2(inner.max.x, bottom_rect.min.y),
        );
        let out_rect = Rect::from_min_max(
            egui::pos2(inner.min.x, inner.min.y + title_h),
            egui::pos2(inner.max.x, stats_rect.min.y - 1.0),
        );
        let clip = ui.clip_rect();
        let zone = |ui: &mut egui::Ui, r: Rect, layout: Layout| {
            let mut c = ui.new_child(UiBuilder::new().max_rect(r).layout(layout));
            c.set_clip_rect(r.intersect(clip));
            c.visuals_mut().override_text_color = Some(fg);
            c.spacing_mut().scroll.fade.strength = 0.0;
            c
        };

        if out_rect.height() > 8.0 {
            let mut ou = zone(ui, out_rect, Layout::top_down(Align::Min));
            ScrollArea::vertical()
                .id_salt(("out", p.id))
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .max_height(out_rect.height())
                .show(&mut ou, |ui| {
                    let mut s = p.text.as_str();
                    ui.add(
                        TextEdit::multiline(&mut s)
                            .font(FontId::monospace(out_font))
                            .text_color(fg)
                            .frame(Frame::NONE)
                            .margin(Margin::ZERO)
                            .desired_rows(1)
                            .desired_width(f32::INFINITY),
                    );
                });
        }

        if show_stats {
            let flash = (now - p.stat_changed) < 0.3;
            let c = if flash { fg.gamma_multiply(0.75) } else { fg };
            let mut su = zone(ui, stats_rect, Layout::left_to_right(Align::Center));
            let f = FontId::proportional(12.0);
            if width > 230.0 {
                let gap = ((width - 230.0) / 6.0).clamp(6.0, 16.0);
                su.spacing_mut().item_spacing.x = gap;
                su.label(RichText::new(format!("Sent: {}", p.sent)).font(f.clone()).color(c).strong());
                su.label(RichText::new(format!("Received: {}", p.recv)).font(f.clone()).color(c).strong());
                su.label(RichText::new(format!("Lost: {}", p.lost)).font(f).color(c).strong());
            } else {
                su.label(RichText::new(format!("↑{}  ↓{}", p.sent, p.recv)).font(f).color(c).strong());
            }
        }

        // Bottom row: glyph, type, host, button.
        let host_size = (width / 24.0).clamp(13.0, 18.0);
        let running = p.running();
        {
            let ui = &mut zone(ui, bottom_rect, Layout::left_to_right(Align::Center));
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(RichText::new(p.status.glyph()).size(14.0).color(fg));
            let tr = ui.add_enabled(
                !running,
                Button::new(RichText::new(p.kind.label()).size(11.0).color(fg)).frame(false),
            );
            if tr.on_hover_text("Probe type (or type \"/\" in an empty box)").clicked() {
                action = Some(TileAction::TypeMenu(rect.left_bottom()));
            }
            let narrow = width < 260.0;
            let btn_w = if narrow { 30.0 } else { 78.0 };
            let field_w = (ui.available_width() - btn_w - 6.0).max(30.0);
            let show_alias = alias.is_some() && !p.edit_host && !p.host.trim().is_empty();
            if show_alias {
                let r = ui.add_sized(
                    vec2(field_w, bottom_h - 4.0),
                    Button::new(RichText::new(alias.clone().unwrap()).size(host_size).strong().color(fg))
                        .frame(false),
                );
                if r.on_hover_text(p.host.trim()).clicked() && !running {
                    p.edit_host = true;
                    p.focus_host = true;
                }
            } else {
                let mut te = TextEdit::singleline(&mut p.host)
                    .hint_text(p.kind.hint())
                    .font(FontId::proportional(host_size))
                    .desired_width(field_w);
                if running {
                    te = te.text_color(fg);
                }
                let r = ui.add_enabled(!running, te);
                if p.focus_host {
                    r.request_focus();
                    p.focus_host = false;
                }
                if r.changed() && p.host == "/" {
                    p.host.clear();
                    action = Some(TileAction::TypeMenu(rect.left_bottom()));
                }
                if r.lost_focus() {
                    p.edit_host = false;
                    if ui.input(|i| i.key_pressed(Key::Enter)) {
                        action = Some(TileAction::Toggle);
                    }
                }
            }
            let (icon, word) = if running { ("■", "Stop") } else { ("▶", p.kind.button()) };
            let txt = if narrow { icon.to_string() } else { format!("{icon} {word}") };
            let enabled = !p.host.trim().is_empty() || running;
            if ui
                .add_enabled(enabled, Button::new(RichText::new(txt).color(fg)).fill(shade(bg, 0.82)).min_size(vec2(btn_w, 22.0)))
                .clicked()
            {
                action = Some(TileAction::Toggle);
            }
        }

        if hovered {
            self.title_bar(ui, i, rect, fg, &mut action, true);
        }
        action
    }

    fn title_bar(&mut self, ui: &mut egui::Ui, i: usize, rect: Rect, fg: Color32, action: &mut Option<TileAction>, buttons: bool) {
        let p = &self.probes[i];
        let band = Rect::from_min_size(rect.min, vec2(rect.width(), 20.0));
        ui.painter().rect_filled(
            band,
            CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 },
            Color32::from_black_alpha(28),
        );
        let grip = Rect::from_min_size(band.min, vec2(band.width() - 80.0, 20.0));
        let gr = ui.interact(grip, ui.scope_id().with(("grip", p.id)), Sense::drag());
        ui.painter().text(
            band.left_center() + vec2(6.0, 0.0),
            Align2::LEFT_CENTER,
            "⠿",
            FontId::proportional(14.0),
            fg.gamma_multiply(0.8),
        );
        if gr.drag_started() {
            *action = Some(TileAction::Drag);
        }
        if gr.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(band.shrink2(vec2(4.0, 0.0)))
                .layout(Layout::right_to_left(Align::Center)),
        );
        child.spacing_mut().item_spacing.x = 2.0;
        let small = |s: &str| Button::new(RichText::new(s).size(12.0).color(fg)).frame(false);
        if child.add(small("✖")).on_hover_text("Remove probe").clicked() {
            *action = Some(TileAction::Close);
        }
        if buttons {
            if child.add(small("🗗")).on_hover_text("Isolated view").clicked() {
                *action = Some(TileAction::Isolate);
            }
            let has_host = !p.host.trim().is_empty();
            if child.add_enabled(has_host, small("✏")).on_hover_text("Edit alias").clicked() {
                *action = Some(TileAction::Alias);
            }
        }
    }

    // ------------------------------------------------------------------ windows

    fn type_menu_ui(&mut self, ctx: &egui::Context) {
        let Some((id, pos)) = self.type_menu else { return };
        let mut chosen = None;
        let mut close = false;
        let resp = egui::Area::new(egui::Id::unique("type_menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos + vec2(4.0, -96.0))
            .show(ctx, |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(150.0);
                    for (k, t) in [
                        (ProbeKind::Ping, "📶  Ping / TCP port"),
                        (ProbeKind::Dns, "🔎  DNS lookup"),
                        (ProbeKind::Traceroute, "⤳  Traceroute"),
                    ] {
                        if ui.selectable_label(false, t).clicked() {
                            chosen = Some(k);
                        }
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) || resp.response.clicked_elsewhere() {
            close = true;
        }
        if let Some(k) = chosen {
            if let Some(p) = self.probes.iter_mut().find(|p| p.id == id) {
                if !p.running() {
                    if p.kind != k {
                        p.clear_output();
                        p.status = Status::Inactive;
                    }
                    p.kind = k;
                    p.focus_host = true;
                    p.edit_host = true;
                }
            }
            close = true;
        }
        if close {
            self.type_menu = None;
        }
    }

    fn alias_dialog(&mut self, ctx: &egui::Context) {
        let Some((host, mut alias)) = self.alias_edit.take() else { return };
        let mut keep = true;
        let mut save = false;
        egui::Modal::new(egui::Id::unique("alias_modal")).show(ctx, |ui| {
            ui.heading("Edit alias");
            ui.label(format!("Host: {host}"));
            let r = ui.add(TextEdit::singleline(&mut alias).hint_text("Friendly name").desired_width(260.0));
            r.request_focus();
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                save = true;
            }
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    save = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    keep = false;
                }
            });
        });
        if save {
            let k = host.trim().to_lowercase();
            if alias.trim().is_empty() {
                self.cfg.aliases.remove(&k);
            } else {
                self.cfg.aliases.insert(k, alias.trim().to_string());
            }
            self.save_cfg();
            keep = false;
        }
        if keep {
            self.alias_edit = Some((host, alias));
        }
    }

    fn save_fav_dialog(&mut self, ctx: &egui::Context) {
        let Some((mut name, mut group)) = self.save_fav.take() else { return };
        let mut keep = true;
        let mut save = false;
        egui::Modal::new(egui::Id::unique("savefav_modal")).show(ctx, |ui| {
            ui.heading("Save to favorites");
            egui::Grid::new("sf").num_columns(2).show(ui, |ui| {
                ui.label("Name:");
                ui.add(TextEdit::singleline(&mut name).desired_width(240.0));
                ui.end_row();
                ui.label("Group (optional):");
                ui.add(TextEdit::singleline(&mut group).desired_width(240.0));
                ui.end_row();
            });
            if self.cfg.favorites.iter().any(|f| f.name == name.trim()) {
                ui.colored_label(ui.visuals().warn_fg_color, "A favorite with this name exists and will be replaced.");
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!name.trim().is_empty(), Button::new("Save")).clicked() {
                    save = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    keep = false;
                }
            });
        });
        if save {
            let hosts: Vec<String> = self.probes_as_text().lines().map(String::from).collect();
            let fav = Favorite {
                name: name.trim().to_string(),
                group: group.trim().to_string(),
                hosts,
                columns: self.columns,
            };
            self.cfg.favorites.retain(|f| f.name != fav.name);
            self.cfg.favorites.push(fav);
            self.cfg.favorites.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            self.save_cfg();
            keep = false;
        }
        if keep {
            self.save_fav = Some((name, group));
        }
    }

    fn viewport<R>(&mut self, ctx: &egui::Context, key: &str, title: &str, size: [f32; 2], f: impl FnOnce(&mut Self, &mut egui::Ui) -> R) -> bool {
        let mut f = Some(f);
        let mut open = true;
        let vb = ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(size)
            .with_min_inner_size([size[0] * 0.6, size[1] * 0.5])
            .with_app_id("pingwall");
        ctx.show_viewport_immediate(ViewportId::from_hash_of(key), vb, |ui, _class| {
            if ui.input(|i| i.viewport().close_requested()) {
                open = false;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                if let Some(f) = f.take() {
                    f(self, ui);
                }
            });
        });
        open
    }

    fn windows(&mut self, ctx: &egui::Context) {
        self.type_menu_ui(ctx);
        self.alias_dialog(ctx);
        self.save_fav_dialog(ctx);

        if self.options.is_some() && !self.viewport(ctx, "options", "Options", [620.0, 560.0], |a, ui| a.options_ui(ui)) {
            self.options = None;
        }
        if self.multi.is_some() && !self.viewport(ctx, "multi", "Multi-input", [420.0, 460.0], |a, ui| a.multi_ui(ui)) {
            self.multi = None;
        }
        if self.history_win.open && !self.viewport(ctx, "history", "Status history", [640.0, 420.0], |a, ui| a.history_ui(ui)) {
            self.history_win.open = false;
        }
        if self.help_open && !self.viewport(ctx, "help", "Help", [560.0, 560.0], |_, ui| help_ui(ui)) {
            self.help_open = false;
        }
        if self.fav_mgr.open && !self.viewport(ctx, "favmgr", "Manage favorites", [640.0, 420.0], |a, ui| a.fav_mgr_ui(ui)) {
            self.fav_mgr.open = false;
        }
        if self.alias_mgr.open && !self.viewport(ctx, "aliasmgr", "Manage aliases", [480.0, 400.0], |a, ui| a.alias_mgr_ui(ui)) {
            self.alias_mgr.open = false;
        }
        if self.trace.open && !self.viewport(ctx, "trace", "Traceroute", [640.0, 520.0], |a, ui| a.trace_ui(ui)) {
            self.trace.open = false;
            self.trace.handle = None;
        }
        if self.flood.open && !self.viewport(ctx, "flood", "Flood host", [420.0, 300.0], |a, ui| a.flood_ui(ui)) {
            self.flood.open = false;
            self.flood.handle = None;
        }
        let theme = self.cfg.theme().clone();
        for i in 0..self.probes.len() {
            if !self.probes[i].isolated {
                continue;
            }
            let name = self.display_name(&self.probes[i]).unwrap_or_else(|| self.probes[i].host.clone());
            let id = self.probes[i].id;
            let open = self.viewport(ctx, &format!("iso{id}"), &format!("{name} – PingWall"), [560.0, 420.0], |a, ui| {
                a.isolated_ui(ui, i, &theme)
            });
            if !open {
                self.probes[i].isolated = false;
            }
        }
    }

    fn isolated_ui(&mut self, ui: &mut egui::Ui, i: usize, theme: &Theme) {
        let p = &self.probes[i];
        let (bg, fg) = match p.status {
            Status::Inactive => theme.inactive,
            Status::Up => theme.up,
            Status::Down => theme.down,
            Status::Slow => theme.slow,
            Status::Indeterminate => theme.indeterminate,
            Status::Error => theme.error,
        };
        let (bg, fg) = (rgba(bg), rgba(fg));
        let full = ui.max_rect().expand(8.0);
        ui.painter().rect_filled(full, 0.0, bg);
        ui.visuals_mut().override_text_color = Some(fg);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{}  {}", p.status.glyph(), p.host)).size(18.0).strong());
            if p.kind == ProbeKind::Ping && p.sent > 0 {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("Sent: {}   Received: {}   Lost: {}", p.sent, p.recv, p.lost)).strong());
                });
            }
        });
        ui.separator();
        ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            let mut s = p.text.as_str();
            ui.add(TextEdit::multiline(&mut s).font(FontId::monospace(13.0)).text_color(fg).frame(Frame::NONE).desired_width(f32::INFINITY));
        });
    }

    fn multi_ui(&mut self, ui: &mut egui::Ui) {
        let Some(text) = self.multi.as_mut() else { return };
        ui.label("Enter one host per line. Use \"host # label\" for a label and \"# text\" for a comment tile.");
        let mut ok = false;
        let mut cancel = false;
        ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
                if ui.button("  OK  ").clicked() {
                    ok = true;
                }
            });
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let r = ui.add(
                        TextEdit::multiline(text)
                            .font(FontId::monospace(13.0))
                            .desired_width(f32::INFINITY)
                            .desired_rows(16),
                    );
                    if !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
                        r.request_focus();
                    }
                });
            });
        });
        if ok {
            let t = text.clone();
            let keep_cols = Some(self.columns);
            self.set_probes_from_lines(&t, if self.probes.len() > 1 { keep_cols } else { None });
            self.multi = None;
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        } else if cancel {
            self.multi = None;
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn history_ui(&mut self, ui: &mut egui::Ui) {
        let hw = &mut self.history_win;
        ui.horizontal(|ui| {
            ui.label("Filter:");
            ui.add(TextEdit::singleline(&mut hw.filter).hint_text("name or address").desired_width(180.0));
            if ui.small_button("✖").clicked() {
                hw.filter.clear();
            }
            ui.separator();
            for (k, n) in ["Up", "Down", "Start", "Stop"].iter().enumerate() {
                ui.toggle_value(&mut hw.show[k], *n);
            }
        });
        let f = hw.filter.to_lowercase();
        let kinds = [EventKind::Up, EventKind::Down, EventKind::Start, EventKind::Stop];
        let mut rows: Vec<&HistEntry> = self
            .history
            .iter()
            .filter(|e| {
                let ki = kinds.iter().position(|k| *k == e.kind).unwrap();
                hw.show[ki]
                    && (f.is_empty() || e.host.to_lowercase().contains(&f) || e.alias.to_lowercase().contains(&f))
            })
            .collect();
        match hw.sort_col {
            1 => rows.sort_by(|a, b| a.host.cmp(&b.host)),
            2 => rows.sort_by(|a, b| a.alias.cmp(&b.alias)),
            3 => rows.sort_by_key(|e| e.kind.name()),
            _ => rows.sort_by(|a, b| a.time.cmp(&b.time)),
        }
        if hw.sort_desc {
            rows.reverse();
        }
        ui.separator();
        let mut export = None;
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("{} event(s)", rows.len()));
                ui.separator();
                ui.label("Export:");
                for (d, n) in [(",", "CSV"), ("\t", "Tab"), (" ", "Space")] {
                    if ui.button(n).clicked() {
                        export = Some(d);
                    }
                }
                ui.label(&hw.message);
            });
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("hist").striped(true).num_columns(4).min_col_width(90.0).show(ui, |ui| {
                        for (c, n) in ["Time", "Host", "Alias", "Status"].iter().enumerate() {
                            let arrow = if hw.sort_col == c { if hw.sort_desc { " ⏷" } else { " ⏶" } } else { "" };
                            if ui.add(Button::new(RichText::new(format!("{n}{arrow}")).strong()).frame(false)).clicked() {
                                if hw.sort_col == c {
                                    hw.sort_desc = !hw.sort_desc;
                                } else {
                                    hw.sort_col = c;
                                    hw.sort_desc = false;
                                }
                            }
                        }
                        ui.end_row();
                        for e in &rows {
                            ui.label(e.time.strftime("%Y-%m-%d %H:%M:%S").to_string());
                            ui.label(&e.host);
                            ui.label(&e.alias);
                            let c = match e.kind {
                                EventKind::Up => Color32::from_rgb(0x2e, 0xa0, 0x43),
                                EventKind::Down => Color32::from_rgb(0xd9, 0x36, 0x36),
                                _ => ui.visuals().weak_text_color(),
                            };
                            ui.colored_label(c, e.kind.name());
                            ui.end_row();
                        }
                    });
                });
            });
        });
        if let Some(d) = export {
            let mut out = format!("Time{d}Host{d}Alias{d}Status\n");
            for e in &rows {
                let q = |s: &str| if d == "," && s.contains(',') { format!("\"{s}\"") } else { s.to_string() };
                out.push_str(&format!(
                    "{}{d}{}{d}{}{d}{}\n",
                    e.time.strftime("%Y-%m-%d %H:%M:%S"),
                    q(&e.host),
                    q(&e.alias),
                    e.kind.name()
                ));
            }
            let ext = if d == "," { "csv" } else { "txt" };
            let file = rfd::FileDialog::new()
                .set_file_name(format!("pingwall-history.{ext}"))
                .save_file();
            if let Some(path) = file {
                hw.message = match std::fs::write(&path, out) {
                    Ok(_) => format!("Saved {}", path.display()),
                    Err(e) => format!("Error: {e}"),
                };
            }
        }
    }

    fn fav_mgr_ui(&mut self, ui: &mut egui::Ui) {
        let mut delete = None;
        let mut load = None;
        let mut changed = false;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Favorites");
            ScrollArea::vertical().id_salt("favlist").auto_shrink([false, false]).show(ui, |ui| {
                let mut groups: Vec<String> = self.cfg.favorites.iter().map(|f| f.group.clone()).collect();
                groups.sort();
                groups.dedup();
                for g in groups {
                    if !g.is_empty() {
                        ui.label(RichText::new(format!("📁 {g}")).weak());
                    }
                    for (i, f) in self.cfg.favorites.iter().enumerate().filter(|(_, f)| f.group == g) {
                        let sel = self.fav_mgr.selected == Some(i);
                        let indent = if g.is_empty() { "" } else { "    " };
                        if ui.selectable_label(sel, format!("{indent}{}", f.name)).clicked() {
                            self.fav_mgr.selected = Some(i);
                            self.fav_mgr.hosts_text = f.hosts.join("\n");
                        }
                    }
                }
                if self.cfg.favorites.is_empty() {
                    ui.weak("No favorites yet. Use ☰ → Favorites → Save to favorites.");
                }
            });
            let ui = &mut cols[1];
            if let Some(i) = self.fav_mgr.selected.filter(|i| *i < self.cfg.favorites.len()) {
                let f = &mut self.cfg.favorites[i];
                egui::Grid::new("favedit").num_columns(2).show(ui, |ui| {
                    ui.label("Name:");
                    changed |= ui.text_edit_singleline(&mut f.name).changed();
                    ui.end_row();
                    ui.label("Group:");
                    changed |= ui.text_edit_singleline(&mut f.group).changed();
                    ui.end_row();
                    ui.label("Columns:");
                    changed |= ui.add(egui::DragValue::new(&mut f.columns).range(1..=10)).changed();
                    ui.end_row();
                });
                ui.label("Hosts (one per line):");
                let r = ui.add(
                    TextEdit::multiline(&mut self.fav_mgr.hosts_text)
                        .font(FontId::monospace(12.5))
                        .desired_rows(10)
                        .desired_width(f32::INFINITY),
                );
                if r.changed() {
                    f.hosts = self.fav_mgr.hosts_text.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect();
                    changed = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("▶ Load").clicked() {
                        load = Some(f.name.clone());
                    }
                    if ui.button("🗑 Remove").clicked() {
                        delete = Some(i);
                    }
                });
            } else {
                ui.weak("Select a favorite to edit it.");
            }
        });
        if let Some(i) = delete {
            self.cfg.favorites.remove(i);
            self.fav_mgr.selected = None;
            changed = true;
        }
        if changed {
            self.save_cfg();
        }
        if let Some(n) = load {
            self.load_favorite(&n);
        }
    }

    fn alias_mgr_ui(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut self.alias_mgr.new_host).hint_text("Host / IP").desired_width(150.0));
            ui.add(TextEdit::singleline(&mut self.alias_mgr.new_alias).hint_text("Alias").desired_width(150.0));
            let ok = !self.alias_mgr.new_host.trim().is_empty() && !self.alias_mgr.new_alias.trim().is_empty();
            if ui.add_enabled(ok, Button::new("➕ Add")).clicked() {
                self.cfg.aliases.insert(
                    self.alias_mgr.new_host.trim().to_lowercase(),
                    self.alias_mgr.new_alias.trim().to_string(),
                );
                self.alias_mgr.new_host.clear();
                self.alias_mgr.new_alias.clear();
                changed = true;
            }
        });
        ui.separator();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("aliases").striped(true).num_columns(3).show(ui, |ui| {
                ui.strong("Host");
                ui.strong("Alias");
                ui.label("");
                ui.end_row();
                for (h, a) in self.cfg.aliases.iter_mut() {
                    ui.label(h);
                    changed |= ui.text_edit_singleline(a).changed();
                    if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                        remove = Some(h.clone());
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(h) = remove {
            self.cfg.aliases.remove(&h);
            changed = true;
        }
        if changed {
            self.save_cfg();
        }
    }

    fn trace_ui(&mut self, ui: &mut egui::Ui) {
        let running = self.trace.handle.is_some();
        let mut go = false;
        ui.horizontal(|ui| {
            ui.label("Host:");
            let r = ui.add_enabled(!running, TextEdit::singleline(&mut self.trace.host).desired_width(260.0).hint_text("Hostname or IP"));
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
            if ui.button(if running { "■ Stop" } else { "▶ Trace" }).clicked() {
                go = true;
            }
        });
        if go {
            if running {
                self.trace.handle = None;
            } else {
                self.start_trace();
            }
        }
        ui.label(RichText::new(&self.trace.message).weak());
        ui.separator();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("hops").striped(true).num_columns(4).min_col_width(60.0).show(ui, |ui| {
                ui.strong("Hop");
                ui.strong("Time");
                ui.strong("Address");
                ui.strong("Host name");
                ui.end_row();
                for h in &self.trace.hops {
                    ui.label(h.hop.to_string());
                    ui.label(h.rtt.map(|r| format!("{:.1} ms", r.as_secs_f64() * 1000.0)).unwrap_or_else(|| "*".into()));
                    ui.label(h.ip.map(|i| i.to_string()).unwrap_or_else(|| h.note.clone()));
                    ui.label(&h.name);
                    ui.end_row();
                }
                if running {
                    ui.spinner();
                    ui.end_row();
                }
            });
        });
    }

    fn start_trace(&mut self) {
        if self.trace.host.trim().is_empty() {
            return;
        }
        self.trace.run_id = self.new_id();
        self.trace.hops.clear();
        self.trace.status = None;
        self.trace.handle = Some(engine::spawn(
            self.trace.run_id,
            ProbeKind::Traceroute,
            self.trace.host.clone(),
            Settings::from_config(&self.cfg),
            self.tx.clone(),
            self.ctx.clone(),
        ));
    }

    fn flood_ui(&mut self, ui: &mut egui::Ui) {
        let running = self.flood.handle.is_some();
        ui.label("Sends ICMP echo requests as fast as possible. Use only against your own equipment.");
        ui.add_space(6.0);
        let mut go = false;
        ui.horizontal(|ui| {
            ui.label("Host:");
            ui.add_enabled(!running, TextEdit::singleline(&mut self.flood.host).desired_width(200.0));
            if ui.button(if running { "■ Stop" } else { "▶ Start" }).clicked() {
                go = true;
            }
        });
        if go {
            if running {
                self.flood.handle = None;
                self.flood.stopped_after = self.flood.started.map(|s| s.elapsed().as_secs_f64());
            } else if !self.flood.host.trim().is_empty() {
                self.flood.run_id = self.new_id();
                self.flood.sent = 0;
                self.flood.recv = 0;
                self.flood.started = Some(Instant::now());
                self.flood.stopped_after = None;
                self.flood.handle = Some(engine::spawn_flood(
                    self.flood.run_id,
                    self.flood.host.clone(),
                    Settings::from_config(&self.cfg),
                    self.tx.clone(),
                    self.ctx.clone(),
                ));
            }
        }
        ui.separator();
        let secs = self
            .flood
            .stopped_after
            .or_else(|| self.flood.started.map(|s| s.elapsed().as_secs_f64()))
            .unwrap_or(0.0);
        egui::Grid::new("flood").num_columns(2).show(ui, |ui| {
            ui.label("Sent:");
            ui.strong(self.flood.sent.to_string());
            ui.end_row();
            ui.label("Received:");
            ui.strong(self.flood.recv.to_string());
            ui.end_row();
            ui.label("Rate:");
            ui.strong(if secs > 0.0 { format!("{:.0} packets/s", self.flood.sent as f64 / secs) } else { "-".into() });
            ui.end_row();
            ui.label("Elapsed:");
            ui.strong(format!("{secs:.1} s"));
            ui.end_row();
        });
        ui.label(RichText::new(&self.flood.message).weak());
        if running {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    // ------------------------------------------------------------------ options

    fn options_ui(&mut self, ui: &mut egui::Ui) {
        let Some(st) = self.options.as_mut() else { return };
        if let Some(rx) = &st.email_test {
            if let Ok(r) = rx.try_recv() {
                st.email_result = Some(match r {
                    Ok(_) => "Test email sent.".into(),
                    Err(e) => format!("Failed: {e}"),
                });
                st.email_test = None;
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        let mut ok = false;
        let mut cancel = false;
        egui::Panel::bottom("opt_buttons").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.checkbox(&mut st.save_defaults, "Save as defaults");
                if let Some(e) = &st.error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    if ui.button("  OK  ").clicked() {
                        ok = true;
                    }
                });
            });
            ui.add_space(4.0);
        });
        egui::Panel::left("opt_tabs").resizable(false).exact_size(120.0).show(ui, |ui| {
            ui.add_space(4.0);
            for (t, n) in TABS {
                if ui.add_sized([110.0, 24.0], Button::selectable(st.tab == t, n)).clicked() {
                    st.tab = t;
                }
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                options_tab(ui, st);
            });
        });

        if ok {
            let d = &st.draft;
            let err = if d.ping_interval == 0 {
                Some("Ping interval must be at least 1.")
            } else if d.interval_secs() >= 86_400 && d.ping_interval as u64 * 3600 > 86_400 {
                Some("Ping interval may not exceed 24 hours.")
            } else if (d.log_output || d.log_status) && d.log_folder.trim().is_empty() {
                Some("Choose a log folder.")
            } else {
                None
            };
            if let Some(e) = err {
                st.error = Some(e.into());
                return;
            }
            if d.log_output || d.log_status {
                if let Err(e) = alerts::check_folder_writable(&d.log_folder) {
                    st.error = Some(format!("Log folder is not writable: {e}"));
                    return;
                }
            }
            let save = st.save_defaults;
            let draft = st.draft.clone();
            let monitoring_changed = Settings::from_config(&draft).interval != Settings::from_config(&self.cfg).interval
                || draft.ping_timeout != self.cfg.ping_timeout
                || draft.ttl != self.cfg.ttl
                || draft.payload() != self.cfg.payload()
                || draft.dont_fragment != self.cfg.dont_fragment
                || draft.down_after != self.cfg.down_after
                || draft.latency_mode != self.cfg.latency_mode
                || draft.latency_threshold_ms != self.cfg.latency_threshold_ms
                || draft.slow_after != self.cfg.slow_after;
            // Favorites and aliases may have been edited elsewhere meanwhile.
            let favs = std::mem::take(&mut self.cfg.favorites);
            let aliases = std::mem::take(&mut self.cfg.aliases);
            self.cfg = draft;
            self.cfg.favorites = favs;
            self.cfg.aliases = aliases;
            if save {
                self.save_cfg();
            }
            if monitoring_changed {
                for i in 0..self.probes.len() {
                    if self.probes[i].running() && self.probes[i].kind == ProbeKind::Ping {
                        self.stop(i);
                        self.start(i);
                    }
                }
            }
            self.options = None;
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        } else if cancel {
            self.options = None;
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
    }

    pub fn remember_size(&mut self, ctx: &egui::Context) {
        if self.cfg.remember_size {
            if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
                self.cfg.width = r.width();
                self.cfg.height = r.height();
            }
        }
    }
}

#[derive(Clone, Copy)]
enum TileAction {
    Toggle,
    Close,
    Alias,
    Isolate,
    TypeMenu(egui::Pos2),
    Drag,
}

fn shade(c: Color32, f: f32) -> Color32 {
    let m = |v: u8| (v as f32 * f) as u8;
    Color32::from_rgb(m(c.r()), m(c.g()), m(c.b()))
}

fn rgba(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

fn new_instance() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
}

fn num_field<T: egui::emath::Numeric>(ui: &mut egui::Ui, v: &mut T, range: std::ops::RangeInclusive<T>) {
    ui.add(egui::DragValue::new(v).range(range).speed(0.2));
}

fn file_row(ui: &mut egui::Ui, path: &mut String, hint: &str, wav: bool) {
    ui.horizontal(|ui| {
        ui.add(TextEdit::singleline(path).hint_text(hint).desired_width(280.0));
        if ui.button("Browse…").clicked() {
            let picked = if wav {
                rfd::FileDialog::new().add_filter("Sound", &["wav", "oga", "ogg", "flac"]).pick_file()
            } else {
                rfd::FileDialog::new().pick_folder()
            };
            if let Some(p) = picked {
                *path = p.to_string_lossy().into_owned();
            }
        }
        if wav {
            if ui.button("▶ Play").clicked() {
                alerts::play_sound(path, false);
            }
        } else if ui.button("Open folder").clicked() {
            let _ = std::fs::create_dir_all(&*path);
            let _ = std::process::Command::new("xdg-open").arg(&*path).spawn();
        }
    });
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong().size(15.0));
}

fn options_tab(ui: &mut egui::Ui, st: &mut OptionsState) {
    use crate::config::{IntervalUnit, LatencyMode};
    let d = &mut st.draft;
    match st.tab {
        OptTab::Monitoring => {
            section(ui, "Ping interval");
            ui.horizontal(|ui| {
                ui.label("Send a ping every");
                num_field(ui, &mut d.ping_interval, 1..=99999);
                egui::ComboBox::from_id_salt("unit")
                    .selected_text(format!("{:?}", d.interval_unit).to_lowercase())
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut d.interval_unit, IntervalUnit::Seconds, "seconds");
                        ui.selectable_value(&mut d.interval_unit, IntervalUnit::Minutes, "minutes");
                        ui.selectable_value(&mut d.interval_unit, IntervalUnit::Hours, "hours");
                    });
            });
            section(ui, "Ping timeout");
            ui.horizontal(|ui| {
                ui.label("Wait");
                num_field(ui, &mut d.ping_timeout, 1..=99);
                ui.label("seconds for a reply (also used for TCP probes)");
            });
            section(ui, "Down detection");
            ui.horizontal(|ui| {
                ui.label("Mark a host down after");
                num_field(ui, &mut d.down_after, 1..=99);
                ui.label("missed replies");
            });
            section(ui, "High latency detection");
            ui.horizontal(|ui| {
                ui.radio_value(&mut d.latency_mode, LatencyMode::Off, "Off");
                ui.radio_value(&mut d.latency_mode, LatencyMode::Dynamic, "Dynamic");
                ui.radio_value(&mut d.latency_mode, LatencyMode::Fixed, "Fixed");
            });
            ui.label(
                RichText::new(match d.latency_mode {
                    LatencyMode::Off => "Replies are never marked slow.",
                    LatencyMode::Dynamic => "A reply is slow when it takes longer than the host's fastest reply plus the threshold.",
                    LatencyMode::Fixed => "A reply is slow when it takes the threshold or longer.",
                })
                .weak(),
            );
            if d.latency_mode != LatencyMode::Off {
                ui.horizontal(|ui| {
                    ui.label("Threshold:");
                    num_field(ui, &mut d.latency_threshold_ms, 1..=99999);
                    ui.label("ms");
                });
                ui.horizontal(|ui| {
                    ui.label("Mark a host slow after");
                    num_field(ui, &mut d.slow_after, 1..=99);
                    ui.label("slow replies");
                });
            }
        }
        OptTab::Advanced => {
            section(ui, "Time to live");
            ui.horizontal(|ui| {
                ui.label("TTL:");
                num_field(ui, &mut d.ttl, 1..=255);
                ui.label("hops");
            });
            section(ui, "Packet size");
            ui.horizontal(|ui| {
                ui.radio_value(&mut d.use_custom_data, false, "Data size");
                ui.add_enabled_ui(!d.use_custom_data, |ui| num_field(ui, &mut d.data_size, 0..=65500));
                ui.label("bytes");
            });
            ui.radio_value(&mut d.use_custom_data, true, "Custom data");
            ui.add_enabled(
                d.use_custom_data,
                TextEdit::multiline(&mut d.custom_data).desired_rows(3).desired_width(f32::INFINITY).char_limit(65500),
            );
            let total = d.payload().len() + 8 + 20;
            ui.label(format!("Total packet size: {total} bytes (IPv4)"));
            section(ui, "Fragmentation");
            ui.checkbox(&mut d.dont_fragment, "Don't fragment");
        }
        OptTab::Popups => {
            section(ui, "Show popup alerts");
            ui.radio_value(&mut d.popup_mode, PopupMode::Always, "Always");
            ui.radio_value(&mut d.popup_mode, PopupMode::WhenMinimized, "Only while PingWall is minimized or in the background");
            ui.radio_value(&mut d.popup_mode, PopupMode::Never, "Never");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.popup_auto_close, "Close popups after");
                num_field(ui, &mut d.popup_close_secs, 1..=99);
                ui.label("seconds");
            });
            ui.label(RichText::new("Popups are shown as desktop notifications (notify-send).").weak());
        }
        OptTab::Email => {
            ui.checkbox(&mut d.email_enabled, "Enable email alerts (one email per up/down change)");
            ui.add_enabled_ui(d.email_enabled, |ui| {
                section(ui, "Server information");
                egui::Grid::new("smtp").num_columns(2).show(ui, |ui| {
                    ui.label("SMTP server:");
                    ui.add(TextEdit::singleline(&mut d.smtp_server).desired_width(260.0));
                    ui.end_row();
                    ui.label("Port:");
                    num_field(ui, &mut d.smtp_port, 1..=65535);
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut d.smtp_starttls, "Use STARTTLS");
                    ui.end_row();
                    ui.label("Username:");
                    ui.add(TextEdit::singleline(&mut d.smtp_user).hint_text("optional").desired_width(260.0));
                    ui.end_row();
                    ui.label("Password:");
                    ui.add(TextEdit::singleline(&mut d.smtp_password).password(true).hint_text("optional").desired_width(260.0));
                    ui.end_row();
                });
                section(ui, "Email addresses");
                egui::Grid::new("addr").num_columns(2).show(ui, |ui| {
                    ui.label("From address:");
                    ui.add(TextEdit::singleline(&mut d.email_from).desired_width(260.0));
                    ui.end_row();
                    ui.label("Recipient address:");
                    ui.add(TextEdit::singleline(&mut d.email_to).desired_width(260.0));
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    if ui.add_enabled(st.email_test.is_none(), Button::new("Send test email")).clicked() {
                        st.email_result = Some("Sending…".into());
                        st.email_test = Some(alerts::send_email(
                            d,
                            "PingWall test email".into(),
                            "This is a test email from PingWall.".into(),
                        ));
                    }
                    if let Some(r) = &st.email_result {
                        ui.label(r);
                    }
                });
                ui.label(RichText::new("The password is stored in ~/.config/pingwall/config.json (mode 600).").weak());
            });
        }
        OptTab::Sounds => {
            ui.checkbox(&mut d.sound_down, "Play a sound when a host goes down");
            ui.add_enabled_ui(d.sound_down, |ui| file_row(ui, &mut d.sound_down_file, "Choose a sound file (empty = system sound)", true));
            ui.add_space(10.0);
            ui.checkbox(&mut d.sound_up, "Play a sound when a host comes back up");
            ui.add_enabled_ui(d.sound_up, |ui| file_row(ui, &mut d.sound_up_file, "Choose a sound file (empty = system sound)", true));
        }
        OptTab::Logging => {
            ui.checkbox(&mut d.log_output, "Save ping output (one file per host)");
            ui.checkbox(&mut d.log_status, "Save status changes (pingwall-status.txt, tab separated)");
            section(ui, "Log folder");
            ui.add_enabled_ui(d.log_output || d.log_status, |ui| file_row(ui, &mut d.log_folder, "Folder", false));
        }
        OptTab::Window => {
            ui.checkbox(&mut d.always_on_top, "Always on top");
            ui.label(RichText::new("On GNOME/Wayland the compositor decides; use the window menu (Alt+Space → Always on Top) if this has no effect.").weak());
        }
        OptTab::Startup => {
            section(ui, "When PingWall opens");
            egui::ComboBox::from_id_salt("startup")
                .width(260.0)
                .selected_text(match d.startup_mode {
                    StartupMode::EmptyProbes => "Show empty probes",
                    StartupMode::MultiInput => "Open the multi-input window",
                    StartupMode::Favorite => "Load a favorite",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.startup_mode, StartupMode::EmptyProbes, "Show empty probes");
                    ui.selectable_value(&mut d.startup_mode, StartupMode::MultiInput, "Open the multi-input window");
                    ui.selectable_value(&mut d.startup_mode, StartupMode::Favorite, "Load a favorite");
                });
            match d.startup_mode {
                StartupMode::EmptyProbes => {
                    ui.horizontal(|ui| {
                        ui.label("Probes:");
                        num_field(ui, &mut d.startup_probes, 1..=99);
                        ui.label("Columns:");
                        num_field(ui, &mut d.startup_columns, 1..=10);
                    });
                }
                StartupMode::Favorite => {
                    let names: Vec<String> = d.favorites.iter().map(|f| f.name.clone()).collect();
                    egui::ComboBox::from_label("Favorite")
                        .selected_text(d.startup_favorite.clone())
                        .show_ui(ui, |ui| {
                            for n in names {
                                ui.selectable_value(&mut d.startup_favorite, n.clone(), n);
                            }
                        });
                }
                StartupMode::MultiInput => {}
            }
            ui.add_space(6.0);
            ui.checkbox(&mut d.start_minimized, "Start minimized");
            section(ui, "Window size");
            ui.radio_value(&mut d.remember_size, true, "Remember the last size");
            ui.horizontal(|ui| {
                ui.radio_value(&mut d.remember_size, false, "Fixed size:");
                ui.add_enabled_ui(!d.remember_size, |ui| {
                    ui.label("Width");
                    num_field(ui, &mut d.width, 350.0..=9999.0);
                    ui.label("Height");
                    num_field(ui, &mut d.height, 200.0..=9999.0);
                });
            });
            ui.label(RichText::new("Window position is chosen by the compositor on Wayland.").weak());
        }
        OptTab::Appearance => {
            section(ui, "Theme");
            let names: Vec<(String, String)> = d.themes.iter().map(|t| (t.name.clone(), t.description.clone())).collect();
            egui::ComboBox::from_id_salt("theme").width(260.0).selected_text(d.theme.clone()).show_ui(ui, |ui| {
                for (n, desc) in &names {
                    ui.selectable_value(&mut d.theme, n.clone(), format!("{n} — {desc}"));
                }
            });
            // Sample row
            let t = d.theme().clone();
            ui.horizontal_wrapped(|ui| {
                for (name, (bg, fg)) in [
                    ("Inactive", t.inactive),
                    ("Up", t.up),
                    ("Down", t.down),
                    ("Slow", t.slow),
                    ("Indeterminate", t.indeterminate),
                    ("Error", t.error),
                ] {
                    Frame::NONE
                        .fill(rgba(bg))
                        .corner_radius(4)
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| ui.label(RichText::new(name).color(rgba(fg)).strong()));
                }
            });
            ui.horizontal(|ui| {
                ui.label("Space between probes:");
                ui.add(egui::Slider::new(&mut d.probe_spacing, 0.0..=12.0).step_by(1.0));
            });
            section(ui, "Manage themes");
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("edit_theme")
                    .selected_text(d.themes.get(st.edit_theme).map(|t| t.name.clone()).unwrap_or_default())
                    .show_ui(ui, |ui| {
                        for (i, (n, _)) in names.iter().enumerate() {
                            ui.selectable_value(&mut st.edit_theme, i, n);
                        }
                    });
                if ui.button("Duplicate").clicked() {
                    if let Some(src) = d.themes.get(st.edit_theme).cloned() {
                        let mut t = src;
                        let mut n = 2;
                        let base = format!("{} copy", t.name);
                        t.name = base.clone();
                        while d.themes.iter().any(|x| x.name == t.name) {
                            t.name = format!("{base} {n}");
                            n += 1;
                        }
                        t.builtin = false;
                        t.description = "Custom theme".into();
                        d.themes.push(t);
                        st.edit_theme = d.themes.len() - 1;
                    }
                }
                let can_del = d.themes.get(st.edit_theme).map(|t| !t.builtin).unwrap_or(false);
                if ui.add_enabled(can_del, Button::new("Delete")).clicked() {
                    let n = d.themes.remove(st.edit_theme).name;
                    if d.theme == n {
                        d.theme = "Default".into();
                    }
                    st.edit_theme = 0;
                }
            });
            if let Some(t) = d.themes.get_mut(st.edit_theme) {
                if t.builtin {
                    ui.label(RichText::new("Built-in themes can't be edited; duplicate one first.").weak());
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Name:");
                        let old = t.name.clone();
                        if ui.text_edit_singleline(&mut t.name).changed() && d.theme == old {
                            d.theme = t.name.clone();
                        }
                    });
                    egui::Grid::new("theme_colors").num_columns(3).show(ui, |ui| {
                        ui.strong("State");
                        ui.strong("Background");
                        ui.strong("Text");
                        ui.end_row();
                        for (name, pair) in [
                            ("Inactive", &mut t.inactive),
                            ("Up", &mut t.up),
                            ("Down", &mut t.down),
                            ("Slow", &mut t.slow),
                            ("Indeterminate", &mut t.indeterminate),
                            ("Error", &mut t.error),
                            ("Comment", &mut t.comment),
                        ] {
                            ui.label(name);
                            ui.color_edit_button_srgba_unmultiplied(&mut pair.0);
                            ui.color_edit_button_srgba_unmultiplied(&mut pair.1);
                            ui.end_row();
                        }
                        ui.label("Window");
                        ui.color_edit_button_srgba_unmultiplied(&mut t.window_bg);
                        ui.checkbox(&mut t.dark_ui, "dark controls");
                        ui.end_row();
                    });
                }
            }
        }
    }
}

fn help_ui(ui: &mut egui::Ui) {
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.heading("PingWall");
        ui.label("Visual multi-host ping monitor for Linux.");
        ui.add_space(8.0);
        ui.strong("Probes");
        ui.label("• Type a hostname or IP address in a tile and press Enter or ▶ Ping.");
        ui.label("• host:port (e.g. webserver:443 or [2001:db8::1]:22) checks a TCP port instead of pinging.");
        ui.label("• Type \"/\" in an empty box, or click the type label, to switch between Ping, DNS lookup and Traceroute.");
        ui.label("• Hover a tile for its title bar: drag ⠿ to reorder, ✏ alias, 🗗 isolated view, ✖ remove.");
        ui.label("• A line starting with # in multi-input or a favorite becomes a comment tile.");
        ui.label("• \"host # label\" shows the label on the tile instead of the address.");
        ui.add_space(8.0);
        ui.strong("Colors");
        ui.label("Green = up, red = down, orange = indeterminate/error, yellow = slow, grey = inactive.");
        ui.add_space(8.0);
        ui.strong("Keyboard shortcuts");
        egui::Grid::new("keys").num_columns(2).show(ui, |ui| {
            for (k, d) in [
                ("F1", "Help"),
                ("F2", "Multi-input"),
                ("F10", "Options"),
                ("F12", "Status history"),
                ("Ctrl+T", "Traceroute"),
                ("Ctrl+F", "Flood host"),
                ("Ctrl+N", "New window"),
                ("Enter", "Start/stop the probe whose host box has focus"),
            ] {
                ui.monospace(k);
                ui.label(d);
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        ui.strong("Command line");
        ui.monospace("pingwall [-i interval] [-w timeout] [-minimized] [host…] [file…]");
        ui.label("Files contain one host per line. Interval and timeout are in seconds.");
        ui.add_space(8.0);
        ui.strong("Files");
        ui.label(format!("Settings: {}", Config::path().display()));
        ui.add_space(8.0);
        ui.label(RichText::new("Inspired by vmPing by Ryan Smith (MIT license). PingWall is an independent implementation.").weak());
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        self.drain(now);
        self.shortcuts(&ctx);
        let theme = self.cfg.theme().clone();
        if self.applied_dark != Some(theme.dark_ui) {
            ctx.set_visuals(if theme.dark_ui { egui::Visuals::dark() } else { egui::Visuals::light() });
            self.applied_dark = Some(theme.dark_ui);
        }
        if self.applied_on_top != Some(self.cfg.always_on_top) {
            let lvl = if self.cfg.always_on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(lvl));
            self.applied_on_top = Some(self.cfg.always_on_top);
        }
        let title = {
            let a = self.active_count();
            if a > 0 { format!("PingWall — {a} active") } else { "PingWall".into() }
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title));

        egui::Panel::top("toolbar")
            .frame(Frame::side_top_panel(ui.style()).inner_margin(Margin::symmetric(8, 5)))
            .show(ui, |ui| self.toolbar(ui));
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(rgba(theme.window_bg)).inner_margin(Margin::same(2)))
            .show(ui, |ui| self.grid(ui, &theme, now));

        if let Some((msg, t)) = self.toast.clone() {
            if now - t < 4.0 {
                egui::Area::new(egui::Id::unique("toast"))
                    .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -12.0))
                    .show(&ctx, |ui| {
                        Frame::popup(ui.style()).show(ui, |ui| ui.label(msg));
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else {
                self.toast = None;
            }
        }

        self.windows(&ctx);

        // Keep the stats flash animating.
        if self.probes.iter().any(|p| now - p.stat_changed < 0.35) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        self.debug_screenshot(&ctx, now);
        self.remember_size(&ctx);
    }

    fn on_exit(&mut self) {
        for p in &mut self.probes {
            p.handle = None;
        }
        if self.cfg.remember_size {
            let _ = self.cfg.save();
        }
    }
}

impl App {
    /// Debug aid: PINGWALL_SCREENSHOT=/path.ppm saves a screenshot after
    /// PINGWALL_SCREENSHOT_DELAY seconds (default 6) and exits.
    fn debug_screenshot(&mut self, ctx: &egui::Context, now: f64) {
        let Ok(path) = std::env::var("PINGWALL_SCREENSHOT") else { return };
        if !self.shot_sent && now > 1.0 && ctx.embed_viewports() == false {
            if let Ok(open) = std::env::var("PINGWALL_DEBUG_OPEN") {
                ctx.set_embed_viewports(true);
                for w in open.split(',') {
                    match w.split_once(':').unwrap_or((w, "")) {
                        ("options", tab) => {
                            self.open_options();
                            if let Some(t) = TABS.iter().find(|(_, n)| n.eq_ignore_ascii_case(tab)) {
                                self.options.as_mut().unwrap().tab = t.0;
                            }
                        }
                        ("multi", _) => self.open_multi(),
                        ("history", _) => self.history_win.open = true,
                        ("help", _) => self.help_open = true,
                        ("favmgr", _) => self.fav_mgr.open = true,
                        ("aliasmgr", _) => self.alias_mgr.open = true,
                        ("flood", _) => self.flood.open = true,
                        ("trace", h) => {
                            self.trace.open = true;
                            self.trace.host = h.to_string();
                            self.start_trace();
                        }
                        ("type", _) => self.type_menu = Some((self.probes[0].id, egui::pos2(10.0, 200.0))),
                        _ => {}
                    }
                }
            }
        }
        let delay: f64 = std::env::var("PINGWALL_SCREENSHOT_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(6.0);
        if self.shot_sent {
            return;
        }
        if now < delay {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
            return;
        }
        self.shot_sent = true;
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
            let [w, h] = img.size;
            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            for p in &img.pixels {
                out.extend_from_slice(&[p.r(), p.g(), p.b()]);
            }
            let _ = std::fs::write(&path, out);
            std::process::exit(0);
        })));
        ctx.request_repaint();
    }
}
