//! The window.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke, StrokeKind, Vec2};

use openfayth_disc_converter::disc::{self, Disc, Failure, Problem, Step};
use openfayth_disc_converter::text;

const BACKGROUND: Color32 = Color32::from_rgb(0x0b, 0x12, 0x30);
const PANEL: Color32 = Color32::from_rgb(0x10, 0x19, 0x3d);
const CARD: Color32 = Color32::from_rgb(0x16, 0x21, 0x4c);
const BORDER: Color32 = Color32::from_rgb(0x2d, 0x3d, 0x7a);
const ACCENT: Color32 = Color32::from_rgb(0x3d, 0x7b, 0xf5);
const ACCENT_LIGHT: Color32 = Color32::from_rgb(0x7f, 0xaf, 0xff);
const TEXT: Color32 = Color32::from_rgb(0xe8, 0xee, 0xff);
const MUTED: Color32 = Color32::from_rgb(0x9f, 0xac, 0xd4);
const GOOD: Color32 = Color32::from_rgb(0x5f, 0xd3, 0x9a);
const WARNING: Color32 = Color32::from_rgb(0xf2, 0xc1, 0x66);
const BAD: Color32 = Color32::from_rgb(0xff, 0x80, 0x8c);

enum State {
    Checking,
    Refused(Problem),
    Ready(Disc),
    Done(Disc, u64),
    Failed(Disc, Failure),
}

struct Item {
    id: u64,
    path: PathBuf,
    state: State,
    /// The output folder already holds this disc's file.
    exists: bool,
    /// The player asked to write it again.
    again: bool,
}

enum Message {
    Checked(u64, Result<Disc, Problem>),
    Progress(u64, Step, f32),
    Finished(u64, Result<PathBuf, Failure>),
    BatchEnd,
    Images(Vec<PathBuf>),
    Folder(PathBuf),
}

/// The batch being converted.
struct Running {
    cancel: Arc<AtomicBool>,
    /// Identifier and size of each disc.
    queue: Vec<(u64, u64)>,
    current: usize,
    step: Step,
    fraction: f32,
    started: Instant,
}

/// How the last batch ended.
#[derive(Clone, Copy, PartialEq)]
enum Ending {
    None,
    Success(usize),
    Cancelled,
    Failed,
}

struct App {
    lang: text::Ui,
    items: Vec<Item>,
    next_id: u64,
    output: PathBuf,
    writable: bool,
    running: Option<Running>,
    ending: Ending,
    closing: bool,
    dialog_open: Arc<AtomicBool>,
    send: Sender<Message>,
    receive: Receiver<Message>,
    #[cfg(feature = "shots")]
    shots: shots::Shots,
}

impl App {
    fn new(ctx: &egui::Context, images: Vec<PathBuf>) -> App {
        style(ctx);
        let (send, receive) = channel();
        let output = crate::program_folder();
        let mut app = App {
            lang: text::Ui::system(),
            items: Vec::new(),
            next_id: 0,
            writable: disc::writable(&output),
            output,
            running: None,
            ending: Ending::None,
            closing: false,
            dialog_open: Arc::default(),
            send,
            receive,
            #[cfg(feature = "shots")]
            shots: shots::Shots::from_env(),
        };
        #[cfg(feature = "shots")]
        if let Some(o) = std::env::var_os("SHOT_OUT") {
            app.output = o.into();
            app.writable = disc::writable(&app.output);
        }
        app.add(ctx, images);
        app
    }

    fn add(&mut self, ctx: &egui::Context, images: Vec<PathBuf>) {
        for path in images {
            if self.items.iter().any(|i| i.path == path) {
                continue;
            }
            self.ending = Ending::None;
            let id = self.next_id;
            self.next_id += 1;
            self.items.push(Item { id, path: path.clone(), state: State::Checking, exists: false, again: false });
            let (send, ctx) = (self.send.clone(), ctx.clone());
            std::thread::spawn(move || {
                let result = std::panic::catch_unwind(|| disc::check(&path)).unwrap_or(Err(Problem::Damaged));
                let _ = send.send(Message::Checked(id, result));
                ctx.request_repaint();
            });
        }
    }

    fn refresh_existing(&mut self) {
        for item in &mut self.items {
            item.again = false;
            if let State::Ready(d) = &item.state {
                item.exists = disc::already_converted(d.kind, &self.output);
            }
        }
    }

    /// Items of the next batch: one per kind, not yet converted (or asked again).
    fn pending(&self) -> Vec<(u64, Disc)> {
        let mut list: Vec<(u64, Disc)> = Vec::new();
        for item in &self.items {
            let disc = match &item.state {
                State::Ready(d) if !item.exists || item.again => d,
                State::Failed(d, _) => d,
                _ => continue,
            };
            if !list.iter().any(|(_, d)| d.kind == disc.kind) {
                list.push((item.id, disc.clone()));
            }
        }
        list
    }

    fn start(&mut self, ctx: &egui::Context) {
        let list = self.pending();
        self.writable = disc::writable(&self.output);
        if list.is_empty() || !self.writable {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.ending = Ending::None;
        self.running = Some(Running {
            cancel: cancel.clone(),
            queue: list.iter().map(|(id, d)| (*id, d.size)).collect(),
            current: 0,
            step: Step::Extracting,
            fraction: 0.0,
            started: Instant::now(),
        });
        let (send, ctx, output) = (self.send.clone(), ctx.clone(), self.output.clone());
        std::thread::spawn(move || {
            for (id, d) in list {
                let mut last = (Step::Checking, -1.0f32);
                let result = disc::convert(&d, &output, &cancel, |step, fraction| {
                    #[cfg(feature = "shots")]
                    shots::slow();
                    if step != last.0 || fraction - last.1 >= 0.002 {
                        last = (step, fraction);
                        let _ = send.send(Message::Progress(id, step, fraction));
                        ctx.request_repaint();
                    }
                });
                let stop = result == Err(Failure::Cancelled);
                let _ = send.send(Message::Finished(id, result));
                ctx.request_repaint();
                if stop {
                    break;
                }
            }
            let _ = send.send(Message::BatchEnd);
            ctx.request_repaint();
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.receive.try_recv() {
            match message {
                Message::Checked(id, result) => {
                    if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
                        item.state = match result {
                            Ok(d) => {
                                item.exists = disc::already_converted(d.kind, &self.output);
                                State::Ready(d)
                            }
                            Err(p) => State::Refused(p),
                        };
                    }
                }
                Message::Progress(id, step, fraction) => {
                    if let Some(r) = &mut self.running {
                        r.current = r.queue.iter().position(|q| q.0 == id).unwrap_or(0);
                        (r.step, r.fraction) = (step, fraction);
                    }
                }
                Message::Finished(id, result) => {
                    let Some(item) = self.items.iter_mut().find(|i| i.id == id) else { continue };
                    let (State::Ready(d) | State::Failed(d, _)) = &item.state else { continue };
                    let d = d.clone();
                    match result {
                        Ok(file) => {
                            let size = std::fs::metadata(&file).map_or(d.size, |m| m.len());
                            item.state = State::Done(d, size);
                        }
                        // A cancelled disc goes back to what it was.
                        Err(Failure::Cancelled) => self.ending = Ending::Cancelled,
                        Err(f) => item.state = State::Failed(d, f),
                    }
                }
                Message::BatchEnd => {
                    if let Some(r) = self.running.take() {
                        let is = |want: fn(&State) -> bool| r.queue.iter().filter(|q| self.items.iter().any(|i| i.id == q.0 && want(&i.state))).count();
                        let done = is(|s| matches!(s, State::Done(..)));
                        if self.ending != Ending::Cancelled {
                            self.ending = if is(|s| matches!(s, State::Failed(..))) > 0 { Ending::Failed } else { Ending::Success(done) };
                        }
                    }
                    if self.closing {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                Message::Images(images) => self.add(ctx, images),
                Message::Folder(folder) => {
                    self.writable = disc::writable(&folder);
                    self.output = folder;
                    self.ending = Ending::None;
                    // Results of an earlier batch stay with their folder.
                    for item in &mut self.items {
                        if let State::Done(d, ..) | State::Failed(d, _) = &item.state {
                            item.state = State::Ready(d.clone());
                        }
                    }
                    self.refresh_existing();
                }
            }
        }
    }

    /// Native dialogs block: each one runs in its own thread.
    fn dialog(&self, ctx: &egui::Context, folder: bool) {
        if self.dialog_open.swap(true, Ordering::SeqCst) {
            return;
        }
        let (send, ctx, open, title) = (self.send.clone(), ctx.clone(), self.dialog_open.clone(), if folder { self.lang.output() } else { self.lang.choose() });
        let start = self.output.clone();
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new().set_title(title);
            let message = if folder {
                dialog.set_directory(start).pick_folder().map(Message::Folder)
            } else {
                dialog
                    .add_filter("ISO", &["iso", "ISO", "001", "bin", "img"])
                    .add_filter("*", &["*"])
                    .pick_files()
                    .map(Message::Images)
            };
            if let Some(m) = message {
                let _ = send.send(m);
            }
            open.store(false, Ordering::SeqCst);
            ctx.request_repaint();
        });
    }

    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
            let p = ui.painter();
            p.circle_filled(rect.center(), 16.0, ACCENT);
            p.circle_stroke(rect.center(), 9.0, Stroke::new(2.0, TEXT));
            p.circle_filled(rect.center(), 2.5, TEXT);
            ui.add_space(4.0);
            ui.label(RichText::new("OpenFayth Disc Converter").size(23.0).strong().color(TEXT));
        });
        ui.add_space(2.0);
        ui.label(RichText::new(self.lang.subtitle()).color(MUTED));
    }

    fn drop_zone(&mut self, ui: &mut egui::Ui, hovering: bool) {
        let wide_value = self.items.is_empty();
        let height = if wide_value { ui.available_height().max(200.0) } else { 74.0 };
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let edge = rect.shrink(1.0);
        ui.painter().rect_filled(edge, CornerRadius::same(12), if hovering { CARD } else { PANEL });
        let corners = [edge.left_top(), edge.right_top(), edge.right_bottom(), edge.left_bottom(), edge.left_top()];
        let stroke = Stroke::new(1.5, if hovering { ACCENT_LIGHT } else { BORDER });
        ui.painter().extend(egui::Shape::dashed_line(&corners, stroke, 8.0, 6.0));
        let button = egui::Button::new(RichText::new(self.lang.choose()).color(TEXT)).fill(CARD).stroke(Stroke::new(1.0, ACCENT));
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(edge.shrink(14.0)).layout(Layout::top_down(Align::Center)));
        let clicked = if wide_value {
            content.add_space((edge.height() - 28.0 - 150.0).max(0.0) / 2.0);
            let (icon, _) = content.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
            let p = content.painter();
            p.circle_stroke(icon.center(), 26.0, Stroke::new(2.0, ACCENT));
            p.circle_stroke(icon.center(), 7.0, Stroke::new(2.0, ACCENT));
            content.add_space(8.0);
            content.label(RichText::new(self.lang.drop_here()).size(20.0).color(TEXT));
            content.label(RichText::new(self.lang.drop_hint()).color(MUTED));
            content.add_space(10.0);
            content.add(button).clicked()
        } else {
            content.label(RichText::new(self.lang.drop_here()).color(MUTED));
            content.add(button).clicked()
        };
        if clicked {
            self.dialog(ui.ctx(), false);
        }
    }

    fn cards(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let busy = self.running.as_ref().map(|r| r.queue[r.current].0);
        let pending: Vec<u64> = self.pending().iter().map(|p| p.0).collect();
        let mut remove = None;
        for (index, item) in self.items.iter_mut().enumerate() {
            let (color, message) = match &item.state {
                State::Checking => (MUTED, lang.checking_image().to_string()),
                State::Refused(p) => (BAD, lang.problem(p)),
                State::Ready(d) if item.exists && !item.again => (WARNING, lang.already(&d.kind.file_name())),
                State::Ready(d) if self.running.is_none() && !pending.contains(&item.id) => (WARNING, lang.same_as_above().to_string()),
                State::Ready(d) => (ACCENT_LIGHT, lang.ready(d.kind, d.size)),
                State::Done(d, size) => (GOOD, lang.created(&d.kind.file_name(), *size)),
                State::Failed(_, f) => (BAD, lang.failure(f)),
            };
            let border = if busy == Some(item.id) { ACCENT } else { BORDER };
            egui::Frame::new()
                .fill(CARD)
                .stroke(Stroke::new(1.0, border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let name = item.path.file_name().unwrap_or(item.path.as_os_str()).to_string_lossy();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.running.is_none() && ui.add(egui::Button::new(RichText::new("×").size(20.0).color(MUTED)).frame(false)).on_hover_text(lang.remove()).clicked() {
                                remove = Some(index);
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(RichText::new(name).strong().color(TEXT)).truncate()).on_hover_text(item.path.display().to_string());
                            });
                        });
                    });
                    ui.horizontal_top(|ui| {
                        let (dot, _) = ui.allocate_exact_size(Vec2::new(10.0, 18.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 4.5, color);
                        ui.add(egui::Label::new(RichText::new(message).color(color)).wrap());
                    });
                    if self.running.is_none() && item.exists && !item.again && matches!(item.state, State::Ready(_)) && ui.button(lang.again()).clicked() {
                        item.again = true;
                        self.ending = Ending::None;
                    }
                });
            ui.add_space(8.0);
        }
        if let Some(i) = remove {
            self.items.remove(i);
            self.ending = Ending::None;
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        let lang = self.lang;
        let ctx = ui.ctx().clone();
        ui.label(RichText::new(lang.output()).color(MUTED).size(13.0));
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(self.running.is_none(), egui::Button::new(lang.change())).clicked() {
                    self.dialog(&ctx, true);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let shown = self.output.display().to_string();
                    ui.add(egui::Label::new(RichText::new(&shown).color(TEXT)).truncate()).on_hover_text(shown.clone());
                });
            });
        });
        if !self.writable {
            ui.add(egui::Label::new(RichText::new(lang.not_writable()).color(BAD)).wrap());
        }
        ui.add_space(10.0);

        if let Some(r) = &self.running {
            let total: u64 = r.queue.iter().map(|q| q.1).sum::<u64>().max(1);
            let before: u64 = r.queue[..r.current].iter().map(|q| q.1).sum();
            let (id, size) = r.queue[r.current];
            let fraction = ((before as f64 + size as f64 * r.fraction as f64) / total as f64) as f32;
            let kind = self.items.iter().find(|i| i.id == id).and_then(|i| match &i.state {
                State::Ready(d) | State::Failed(d, _) | State::Done(d, ..) => Some(d.kind),
                _ => None,
            });
            let cancelling = r.cancel.load(Ordering::Relaxed);
            let mut label = match kind {
                Some(k) if !cancelling => lang.step(r.step, k).to_string(),
                _ => lang.cancelling().to_string(),
            };
            if r.queue.len() > 1 {
                label = format!("{} — {label}", lang.disc_of(r.current + 1, r.queue.len()));
            }
            let elapsed = r.started.elapsed().as_secs_f32();
            let left = (fraction > 0.02 && fraction < 0.999 && elapsed > 1.5 && !cancelling)
                .then(|| lang.time_left((elapsed * (1.0 - fraction) / fraction).ceil() as u64));
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(left) = left {
                        ui.label(RichText::new(left).color(MUTED));
                    }
                });
            });
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_height(22.0)
                    .corner_radius(CornerRadius::same(6))
                    .fill(ACCENT)
                    .text(RichText::new(format!("{} %", (fraction * 100.0).floor() as u32)).color(TEXT)),
            );
            ui.add_space(10.0);
            if ui.add_enabled_ui(!cancelling, |ui| wide(ui, lang.cancel(), CARD, BORDER)).inner.clicked() {
                r.cancel.store(true, Ordering::Relaxed);
            }
            // The clock of the time left advances even without news from the worker.
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            return;
        }

        match self.ending {
            Ending::Success(n) => {
                let (title, copy) = if n > 1 { (lang.success_many(), lang.copy_many()) } else { (lang.success_one(), lang.copy_one()) };
                egui::Frame::new()
                    .fill(Color32::from_rgb(0x10, 0x33, 0x3a))
                    .stroke(Stroke::new(1.0, GOOD))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(title).size(17.0).strong().color(GOOD));
                        ui.add(egui::Label::new(RichText::new(copy).color(TEXT)).wrap());
                        ui.add_space(4.0);
                        if ui.button(lang.open_folder()).clicked() {
                            open_folder(&self.output);
                        }
                    });
                ui.add_space(10.0);
            }
            Ending::Cancelled => {
                ui.add(egui::Label::new(RichText::new(lang.stopped()).color(WARNING)).wrap());
                ui.add_space(6.0);
            }
            Ending::Failed => {
                ui.add(egui::Label::new(RichText::new(lang.some_failed()).color(BAD)).wrap());
                ui.add_space(6.0);
            }
            Ending::None => {}
        }
        let ready = !self.pending().is_empty() && self.writable && !self.items.iter().any(|i| matches!(i.state, State::Checking));
        let fill = if ready { ACCENT } else { CARD };
        if ui.add_enabled_ui(ready, |ui| wide(ui, lang.convert(), fill, fill)).inner.clicked() {
            self.start(&ctx);
        }
    }
}

/// A button across the window, its label centred.
fn wide(ui: &mut egui::Ui, label: &str, fill: Color32, border: Color32) -> egui::Response {
    let button = egui::Button::new(RichText::new(label).size(17.0).strong().color(TEXT))
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8));
    ui.add_sized([ui.available_width(), 42.0], button)
}

fn open_folder(folder: &Path) {
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    // Reap the child so that it does not linger.
    if let Ok(mut child) = std::process::Command::new(program).arg(folder).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals = egui::Visuals::dark();
        s.visuals.panel_fill = BACKGROUND;
        s.visuals.window_fill = PANEL;
        s.visuals.extreme_bg_color = Color32::from_rgb(0x07, 0x0c, 0x22);
        s.visuals.widgets.noninteractive.fg_stroke.color = TEXT;
        s.visuals.widgets.noninteractive.bg_stroke.color = BORDER;
        for w in [&mut s.visuals.widgets.inactive, &mut s.visuals.widgets.hovered, &mut s.visuals.widgets.active] {
            w.fg_stroke.color = TEXT;
            w.corner_radius = CornerRadius::same(6);
        }
        s.visuals.widgets.inactive.weak_bg_fill = BORDER;
        s.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x3a, 0x50, 0x9c);
        s.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT_LIGHT);
        s.visuals.widgets.active.weak_bg_fill = ACCENT;
        s.visuals.selection.bg_fill = ACCENT;
        s.spacing.button_padding = Vec2::new(14.0, 6.0);
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.interaction.selectable_labels = false;
        for (style, size) in [(egui::TextStyle::Body, 15.0), (egui::TextStyle::Button, 15.0), (egui::TextStyle::Small, 12.0)] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        let (dropped, hovering, close) = ctx.input(|i| {
            let dropped: Vec<PathBuf> = i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
            (dropped, !i.raw.hovered_files.is_empty(), i.viewport().close_requested())
        });
        if !dropped.is_empty() {
            self.add(&ctx, dropped);
        }
        // Closing during a conversion cancels it first, so that nothing is left behind.
        if close {
            if let Some(r) = &self.running {
                r.cancel.store(true, Ordering::Relaxed);
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }

        egui::Panel::bottom("footer")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(Margin::symmetric(22, 16)))
            .show(ui, |ui| self.footer(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACKGROUND).inner_margin(Margin::symmetric(22, 18)))
            .show(ui, |ui| {
                self.header(ui);
                ui.add_space(14.0);
                if self.items.is_empty() {
                    self.drop_zone(ui, hovering);
                } else {
                    if self.running.is_none() {
                        self.drop_zone(ui, hovering);
                        ui.add_space(10.0);
                    }
                    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.cards(ui));
                }
                if hovering {
                    let r = ui.max_rect();
                    ui.painter().rect_stroke(r, CornerRadius::same(12), Stroke::new(2.0, ACCENT_LIGHT), StrokeKind::Outside);
                }
            });

        #[cfg(feature = "shots")]
        {
            let ready = !self.pending().is_empty() && !self.items.iter().any(|i| matches!(i.state, State::Checking));
            let (start, cancel) = self.shots.run(&ctx, ready && self.running.is_none());
            if start {
                self.start(&ctx);
            }
            if let (true, Some(r)) = (cancel, &self.running) {
                r.cancel.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// A plain disc drawn by the program.
fn icon() -> egui::IconData {
    const N: u32 = 64;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let d = (x as f32 - 31.5).hypot(y as f32 - 31.5);
            let c = if d > 31.0 { Color32::TRANSPARENT } else if d < 4.0 || (13.0..18.0).contains(&d) { TEXT } else { ACCENT };
            rgba.extend(c.to_array());
        }
    }
    egui::IconData { rgba, width: N, height: N }
}

/// winit stops the program if this library is missing from an X11 session: then leave the choice to it.
#[cfg(target_os = "linux")]
fn x11_keyboard_library() -> bool {
    #[link(name = "dl")]
    extern "C" {
        fn dlopen(file: *const std::ffi::c_char, mode: i32) -> *mut std::ffi::c_void;
    }
    const RTLD_NOW: i32 = 2;
    // SAFETY: a constant, nul-terminated name; the handle is deliberately kept.
    !unsafe { dlopen(c"libxkbcommon-x11.so.0".as_ptr(), RTLD_NOW) }.is_null()
}

pub fn run(images: Vec<PathBuf>) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OpenFayth Disc Converter")
            .with_app_id("openfayth-disc-converter")
            .with_inner_size([720.0, 680.0])
            .with_min_inner_size([620.0, 600.0])
            .with_icon(icon()),
        ..Default::default()
    };
    #[cfg(feature = "shots")]
    if std::env::var_os("SHOT_SMALL").is_some() {
        options.viewport = options.viewport.with_inner_size([620.0, 600.0]);
    }
    // Files can only be dropped on an X11 window (winit has no drag and drop on Wayland): use XWayland when present.
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) && x11_keyboard_library() {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_x11();
        }));
    }
    eframe::run_native("openfayth-disc-converter", options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, images)))))
        .map_err(|e| e.to_string())
}

/// Development only: saves a picture of the window, to review each state.
#[cfg(feature = "shots")]
mod shots {
    use super::egui;
    use std::time::Instant;

    /// Slows a conversion down so that it can be pictured.
    pub fn slow() {
        if let Some(ms) = std::env::var("SHOT_SLOW").ok().and_then(|v| v.parse().ok()) {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    }

    pub struct Shots {
        file: Option<std::path::PathBuf>,
        /// Seconds before the picture.
        after: f32,
        convert: bool,
        cancel_after: f32,
        began: Instant,
        started: Option<Instant>,
        asked: bool,
        image: std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<egui::ColorImage>>>>,
    }

    impl Shots {
        pub fn from_env() -> Shots {
            let number = |n: &str, d: f32| std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
            Shots {
                file: std::env::var_os("SHOT").map(Into::into),
                after: number("SHOT_AFTER", 2.0),
                convert: std::env::var_os("SHOT_CONVERT").is_some(),
                cancel_after: number("SHOT_CANCEL", f32::MAX),
                began: Instant::now(),
                started: None,
                asked: false,
                image: Default::default(),
            }
        }

        pub fn run(&mut self, ctx: &egui::Context, ready: bool) -> (bool, bool) {
            let Some(file) = &self.file else { return (false, false) };
            ctx.request_repaint();
            let start = self.convert && ready && self.started.is_none();
            if start {
                self.started = Some(Instant::now());
            }
            let cancel = self.started.is_some_and(|s| s.elapsed().as_secs_f32() > self.cancel_after);
            if let Some(image) = self.image.lock().unwrap().take() {
                let out = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
                let mut encoder = png::Encoder::new(out, image.resolution()[0] as u32, image.resolution()[1] as u32);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let bytes: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
                encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
                self.file = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if !self.asked && self.began.elapsed().as_secs_f32() > self.after {
                self.asked = true;
                let image = self.image.clone();
                let callback = egui::ScreenshotCallback::new(move |i| *image.lock().unwrap() = Some(i));
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
            }
            (start, cancel)
        }
    }
}
