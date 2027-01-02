#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]
use gpui_kit::component::button::*;
use gpui_kit::component::empty::Empty;
use gpui_kit::component::label::Label;
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::toolbar::{Toolbar, ToolbarGroup};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use plybridge_conversion as core;
mod focus_geometry;
mod focus_reveal;
mod format_suite_ui;
use format_suite_ui::{FormatSuiteUi, WorkspaceMode};
mod operation_progress;
mod presentation;
use presentation::BadgeTone;
mod preview_result;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

// GPUI Label paints the theme foreground explicitly rather than inheriting
// Tag's foreground. Apply our semantic palette to both, preserving the
// accessible Label, stable ID, shape, text and native theme/focus mechanics.
fn semantic_badge(tone: BadgeTone, dark: bool, outline: bool, label: Label) -> Tag {
    let (tag, label) = if let Some(palette) = presentation::badge_palette(tone, dark) {
        let foreground = rgb(palette.foreground).into();
        (
            Tag::custom(
                rgb(palette.background).into(),
                foreground,
                rgb(palette.border).into(),
            ),
            label.text_color(foreground),
        )
    } else {
        (Tag::secondary(), label)
    };
    let tag = if outline { tag.outline() } else { tag };
    tag.text_base().child(label)
}

fn benchmark_tone(status: core::BenchmarkStatus) -> BadgeTone {
    match status {
        core::BenchmarkStatus::Valid => BadgeTone::Success,
        core::BenchmarkStatus::Scoped => BadgeTone::Warning,
        core::BenchmarkStatus::Invalid => BadgeTone::Danger,
        core::BenchmarkStatus::Unavailable => BadgeTone::Neutral,
    }
}

#[derive(Default)]
struct Games(Vec<core::Preview>, u32, u32);

impl Games {
    // Width is measured in logical pixels, not the physical viewport: a
    // low-vision user at 200% needs the same compact layout as a narrow window.
    fn compact(&self) -> bool {
        self.2 < 880
    }

    fn headers(&self) -> &'static [&'static str] {
        if self.compact() {
            &["No.", "Players", "Result"]
        } else {
            &["No.", "White", "Black", "Event", "Result", "Plies"]
        }
    }

    fn score_column(&self) -> usize {
        if self.compact() { 2 } else { 4 }
    }

    fn cell(&self, row: usize, col: usize) -> String {
        let Some(r) = self.0.get(row) else {
            return String::new();
        };
        if self.compact() {
            return match col {
                0 => r.ordinal.to_string(),
                1 => format!(
                    "White: {}\nBlack: {}",
                    r.white.as_deref().unwrap_or("?"),
                    r.black.as_deref().unwrap_or("?")
                ),
                2 => preview_result::score_text(&r.result).0.into(),
                _ => String::new(),
            };
        }
        match col {
            0 => r.ordinal.to_string(),
            1 => r.white.clone().unwrap_or_else(|| "?".into()),
            2 => r.black.clone().unwrap_or_else(|| "?".into()),
            3 => r.event.clone().unwrap_or_else(|| "?".into()),
            4 => preview_result::score_text(&r.result).0.into(),
            5 => r.plies.to_string(),
            _ => String::new(),
        }
    }
    fn compact_row_height(&self, window: &Window) -> f32 {
        let scale = self.1.max(100) as f32 / 100.;
        // Measure the exact displayed names with the native text shaper at
        // the selected font size and a conservative inner column width. At
        // most 40 preview records are displayed. Extremely long/malformed
        // names remain fully available via AX and selected detail; never
        // shape unbounded text merely to choose a row height.
        let wrap_width = px(((self.2 as f32 * 0.62).floor() - 24.).max(1.) * scale);
        let style = window.text_style();
        let font = style.font();
        let count_lines = |name: Option<&str>| -> usize {
            let name = name.unwrap_or("?");
            if name.len() > 512 {
                return 2;
            }
            let text: SharedString = name.to_owned().into();
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_text(text, px(16. * scale), &[run], Some(wrap_width), Some(2))
                .map_or(2, |lines| {
                    lines
                        .iter()
                        .map(|line| line.wrap_boundaries().len() + 1)
                        .sum::<usize>()
                        .clamp(1, 2)
                })
        };
        let max_lines = self
            .0
            .iter()
            .map(|record| {
                count_lines(record.white.as_deref()) + count_lines(record.black.as_deref())
            })
            .max()
            .unwrap_or(2);
        // Allow 26 logical pixels per line plus 16 for spacing/padding;
        // reserve both players even with a two-line name.
        (16. + 26. * max_lines as f32) * scale
    }

    fn width_fraction(&self, column: usize) -> f32 {
        if self.compact() {
            [0.13, 0.62, 0.25][column]
        } else {
            [0.07, 0.285, 0.285, 0.19, 0.115, 0.055][column]
        }
    }
}
impl TableDelegate for Games {
    fn columns_count(&self, _: &App) -> usize {
        self.headers().len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.0.len()
    }
    fn column(&self, column: usize, _: &App) -> Column {
        let name = self.headers()[column];
        // Reserve space for the native scrollbar and the frame, rather than
        // forcing a minimum grid width that hides the result at 200%.
        let width = self.2 as f32;
        Column::new(name, name).width(px((width * self.width_fraction(column)).floor()
            * self.1.max(100) as f32
            / 100.))
    }
    fn render_th(
        &mut self,
        column: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .w_full()
            .font_semibold()
            .text_color(cx.theme().foreground)
            .child(self.headers()[column])
    }
    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let cell = div().w_full().min_w_0();
        if self.compact()
            && column == 1
            && let Some(record) = self.0.get(row)
        {
            // Chess notation order is White then Black. The cell AX name
            // remains explicitly labelled by colour (cell_label below),
            // while visual rows do not repeat the words White/Black.
            let max_name_height = px(52. * self.1.max(100) as f32 / 100.);
            cell.v_flex()
                .gap_1()
                .overflow_hidden()
                .child(
                    div()
                        .whitespace_normal()
                        .max_h(max_name_height)
                        .overflow_hidden()
                        .child(record.white.as_deref().unwrap_or("?").to_owned()),
                )
                .child(
                    div()
                        .whitespace_normal()
                        .max_h(max_name_height)
                        .overflow_hidden()
                        .child(record.black.as_deref().unwrap_or("?").to_owned()),
                )
        } else if self.compact() {
            cell.whitespace_normal().child(self.cell(row, column))
        } else {
            cell.truncate().child(self.cell(row, column))
        }
    }
    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        if column == self.score_column() {
            return self
                .0
                .get(row)
                .map(|r| preview_result::score_text(&r.result).1.into());
        }
        Some(self.cell(row, column).into())
    }
    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        self.cell(row, column)
    }
}

enum Finished {
    Inspection(core::Result<core::Inspection>),
    Conversion(Box<core::Receipt>),
    BrettWrite(Box<core::BrettWriteReceipt>),
    Benchmark(core::Result<core::BenchmarkReport>),
    QueryBenchmark(core::Result<core::QueryBenchmarkReport>),
    FormatSuite(core::Result<core::FormatSuiteReport>),
}
#[derive(Default)]
struct Mailbox {
    progress: Option<core::Progress>,
    finished: Option<Finished>,
}
struct Workspace {
    mode: WorkspaceMode,
    suite: FormatSuiteUi,
    suite_status: String,
    suite_source_focus: FocusHandle,
    suite_scratch_focus: FocusHandle,
    suite_operation_focus: FocusHandle,
    suite_receipt_focus: FocusHandle,
    source: Option<PathBuf>,
    destination: Option<PathBuf>,
    completed_route: Option<PathBuf>,
    inspection: Option<core::Inspection>,
    receipt: Option<core::Receipt>,
    brett_receipt: Option<core::BrettWriteReceipt>,
    benchmark_report: Option<core::BenchmarkReport>,
    query_benchmark_report: Option<core::QueryBenchmarkReport>,
    latest_benchmark: bool,
    query_result_dismissed: bool,
    query_previous_status: Option<String>,
    query_saved_feedback: Option<String>,
    query_return_focus: FocusHandle,
    benchmark_status: Option<String>,
    action_feedback: Option<String>,
    benchmark_receipt_focus: FocusHandle,
    target: core::Format,
    cbtool: Option<PathBuf>,
    status: String,
    policy: core::Policy,
    cancel: Option<core::Cancel>,
    operation_progress: operation_progress::OperationProgress,
    table: Entity<TableState<Games>>,
    scale: u32,
    source_focus: FocusHandle,
    destination_focus: FocusHandle,
    receipt_focus: FocusHandle,
    brett_receipt_focus: FocusHandle,
    operation_focus: FocusHandle,
    restore_source_focus: bool,
    dark: bool,
    show_details: bool,
    show_drivers: bool,
    focus_reveal: focus_reveal::FocusReveal,
}
impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        window.set_window_title("PlyBridge — Convert");
        let dark = ThemeMode::from(window.appearance()).is_dark();
        Theme::change(ThemeMode::from(window.appearance()), Some(window), cx);
        Self::apply_dark_control_borders(dark, cx);
        let table = cx.new(|cx| TableState::new(Games::default(), window, cx).row_selectable(true));
        // The table keeps native row selection and keyboard navigation. Refresh
        // only the surrounding view when the selected record changes.
        cx.subscribe(&table, |this, _, event, cx| {
            if matches!(event, TableEvent::SelectRow(_) | TableEvent::ClearSelection) {
                this.focus_reveal.selection_reflow();
                cx.notify();
            }
        })
        .detach();
        let mut this = Self {
            mode: WorkspaceMode::Convert,
            suite: FormatSuiteUi::default(),
            suite_status: "Choose an authored PGN to compare formats.".into(),
            suite_source_focus: cx.focus_handle(),
            suite_scratch_focus: cx.focus_handle(),
            suite_operation_focus: cx.focus_handle(),
            suite_receipt_focus: cx.focus_handle(),
            source: None,
            destination: None,
            completed_route: None,
            inspection: None,
            receipt: None,
            brett_receipt: None,
            benchmark_report: None,
            query_benchmark_report: None,
            latest_benchmark: false,
            query_result_dismissed: false,
            query_previous_status: None,
            query_saved_feedback: None,
            query_return_focus: cx.focus_handle(),
            benchmark_status: None,
            action_feedback: None,
            benchmark_receipt_focus: cx.focus_handle(),
            target: core::Format::Pgn,
            cbtool: None,
            status: "Open a local chess database.".into(),
            policy: core::Policy::Strict,
            cancel: None,
            operation_progress: Default::default(),
            table,
            scale: 100,
            source_focus: cx.focus_handle(),
            destination_focus: cx.focus_handle(),
            receipt_focus: cx.focus_handle(),
            brett_receipt_focus: cx.focus_handle(),
            operation_focus: cx.focus_handle(),
            restore_source_focus: false,
            dark,
            show_details: false,
            show_drivers: false,
            focus_reveal: focus_reveal::FocusReveal::default(),
        };
        // Optional local source argument for opening files and reproducible runtime tests.
        let mut args = std::env::args_os().skip(1);
        if let Some(source) = args.next() {
            this.select(PathBuf::from(source), window, cx);
            this.destination = args.next().map(PathBuf::from);
        }
        this
    }
    fn apply_dark_control_borders(dark: bool, cx: &mut App) {
        if dark {
            // Default/secondary buttons use input/border respectively. Keep
            // native foreground and focus colors, but make resting dark
            // outlines distinguishable from both the card and the canvas.
            Theme::update(cx, |theme| {
                theme.colors.border = rgb(0x707070).into();
                theme.colors.input = rgb(0x777777).into();
            });
        }
    }
    fn set_scale(&mut self, scale: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.scale = scale.clamp(100, 200);
        let size = px(16. * self.scale as f32 / 100.);
        Theme::update(cx, |theme| theme.font_size = size);
        window.set_rem_size(size);
        self.table.update(cx, |table, cx| {
            table.delegate_mut().1 = self.scale;
            table.refresh(cx);
        });
        cx.notify();
    }
    fn busy(&self) -> bool {
        self.cancel.is_some()
    }
    fn request_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = &self.cancel
            && self.operation_progress.request_cancel()
        {
            token.cancel();
            let status = "Cancelling…".to_owned();
            if self.mode == WorkspaceMode::Compare {
                self.suite_status = status;
            } else {
                if self.latest_benchmark {
                    self.benchmark_status = Some(status.clone());
                }
                self.status = status;
            }
            cx.notify();
        }
    }
    fn operation_bar(&self, id: &'static str, label: &'static str) -> Progress {
        let percent = self.operation_progress.percent();
        Progress::new(id)
            .accessibility_label(label)
            .loading(percent.is_none())
            .value(percent.unwrap_or(0.))
    }
    fn select(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.source = Some(path.clone());
        self.destination = None;
        self.completed_route = None;
        self.inspection = None;
        self.receipt = None;
        self.brett_receipt = None;
        self.benchmark_report = None;
        self.query_benchmark_report = None;
        self.latest_benchmark = false;
        self.query_result_dismissed = false;
        self.query_previous_status = None;
        self.query_saved_feedback = None;
        self.benchmark_status = None;
        self.action_feedback = None;
        self.policy = core::Policy::Strict;
        self.cbtool = None;
        self.show_details = false;
        self.show_drivers = false;
        self.table.update(cx, |t, cx| {
            t.delegate_mut().0.clear();
            t.refresh(cx);
            t.clear_selection(cx);
        });
        self.status = "Inspecting source…".into();
        let cancel = core::Cancel::default();
        self.operation_progress = Default::default();
        self.cancel = Some(cancel.clone());
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let worker = mailbox.clone();
        let spawned = std::thread::Builder::new()
            .name("plybridge-native".into())
            .stack_size(core::WORKER_STACK_BYTES)
            .spawn(move || {
                let result = core::detect(&path).and_then(|f| core::inspect(&path, f, 40, &cancel));
                worker.lock().expect("mailbox").finished = Some(Finished::Inspection(result));
            });
        if let Err(e) = spawned {
            self.cancel = None;
            self.status = format!("Cannot start native worker: {e}");
            cx.notify();
            return;
        }
        self.poll(mailbox, window, cx);
    }
    fn preflight(&self) -> core::Result<core::Plan> {
        let failure = || core::Failure {
            message: "Choose an inspected source and a new destination.".into(),
            cancelled: false,
        };
        let source = self.source.as_ref().ok_or_else(failure)?;
        let destination = self.destination.as_ref().ok_or_else(failure)?;
        let format = self.inspection.as_ref().ok_or_else(failure)?.driver.format;
        if self.cbtool.is_some()
            && !(matches!(format, core::Format::ChessBase | core::Format::ChessBase2)
                && self.target == core::Format::Pgn
                && self.policy == core::Policy::NativeProjection)
        {
            return Err(core::Failure {message: "CBTool requires ChessBase to PGN and explicit native projection consent; select native driver or authorize projection.".into(), cancelled:false});
        }
        core::plan(source, format, destination, self.target, self.policy)
    }
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let plan = match self.preflight() {
            Ok(p) => p,
            Err(e) => {
                let message = format!("Cannot start conversion: {e}");
                if self.latest_benchmark || self.receipt.is_some() || self.brett_receipt.is_some() {
                    self.action_feedback = Some(message);
                } else {
                    self.status = message;
                }
                cx.notify();
                return;
            }
        };
        self.receipt = None;
        self.brett_receipt = None;
        self.benchmark_report = None;
        self.query_benchmark_report = None;
        self.latest_benchmark = false;
        self.query_result_dismissed = false;
        self.query_previous_status = None;
        self.query_saved_feedback = None;
        self.benchmark_status = None;
        self.action_feedback = None;
        let cbtool = self.cbtool.clone();
        self.status = if cbtool.is_some() {
            "Starting independent CBTool conversion…"
        } else {
            "Starting native conversion…"
        }
        .into();
        let cancel = core::Cancel::default();
        self.operation_progress = Default::default();
        self.cancel = Some(cancel.clone());
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let worker = mailbox.clone();
        let spawned = std::thread::Builder::new()
            .name("plybridge-native".into())
            .stack_size(core::WORKER_STACK_BYTES)
            .spawn(move || {
                let progress = |p| worker.lock().expect("mailbox").progress = Some(p);
                let receipt = if let Some(exe) = cbtool {
                    core::execute_cbtool(plan, &exe, &cancel, progress)
                } else {
                    core::execute(plan, &cancel, progress)
                };
                worker.lock().expect("mailbox").finished =
                    Some(Finished::Conversion(Box::new(receipt)));
            });
        if let Err(e) = spawned {
            self.cancel = None;
            self.status = format!("Cannot start native worker: {e}");
            cx.notify();
            return;
        }
        self.poll(mailbox, window, cx);
    }
    fn start_brett_write(
        &mut self,
        format: core::Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || !self
                .inspection
                .as_ref()
                .is_some_and(|i| i.driver.format == core::Format::Pgn)
        {
            return;
        }
        let Some(source) = self.source.clone() else {
            return;
        };
        // The explicit Brett writer action authorizes the separate helper, not
        // a fallback. Prefer the installed adjacent helper when available.
        let installed = std::env::current_exe().ok().and_then(|p| {
            let name = if cfg!(windows) {
                "brett-format-driver.exe"
            } else {
                "brett-format-driver"
            };
            let candidate = p.parent()?.join(name);
            candidate.is_file().then_some(candidate)
        });
        let helper = installed.or_else(|| {
            rfd::FileDialog::new()
                .set_title("Select trusted Brett format helper")
                .set_parent(window)
                .pick_file()
        });
        let Some(helper) = helper else {
            return;
        };
        let suffix = match format {
            core::Format::ChessBase => "cbh-folder",
            core::Format::ChessBase2 => "2cbh-folder",
            core::Format::Scid4 => "scid4",
            _ => return,
        };
        let Some(destination) = rfd::FileDialog::new()
            .set_title("Choose new verified Brett output folder name")
            .set_parent(window)
            .set_file_name(format!("converted.{suffix}"))
            .save_file()
        else {
            return;
        };
        let plan = match core::plan_brett_write(&source, &destination, format, &helper) {
            Ok(plan) => plan,
            Err(e) => {
                let message = format!("Cannot start Brett writer: {e}");
                if self.latest_benchmark || self.receipt.is_some() || self.brett_receipt.is_some() {
                    self.action_feedback = Some(message);
                } else {
                    self.status = message;
                }
                cx.notify();
                return;
            }
        };
        self.receipt = None;
        self.brett_receipt = None;
        self.benchmark_report = None;
        self.query_benchmark_report = None;
        self.latest_benchmark = false;
        self.query_result_dismissed = false;
        self.query_previous_status = None;
        self.query_saved_feedback = None;
        self.benchmark_status = None;
        self.action_feedback = None;
        self.status = "Starting explicit strict Brett writer…".into();
        let cancel = core::Cancel::default();
        self.operation_progress = Default::default();
        self.cancel = Some(cancel.clone());
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let worker = mailbox.clone();
        let spawned = std::thread::Builder::new()
            .name("plybridge-brett-writer".into())
            .stack_size(core::WORKER_STACK_BYTES)
            .spawn(move || {
                let r = core::execute_brett_write(plan, &cancel, |p| {
                    worker.lock().expect("mailbox").progress = Some(p);
                });
                worker.lock().expect("mailbox").finished = Some(Finished::BrettWrite(Box::new(r)));
            });
        if let Err(e) = spawned {
            self.cancel = None;
            self.status = format!("Cannot start Brett writer: {e}");
            cx.notify();
            return;
        }
        self.poll(mailbox, window, cx);
    }
    fn start_benchmark(
        &mut self,
        reference: Option<(core::ReferenceBackend, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_benchmark_selected(reference, None, window, cx);
    }
    fn start_benchmark_selected(
        &mut self,
        reference: Option<(core::ReferenceBackend, PathBuf)>,
        writer: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        let (Some(source), Some(info)) = (&self.source, &self.inspection) else {
            return;
        };
        let source = source.clone();
        let format = info.driver.format;
        self.benchmark_report = None;
        self.query_benchmark_report = None;
        self.latest_benchmark = true;
        self.action_feedback = None;
        self.query_result_dismissed = false;
        self.query_previous_status = None;
        self.query_saved_feedback = None;
        self.status = if writer.is_some() {
            "Comparing verified fresh SI4 writes…"
        } else if reference.is_some() {
            "Comparing verified PGN exports…"
        } else {
            "Benchmarking full logical read…"
        }
        .into();
        self.benchmark_status = Some(self.status.clone());
        let cancel = core::Cancel::default();
        self.operation_progress = Default::default();
        self.cancel = Some(cancel.clone());
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let worker = mailbox.clone();
        let spawned = std::thread::Builder::new()
            .name("plybridge-benchmark".into())
            .stack_size(core::WORKER_STACK_BYTES)
            .spawn(move || {
                let progress = |p| {
                    worker.lock().expect("mailbox").progress = Some(p);
                };
                let r = if let Some(exe) = writer {
                    core::benchmark_si4_write(&source, &exe, 3, &cancel, progress)
                } else if let Some((backend, exe)) = reference {
                    core::benchmark_export(&source, format, backend, &exe, 3, &cancel, progress)
                } else {
                    core::benchmark_read(&source, format, 3, &cancel, progress)
                };
                worker.lock().expect("mailbox").finished = Some(Finished::Benchmark(r));
            });
        if let Err(e) = spawned {
            self.cancel = None;
            self.status = format!("Cannot start benchmark: {e}");
            self.benchmark_status = Some(self.status.clone());
            cx.notify();
            return;
        }
        self.poll(mailbox, window, cx);
    }
    fn start_query_benchmark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let (Some(source), Some(info)) = (&self.source, &self.inspection) else {
            return;
        };
        let source = source.clone();
        let format = info.driver.format;
        self.benchmark_report = None;
        self.query_benchmark_report = None;
        self.latest_benchmark = true;
        self.action_feedback = None;
        self.query_previous_status = Some(self.status.clone());
        self.query_result_dismissed = false;
        self.query_saved_feedback = None;
        self.status = "Verifying representative database queries…".into();
        self.benchmark_status = Some(self.status.clone());
        let cancel = core::Cancel::default();
        self.operation_progress = Default::default();
        self.cancel = Some(cancel.clone());
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let worker = mailbox.clone();
        let spawned = std::thread::Builder::new()
            .name("plybridge-query-benchmark".into())
            .stack_size(core::WORKER_STACK_BYTES)
            .spawn(move || {
                let progress = |p| worker.lock().expect("mailbox").progress = Some(p);
                let r = core::benchmark_queries(
                    &source,
                    format,
                    core::QueryBenchmarkConfig::default(),
                    &cancel,
                    progress,
                );
                worker.lock().expect("mailbox").finished = Some(Finished::QueryBenchmark(r));
            });
        if let Err(e) = spawned {
            self.cancel = None;
            self.status = format!("Cannot start query benchmark: {e}");
            self.benchmark_status = Some(self.status.clone());
            cx.notify();
            return;
        }
        self.poll(mailbox, window, cx);
    }
    fn poll(&self, mailbox: Arc<Mutex<Mailbox>>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let started = Instant::now();
            let mut first = true;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let (progress, finished) = {
                    let mut m = mailbox.lock().expect("mailbox");
                    (m.progress.take(), m.finished.take())
                };
                let done = finished.is_some();
                let result = this.update_in(cx, |this, window, cx| {
                    let change = this.operation_progress.tick(
                        progress.map(|p| operation_progress::Report {
                            phase: match p.phase {
                                core::Phase::Writing => operation_progress::Phase::Writing,
                                core::Phase::Verifying => operation_progress::Phase::Verifying,
                                core::Phase::Finalizing => operation_progress::Phase::Finalizing,
                            },
                            records: p.records,
                            total: p.total_records,
                        }),
                        started.elapsed(),
                    );
                    let changed = change.is_some();
                    if let Some(status) = change {
                        if this.mode == WorkspaceMode::Compare {
                            this.suite_status = status;
                        } else {
                            if this.latest_benchmark {
                                this.benchmark_status = Some(status.clone());
                            }
                            this.status = status;
                        }
                    }
                    if let Some(done) = finished {
                        this.cancel = None;
                        this.operation_progress = Default::default();
                        if this.restore_source_focus {
                            this.restore_source_focus = false;
                            this.source_focus.focus(window, cx);
                        }
                        match done {
                            Finished::Inspection(Ok(info)) => {
                                this.target = this
                                    .destination
                                    .as_ref()
                                    .and_then(|p| core::destination_format(p).ok())
                                    .unwrap_or(info.driver.format.other());
                                this.status = if this.destination.is_some() {
                                    "Review the destination."
                                } else {
                                    "Source ready."
                                }
                                .into();
                                this.table.update(cx, |t, cx| {
                                    t.delegate_mut().0 = info.preview.clone();
                                    t.refresh(cx);
                                });
                                this.inspection = Some(info);
                            }
                            Finished::Inspection(Err(e)) => {
                                this.status = if e.cancelled {
                                    "Inspection cancelled.".into()
                                } else {
                                    format!("Inspection failed: {e}")
                                }
                            }
                            Finished::Conversion(receipt) => {
                                let verified =
                                    receipt.verification.as_ref().is_some_and(|v| v.equal);
                                this.status = if receipt.outcome == core::Outcome::Cancelled {
                                    presentation::cancelled_status(verified).into()
                                } else {
                                    format!(
                                        "{:?}: {}; verification {}; {} lost {}.",
                                        receipt.outcome,
                                        presentation::records(receipt.written_records),
                                        if verified { "passed" } else { "not passed" },
                                        receipt.losses.fields,
                                        if receipt.losses.fields == 1 {
                                            "field"
                                        } else {
                                            "fields"
                                        }
                                    )
                                };
                                if receipt.outcome == core::Outcome::Completed
                                    && receipt.verification.as_ref().is_some_and(|v| v.equal)
                                {
                                    this.completed_route = Some(receipt.plan.destination.clone());
                                }
                                this.receipt = Some(*receipt);
                            }
                            Finished::BrettWrite(receipt) => {
                                this.status = format!(
                                    "Brett writer {:?}; exact portable verification {}.",
                                    receipt.outcome,
                                    if receipt
                                        .verification
                                        .as_ref()
                                        .is_some_and(|v| v.logical.equal)
                                    {
                                        "passed"
                                    } else {
                                        "not passed"
                                    }
                                );
                                this.brett_receipt = Some(*receipt);
                            }
                            Finished::Benchmark(Ok(report)) => {
                                this.status = format!(
                                    "Benchmark completed: {}; {} measured driver lanes.",
                                    presentation::records(report.reference_records),
                                    report.lanes.iter().filter(|l| !l.trials.is_empty()).count()
                                );
                                this.benchmark_report = Some(report);
                            }
                            Finished::Benchmark(Err(e)) => {
                                this.status = if e.cancelled {
                                    "Benchmark cancelled.".into()
                                } else {
                                    format!("Benchmark failed: {e}")
                                }
                            }
                            Finished::QueryBenchmark(Ok(report)) => {
                                this.status = presentation::query_completion(
                                    report
                                        .cases
                                        .iter()
                                        .map(|case| (case.status, case.full_membership_verified)),
                                );
                                this.query_benchmark_report = Some(report);
                                this.focus_reveal.scroll.set_offset(point(px(0.), px(0.)));
                                this.benchmark_receipt_focus.focus(window, cx);
                            }
                            Finished::QueryBenchmark(Err(e)) => {
                                this.status = if e.cancelled {
                                    "Query benchmark cancelled.".into()
                                } else {
                                    format!("Query benchmark failed: {e}")
                                };
                            }
                            Finished::FormatSuite(Ok(report)) => {
                                this.suite_status = format!(
                                    "Format comparison complete: {} games; {} format lanes.",
                                    report.selected_records,
                                    report.lanes.len()
                                );
                                this.suite.report = Some(report);
                            }
                            Finished::FormatSuite(Err(e)) => {
                                this.suite_status = if e.cancelled {
                                    format!("Format benchmark cancelled: {e}")
                                } else {
                                    format!("Format comparison failed: {e}")
                                };
                            }
                        }
                        if this.mode == WorkspaceMode::Convert && this.latest_benchmark {
                            this.benchmark_status = Some(this.status.clone());
                        }
                    }
                    if first || changed || done {
                        cx.notify();
                    }
                    first = false;
                });
                if done || result.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.focus_reveal.begin_render(window, cx, self.scale);
        let reveal = &self.focus_reveal;
        let busy = self.busy();
        let scale = self.scale as f32 / 100.;
        let control_height = px(44. * scale);
        let source_label = self
            .source
            .as_ref()
            .map_or("No source selected".into(), |p| {
                p.file_name()
                    .unwrap_or(p.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
        let dest_label = self
            .destination
            .as_ref()
            .map_or("No destination selected".into(), |p| {
                p.file_name()
                    .unwrap_or(p.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
        // The locked segmented TabBar has fixed 20–36px outer and
        // 16–28px inner heights even with Size::Size. At 200% it clips
        // enlarged type. Preserve native Toolbar accessibility and its
        // keyboard navigation with scalable, explicitly toggled mode buttons.
        let mode_group = ToolbarGroup::new("workspace-modes")
            .label("Workspace")
            .gap_1()
            .rounded_lg()
            .p_1()
            .bg(cx.theme().muted)
            .content(
                reveal.wrap(
                    Button::new("mode-convert")
                        .label("Convert")
                        .h(control_height)
                        .ghost()
                        .selected(self.mode == WorkspaceMode::Convert)
                        .toggled(self.mode == WorkspaceMode::Convert)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.switch_mode(WorkspaceMode::Convert, w, cx)
                        })),
                ),
            )
            .content(
                reveal.wrap(
                    Button::new("mode-compare")
                        .label("Compare formats")
                        .h(control_height)
                        .ghost()
                        .selected(self.mode == WorkspaceMode::Compare)
                        .toggled(self.mode == WorkspaceMode::Compare)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.switch_mode(WorkspaceMode::Compare, w, cx)
                        })),
                ),
            );
        let presentation = ToolbarGroup::new("workspace-presentation")
            .label("View options")
            .gap_1()
            .content(
                reveal.wrap(
                    Button::new("smaller")
                        .icon(IconName::Minus)
                        .ghost()
                        .accessibility_label("Smaller text")
                        .tooltip("Smaller text")
                        .h(control_height)
                        .w(control_height)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.set_scale(this.scale.saturating_sub(25), w, cx);
                        })),
                ),
            )
            .content(
                Label::new(format!("Text size {}%", self.scale))
                    .id("workspace-text-size")
                    .font_semibold(),
            )
            .content(
                reveal.wrap(
                    Button::new("larger")
                        .icon(IconName::Plus)
                        .ghost()
                        .accessibility_label("Larger text")
                        .tooltip("Larger text")
                        .h(control_height)
                        .w(control_height)
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.set_scale(this.scale + 25, w, cx);
                        })),
                ),
            )
            .content(div().w_px().h(px(28. * scale)).bg(cx.theme().border).mx_1())
            .content(
                reveal.wrap(
                    Button::new("appearance")
                        .icon(if self.dark {
                            IconName::Sun
                        } else {
                            IconName::Moon
                        })
                        .ghost()
                        .h(control_height)
                        .w(control_height)
                        .accessibility_label(if self.dark {
                            "Light appearance"
                        } else {
                            "Dark appearance"
                        })
                        .tooltip(if self.dark {
                            "Light appearance"
                        } else {
                            "Dark appearance"
                        })
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.dark = !this.dark;
                            Theme::change(
                                if this.dark {
                                    ThemeMode::Dark
                                } else {
                                    ThemeMode::Light
                                },
                                Some(w),
                                cx,
                            );
                            Self::apply_dark_control_borders(this.dark, cx);
                            this.set_scale(this.scale, w, cx);
                        })),
                ),
            );
        let header = Toolbar::new("workspace-toolbar")
            .p_0()
            .gap_2()
            .w_full()
            .flex_wrap()
            .justify_between()
            .content(mode_group)
            .content(presentation);
        let source_button = Button::new("source")
            .label("Open source…")
            .icon(IconName::FolderOpen)
            .large()
            .h(control_height)
            .track_focus(&self.source_focus)
            .disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| {
                let path = rfd::FileDialog::new()
                    .set_title("PlyBridge — Open source")
                    .set_parent(window)
                    .add_filter(
                        "Chess databases",
                        &[
                            "pgn", "pbyte", "cbh", "2cbh", "cbv", "cbz", "si3", "si4", "si5",
                        ],
                    )
                    .pick_file();
                this.source_focus.focus(window, cx);
                if let Some(path) = path {
                    this.restore_source_focus = true;
                    this.select(path, window, cx);
                }
            }));
        let root = div()
            .id("conversion-workspace")
            .v_flex()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&reveal.scroll)
            .p_4()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .id("workspace-toolbar-surface")
                    .w_full()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .pb_3()
                    .child(header),
            );
        if self.mode == WorkspaceMode::Compare {
            let viewport = window.viewport_size();
            let pinned = self.suite.report.is_none()
                && presentation::pin_comparison_action(
                    viewport.width.as_f32(),
                    viewport.height.as_f32(),
                    scale,
                );
            let content = self.render_format_suite(window, cx, pinned);
            if pinned {
                // Two sibling regions in normal flow, not an overlay. The
                // focus reveal handle measures the reduced scroll viewport.
                return div()
                    .id("comparison-shell")
                    .v_flex()
                    .size_full()
                    .bg(cx.theme().background)
                    .text_color(cx.theme().foreground)
                    .child(root.flex_1().min_h_0().h_auto().child(content))
                    .child(self.render_suite_action(cx, true))
                    .into_any_element();
            }
            return root.child(content).into_any_element();
        }
        // A real empty/inspection/error state, not a disabled conversion form.
        // The same named source action and focus handle survive state changes.
        let Some(info) = &self.inspection else {
            let has_source = self.source.is_some();
            // Two real entry points rather than one generic empty form. The
            // comparison task uses the very same mode transition as its tab.
            // Preserve the source action identity / focus return contract.
            if !has_source && !busy {
                let convert = div()
                    .id("welcome-convert-task")
                    .v_flex()
                    .gap_4()
                    .min_w_0()
                    .w_full()
                    .p_5()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .child(Icon::new(IconName::FolderOpen).size(px(38. * scale)))
                    .child(
                        Label::new("Convert chess databases")
                            .id("convert-empty-title")
                            .text_2xl()
                            .line_height(rems(1.8))
                            .font_semibold(),
                    )
                    .child(Label::new("Change database formats.").id("convert-empty-subtitle"))
                    .child(reveal.wrap(source_button.primary().h(px(58. * scale)).w_full()));
                let compare = div()
                    .id("welcome-compare-task")
                    .v_flex()
                    .gap_4()
                    .min_w_0()
                    .w_full()
                    .p_5()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .child(Icon::new(IconName::FileText).size(px(38. * scale)))
                    .child(
                        Label::new("Benchmark databases")
                            .id("compare-empty-title")
                            .text_2xl()
                            .line_height(rems(1.8))
                            .font_semibold(),
                    )
                    .child(Label::new("Compare the same games.").id("compare-empty-subtitle"))
                    .child(
                        reveal.wrap(
                            Button::new("welcome-compare")
                                .label("Compare database formats")
                                .icon(IconName::FileText)
                                .large()
                                .h(px(58. * scale))
                                .w_full()
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.switch_mode(WorkspaceMode::Compare, w, cx)
                                })),
                        ),
                    );
                let horizontal = window.viewport_size().width >= px(900. * scale);
                let tasks = if horizontal {
                    div()
                        .id("welcome-task-layout")
                        .h_flex()
                        .gap_4()
                        .w_full()
                        .child(convert.flex_1())
                        .child(compare.flex_1())
                } else {
                    div()
                        .id("welcome-task-layout")
                        .v_flex()
                        .gap_4()
                        .w_full()
                        .child(convert)
                        .child(compare)
                };
                return root.child(
                    div().id("convert-empty-workspace").v_flex().w_full().items_center()
                        .pt(px((window.viewport_size().height.as_f32() * 0.16).min(108. * scale)))
                        .child(
                            div().id("welcome-tasks").v_flex().w_full().max_w(px(980. * scale)).gap_4()
                                .child(tasks)
                                .child(
                                    div().id("welcome-supported-formats").h_flex().flex_wrap()
                                        .justify_center().items_center().gap_2()
                                        .child(Tag::secondary().child(Label::new("PGN").id("welcome-pgn")))
                                        .child(Tag::secondary().child(Label::new("PlyByte").id("welcome-plybyte")))
                                        .child(Tag::secondary().child(Label::new("ChessBase").id("welcome-cbh")))
                                        .child(Tag::secondary().child(Label::new("SCID").id("welcome-scid")))
                                )
                                .child(
                                    div().id("welcome-privacy").v_flex().items_center().gap_1()
                                        .child(Label::new("Files stay on your device.").id("empty-local-privacy"))
                                        .child(Label::new("Outputs are verified without replacing existing files.").id("empty-verification"))
                                ),
                        ),
                ).into_any_element();
            }
            let mut welcome = Empty::new()
                .flex_none()
                .items_start()
                .justify_start()
                .text_left()
                .w_full()
                .max_w(px(620. * scale))
                .rounded_lg()
                .bg(cx.theme().muted)
                .p_5()
                .gap_4()
                .child(
                    div()
                        .h_flex()
                        .items_start()
                        .gap_3()
                        .child(
                            div()
                                .size(px(52. * scale))
                                .rounded_lg()
                                .bg(cx.theme().muted)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(IconName::FolderOpen).size(px(28. * scale))),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .v_flex()
                                .gap_1()
                                .child(
                                    Label::new("Convert chess databases")
                                        .id("convert-empty-title")
                                        .text_2xl()
                                        .line_height(rems(1.8))
                                        .font_semibold(),
                                )
                                .child(
                                    Label::new("Choose a database to convert.")
                                        .id("convert-empty-subtitle"),
                                ),
                        ),
                );
            if has_source {
                welcome = welcome
                    .child(
                        Label::new(source_label)
                            .id("convert-empty-source-name")
                            .font_semibold(),
                    )
                    .child(
                        LiveRegion::new(
                            "conversion-status",
                            if self.status.starts_with("Inspection failed:") {
                                "Inspection failed: this file could not be opened. Choose another source.".to_owned()
                            } else {
                                self.status.clone()
                            },
                        ).font_semibold(),
                    );
                if self.status.starts_with("Inspection failed:") {
                    welcome = welcome.child(
                        reveal.wrap(
                            Button::new("inspection-error-details")
                                .label(if self.show_details {
                                    "Hide technical details"
                                } else {
                                    "Show technical details"
                                })
                                .h(control_height)
                                .aria_expanded(self.show_details)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_details = !this.show_details;
                                    cx.notify();
                                })),
                        ),
                    );
                    if self.show_details {
                        welcome = welcome
                            .child(Label::new(self.status.clone()).id("inspection-error-reason"));
                    }
                }
            }
            if busy {
                welcome = welcome
                    .child(
                        self.operation_bar("inspection-progress", "Inspecting database")
                            .with_size(gpui_kit::component::Size::Size(px(6. * scale))),
                    )
                    .child(
                        reveal.wrap(
                            Button::new("cancel")
                                .label(if self.operation_progress.cancelling() {
                                    "Cancelling…"
                                } else {
                                    "Cancel operation"
                                })
                                .disabled(self.operation_progress.cancelling())
                                .h(control_height)
                                .track_focus(&self.operation_focus)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_cancel(cx);
                                })),
                        ),
                    );
            } else {
                welcome = welcome.child(reveal.wrap(source_button.primary().h(px(48. * scale))));
            }
            let formats = div()
                .id("empty-format-scope")
                .v_flex()
                .gap_2()
                .w_full()
                .border_t_1()
                .border_color(cx.theme().border)
                .pt_3()
                .child(Label::new("Supported formats").font_semibold())
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Tag::secondary()
                                .text_base()
                                .child(Label::new("PGN").id("empty-pgn")),
                        )
                        .child(
                            Tag::secondary()
                                .text_base()
                                .child(Label::new("PlyByte").id("empty-plybyte")),
                        )
                        .child(
                            Tag::secondary()
                                .text_base()
                                .child(Label::new("ChessBase").id("empty-cbh")),
                        )
                        .child(
                            Tag::secondary()
                                .text_base()
                                .child(Label::new("SCID").id("empty-scid")),
                        ),
                )
                .child(Label::new("Files stay on your device.").id("empty-local-privacy"))
                .child(
                    Label::new("Outputs are verified without replacing existing files.")
                        .id("empty-verification"),
                );
            return root
                .child(
                    div()
                        .id("convert-empty-workspace")
                        .v_flex()
                        .w_full()
                        .items_center()
                        .pt(px(
                            (window.viewport_size().height.as_f32() * 0.10).min(64. * scale)
                        ))
                        .gap_3()
                        .child(welcome.child(formats)),
                )
                .into_any_element();
        };
        let wide = window.viewport_size().width >= px(1080. * scale);
        let content_width = (window.viewport_size().width.as_f32() / scale - 44.).max(0.);
        let base_table_width = (if wide {
            content_width * 0.62
        } else {
            content_width
        } - 32.)
            .max(0.)
            .round() as u32;
        if self.table.read(cx).delegate().2 != base_table_width {
            self.table.update(cx, |table, cx| {
                table.delegate_mut().2 = base_table_width;
                table.refresh(cx);
            });
        }
        let source_format_name = match info.driver.format {
            core::Format::Pgn => "PGN",
            core::Format::PlyByte => "PlyByte",
            core::Format::ChessBase => "ChessBase CBH",
            core::Format::ChessBase2 => "ChessBase 2CBH",
            core::Format::ChessBaseArchive => "ChessBase archive (CBV)",
            core::Format::Scid3 => "SCID3",
            core::Format::Scid4 => "SCID4",
            core::Format::Scid5 => "SCID5",
        };
        let source_info = match info.record_count {
            Some(count) => format!("{source_format_name} · {}", presentation::records(count)),
            None => format!("{source_format_name} · total not counted"),
        };
        // A real in-progress state, not an inactive destination form.
        // Keep the current source, worker phase and cancellation prominent;
        // no guessed percentages (total source count may be unknown).
        if busy {
            return root
                .child(
                    div()
                        .id("convert-active-workspace")
                        .v_flex()
                        .w_full()
                        .items_center()
                        .pt(px(
                            (window.viewport_size().height.as_f32() * 0.12).min(84. * scale)
                        ))
                        .child(
                            div()
                                .id("convert-active-card")
                                .v_flex()
                                .w_full()
                                .max_w(px(780. * scale))
                                .gap_4()
                                .p_5()
                                .rounded_lg()
                                .border_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().muted)
                                .child(
                                    Label::new("Working on database")
                                        .id("active-operation-heading")
                                        .text_2xl()
                                        .line_height(rems(1.8))
                                        .font_semibold(),
                                )
                                .child(
                                    Label::new(source_label)
                                        .id("active-source-name")
                                        .text_xl()
                                        .font_semibold(),
                                )
                                .child(Label::new(source_info).id("active-source-format"))
                                .child(
                                    self.operation_bar(
                                        "conversion-progress",
                                        "Current phase progress",
                                    )
                                    .with_size(gpui_kit::component::Size::Size(px(14. * scale))),
                                )
                                .child(
                                    LiveRegion::new("conversion-status", self.status.clone())
                                        .font_semibold()
                                        .text_lg(),
                                )
                                .child(
                                    reveal.wrap(
                                        Button::new("cancel")
                                            .label(if self.operation_progress.cancelling() {
                                                "Cancelling…"
                                            } else {
                                                "Cancel operation"
                                            })
                                            .disabled(self.operation_progress.cancelling())
                                            .large()
                                            .h(px(52. * scale))
                                            .w_full()
                                            .track_focus(&self.operation_focus)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.request_cancel(cx);
                                            })),
                                    ),
                                ),
                        ),
                )
                .into_any_element();
        }
        let can_loss = self.inspection.as_ref().is_some_and(|i| {
            i.driver.format.native_source()
                || (i.driver.format == core::Format::PlyByte
                    && matches!(self.target, core::Format::Pgn | core::Format::Scid4))
        });
        let native_source = self
            .inspection
            .as_ref()
            .is_some_and(|i| i.driver.format.native_source());
        let mut technical = div()
            .v_flex()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(cx.theme().muted)
            .child(Label::new("Fidelity and format capabilities").font_semibold())
            .child(Label::new(format!(
                "Source: {} {}",
                info.driver.id, info.driver.version
            )))
            .child(Label::new(
                self.source
                    .as_ref()
                    .map_or(String::new(), |p| p.display().to_string()),
            ))
            .child(Label::new(format!(
                "Output driver: {} {}",
                self.target.driver().id,
                self.target.driver().version
            )))
            .child(Label::new(
                self.destination
                    .as_ref()
                    .map_or(String::new(), |p| p.display().to_string()),
            ));
        for (index, message) in info.driver.limitations.iter().enumerate() {
            technical = technical.child(Label::new(message.clone()).id(("source-detail", index)));
        }
        for (index, message) in self.target.driver().limitations.iter().enumerate() {
            technical = technical
                .child(Label::new(format!("Output: {message}")).id(("destination-detail", index)));
        }
        // A benchmark remains the current operation even if cancelled,
        // failed to start, or reports zero admitted lanes.
        let query_open = self.query_benchmark_report.is_some() && !self.query_result_dismissed;
        let query_closed = self.query_benchmark_report.is_some() && self.query_result_dismissed;
        let newer_benchmark = self.latest_benchmark && !query_closed;
        let has_result = self.receipt.is_some()
            || self.brett_receipt.is_some()
            || self.benchmark_report.is_some()
            || query_open
            || newer_benchmark;
        let mut details = div().v_flex().gap_2();
        let mut has_prior_notices = false;
        if let Some(r) = &self.receipt {
            if let Some(e) = &r.external_execution {
                technical = technical.child(Label::new(format!(
                    "Driver: {} · SHA-256 {}",
                    e.driver, e.executable_sha256
                )));
            }
            for (index, message) in r.errors.iter().enumerate() {
                // The outcome tag already says Cancelled; retain every other
                // diagnostic, including cleanup errors and staging residue.
                if r.outcome == core::Outcome::Cancelled
                    && message.eq_ignore_ascii_case("Cancelled")
                {
                    continue;
                }
                has_prior_notices = true;
                details = details.child(Label::new(message.clone()).id(("receipt-error", index)));
            }
            for (index, warning) in r.warnings.iter().enumerate() {
                // Static plan notes are available in technical details. Any
                // runtime warning (e.g. publication durability or residue)
                // remains visible, even when the detail panel is closed.
                if r.plan.warnings.contains(warning) {
                    technical =
                        technical.child(Label::new(warning.clone()).id(("plan-note", index)));
                } else {
                    has_prior_notices = true;
                    details =
                        details.child(Label::new(warning.clone()).id(("receipt-warning", index)));
                }
            }
            for (index, example) in r.losses.examples.iter().enumerate() {
                technical = technical.child(Label::new(example.clone()).id(("loss-detail", index)));
            }
            if let Some(residue) = &r.staging_residue {
                has_prior_notices = true;
                details = details.child(Label::new(format!(
                    "Staging residue: {}",
                    residue.display()
                )));
            }
        }
        if let Some(r) = &self.brett_receipt {
            let mut brett_summary = div().id("brett-summary").v_flex().gap_1().child(
                Label::new(format!(
                    "Brett writer {:?} · {:.3} s",
                    r.outcome,
                    r.elapsed_ms as f64 / 1000.
                ))
                .font_semibold(),
            );
            brett_summary = brett_summary.child(
                Label::new(format!(
                    "Output: {}",
                    r.plan.destination.file_name().map_or_else(
                        || r.plan.destination.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    )
                ))
                .id("brett-result-output"),
            );
            technical = technical.child(
                Label::new(format!("Brett output: {}", r.plan.destination.display(),))
                    .id("brett-output-path"),
            );
            if let Some(v) = &r.verification {
                brett_summary = brett_summary.child(Label::new(format!(
                    "{} verified games · {} members · {} bytes · {} permitted source losses",
                    v.logical.destination_records,
                    v.family_members.len(),
                    v.family_bytes,
                    v.logical.permitted_losses.fields
                )));
                if v.target_normalizations.fields != 0
                    || v.target_coverage.metadata_incomplete_records != 0
                    || v.target_coverage.relocated_text != 0
                    || v.target_coverage.symbol_roles_omitted != 0
                {
                    brett_summary = brett_summary.child(
                        Label::new(
                            "Target-native metadata differs; exact coverage in technical details.",
                        )
                        .id("brett-coverage-note"),
                    );
                }
                technical = technical.child(Label::new(format!("Target-native normalization: {} fields · limited metadata: {} records · relocated text: {} · omitted symbol roles: {}",
                    v.target_normalizations.fields,v.target_coverage.metadata_incomplete_records,v.target_coverage.relocated_text,v.target_coverage.symbol_roles_omitted)));
            }
            if newer_benchmark {
                technical = technical.child(brett_summary);
            } else {
                details = details.child(brett_summary);
            }
            for (i, message) in r.errors.iter().chain(&r.warnings).enumerate() {
                has_prior_notices = true;
                details =
                    details.child(Label::new(message.clone()).id(("brett-receipt-message", i)));
            }
            if let Some(residue) = &r.staging_residue {
                has_prior_notices = true;
                details = details.child(Label::new(format!(
                    "Staging residue: {}",
                    residue.display()
                )));
            }
            if let Some(hash) = &r.executable_sha256 {
                technical = technical.child(Label::new(format!("Brett helper SHA-256 {hash}")));
            }
        }
        let prior_notices = if newer_benchmark && has_prior_notices {
            Some(std::mem::replace(&mut details, div().v_flex().gap_2()))
        } else {
            None
        };
        if let Some(r) = &self.benchmark_report {
            details = details.child(Label::new(r.operation.clone()).font_semibold());
            details = details.child(Label::new(format!(
                "{} · {:.2} MiB {}",
                presentation::records(r.reference_records),
                r.selected_file_bytes as f64 / 1048576.,
                if r.reference_executable_sha256.is_some() {
                    "source family"
                } else {
                    "selected file"
                }
            )));
            if let Some(rss) = r.peak_process_rss_kib {
                details = details.child(Label::new(format!(
                    "Process peak: {:.1} MiB (not per-driver)",
                    rss as f64 / 1024.
                )));
            }
            if r.reference_coverage.requires_projection_consent() {
                details=details.child(Label::new(format!("Source scope: {} slots · {} deleted · {} nonplayable · {} omitted annotations · {} metadata-limited records",
                r.reference_coverage.slots,r.reference_coverage.deleted,r.reference_coverage.nonplayable,r.reference_coverage.omitted_annotation_items,r.reference_coverage.metadata_incomplete_records)));
            }
            if let Some(loss) = &r.permitted_projection_losses
                && loss.fields != 0
            {
                details = details.child(Label::new(format!(
                    "Representable PGN projection · {} native fields omitted across {} records",
                    loss.fields, loss.records
                )));
            }
            for (index, lane) in r.lanes.iter().enumerate() {
                let admitted = matches!(
                    lane.status,
                    core::BenchmarkStatus::Valid | core::BenchmarkStatus::Scoped
                );
                let mut measurement = match (lane.median_seconds, lane.records_per_second) {
                    (Some(s), Some(rate))
                        if admitted
                            && s.is_finite()
                            && s >= 0.
                            && rate.is_finite()
                            && rate >= 0. =>
                    {
                        format!("{s:.3} s · {rate:.0} records/s")
                    }
                    _ => "Not ranked".into(),
                };
                if admitted && let Some(bytes) = lane.trials.first().and_then(|t| t.output_bytes) {
                    measurement.push_str(&format!(" · {:.2} MiB output", bytes as f64 / 1048576.));
                }
                let status = match lane.status {
                    core::BenchmarkStatus::Valid => "Verified",
                    core::BenchmarkStatus::Scoped => "Verified projection",
                    core::BenchmarkStatus::Invalid => "Not equivalent / failed",
                    core::BenchmarkStatus::Unavailable => "Unavailable",
                };
                let mut lane_card = div()
                    // Label's default id is its call site. Repeated sibling
                    // lanes require stable distinct accessibility identities,
                    // even when their status or measurement text is identical.
                    .id(("benchmark-lane-card", index))
                    .v_flex()
                    .gap_1()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        Label::new(lane.driver.clone())
                            .font_semibold()
                            .id(("benchmark-lane", index)),
                    )
                    .child(
                        Label::new(format!("{status} · {measurement}"))
                            .id(("benchmark-lane-measurement", index)),
                    );
                if let Some(reason) = &lane.reason {
                    lane_card =
                        lane_card.child(Label::new(reason.clone()).id(("lane-reason", index)));
                }
                details = details.child(lane_card);
            }
        }
        if query_open && let Some(r) = &self.query_benchmark_report {
            details = details.child(Label::new(format!(
                "Preparation: {} · streamed oracle {:.2} s",
                r.preparation_seconds
                    .map(|s| format!("{s:.2} s"))
                    .unwrap_or_else(|| "unavailable".into()),
                r.oracle_seconds
            )));
            if let Some(name) = &r.config.player {
                details = details.child(Label::new(format!(
                    "Player: {name}; year ≥ {}; position after 1.e4",
                    r.config.since_year
                )));
            }
            let mut queries = div()
                .id("query-benchmark-rows")
                .v_flex()
                .border_1()
                .border_color(cx.theme().border)
                .rounded_md();
            for (i, c) in r.cases.iter().enumerate() {
                // Keep individual badges consistent with the summary even
                // if a malformed report omits required full membership.
                let display_status =
                    if c.status == core::BenchmarkStatus::Valid && !c.full_membership_verified {
                        core::BenchmarkStatus::Invalid
                    } else {
                        c.status
                    };
                let status = match display_status {
                    core::BenchmarkStatus::Valid => "Verified",
                    core::BenchmarkStatus::Scoped if c.full_membership_verified => {
                        "Verified projection"
                    }
                    core::BenchmarkStatus::Scoped => "Scoped",
                    core::BenchmarkStatus::Invalid => "Invalid",
                    core::BenchmarkStatus::Unavailable => "Unavailable",
                };
                let tone = benchmark_tone(display_status);
                let mut row = div()
                    .id(("query-benchmark-row", i))
                    .v_flex()
                    .gap_1()
                    .p_2()
                    .when(i > 0, |row| {
                        row.border_t_1().border_color(cx.theme().border)
                    })
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .flex_wrap()
                            .justify_between()
                            .items_center()
                            .child(
                                Label::new(c.operation.clone())
                                    .id(("query-benchmark-case", i))
                                    .font_semibold()
                                    .min_w_0()
                                    .whitespace_normal(),
                            )
                            .child(semantic_badge(
                                tone,
                                self.dark,
                                false,
                                Label::new(status).id(("query-benchmark-status", i)),
                            )),
                    );
                let count = c
                    .observed_count
                    .map_or_else(|| "—".into(), |n| n.to_string());
                let measured_time = |duration: Option<f64>| {
                    duration
                        .filter(|s| {
                            c.full_membership_verified
                                && matches!(
                                    c.status,
                                    core::BenchmarkStatus::Valid | core::BenchmarkStatus::Scoped
                                )
                                && s.is_finite()
                                && *s >= 0.
                        })
                        .map_or_else(
                            || "—".into(),
                            |s| {
                                if s < 0.01 {
                                    format!("{:.3} ms", s * 1000.)
                                } else {
                                    format!("{:.1} ms", s * 1000.)
                                }
                            },
                        )
                };
                let count_time = measured_time(c.median_count_or_statistics_seconds);
                let page_time = measured_time(c.median_first_page_seconds);
                row = row.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_3()
                        .child(
                            Label::new(format!("Games: {count}")).id(("query-benchmark-count", i)),
                        )
                        .child(
                            Label::new(format!("Count / stats: {count_time}"))
                                .id(("query-benchmark-count-time", i)),
                        )
                        .child(
                            Label::new(format!("First page: {page_time}"))
                                .id(("query-benchmark-page-time", i)),
                        ),
                );
                if let Some(reason) = &c.reason {
                    row = row.child(Label::new(reason.clone()).id(("query-benchmark-reason", i)));
                }
                queries = queries.child(row);
            }
            details = details.child(queries);
        }
        let mut query_save_action = None;
        if !busy && (self.benchmark_report.is_some() || query_open) {
            let query = query_open;
            let save_button = Button::new("benchmark-receipt");
            let save_button = if query {
                save_button.primary()
            } else {
                save_button
            };
            let save_action = reveal.wrap(
                save_button
                    .label(if query {
                        "Save receipt"
                    } else {
                        "Save benchmark receipt…"
                    })
                    .accessibility_label(if query {
                        "Save query benchmark receipt…"
                    } else {
                        "Save benchmark receipt…"
                    })
                    .icon(IconName::FileText)
                    .h(control_height)
                    .track_focus(&self.benchmark_receipt_focus)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let path = rfd::FileDialog::new()
                            .set_title("PlyBridge — Save benchmark receipt")
                            .set_parent(window)
                            .add_filter("JSON receipt", &["json"])
                            .set_file_name(if query {
                                "query-benchmark.json"
                            } else {
                                "benchmark.json"
                            })
                            .save_file();
                        this.benchmark_receipt_focus.focus(window, cx);
                        if let Some(path) = path {
                            let saved = if query {
                                this.query_benchmark_report
                                    .as_ref()
                                    .map(|r| core::export_query_benchmark_receipt(&path, r))
                            } else {
                                this.benchmark_report
                                    .as_ref()
                                    .map(|r| core::export_benchmark_receipt(&path, r))
                            };
                            if let Some(saved) = saved {
                                this.action_feedback = Some(match saved {
                                    Ok(()) => "Benchmark receipt saved.".into(),
                                    Err(e) => format!("Receipt export failed: {e}"),
                                });
                                cx.notify();
                            }
                        }
                    })),
            );
            if query {
                query_save_action = Some(save_action);
            } else {
                details = details.child(save_action);
            }
        }
        if let Some(message) = &self.action_feedback {
            details = details.child(
                LiveRegion::new("workspace-action-feedback", message.clone()).font_semibold(),
            );
        }
        if let Some(notices) = prior_notices {
            details = details.child(
                div()
                    .id("prior-operation-notices")
                    .v_flex()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_3()
                    .child(
                        Label::new("Earlier output notices")
                            .id("prior-operation-notices-heading")
                            .font_semibold(),
                    )
                    .child(notices),
            );
        }
        if let Some(r) = &self.receipt {
            let previous = div().v_flex().gap_1().child(Label::new(format!(
                "{}: {:.3} s · {}",
                match (r.outcome, r.verification.as_ref().is_some_and(|v| v.equal)) {
                    (core::Outcome::Completed, true) => "Verified conversion",
                    (_, true) => "Staged output verified; publication not completed",
                    _ => "Conversion not verified",
                },
                r.elapsed_ms as f64 / 1000.,
                presentation::records(r.written_records)
            )));
            let previous = previous.child(Label::new(format!(
                "Source slots: {} · deleted: {} · nonplayable: {} · metadata coverage limited: {}",
                r.source_coverage.slots,
                r.source_coverage.deleted,
                r.source_coverage.nonplayable,
                r.source_coverage.metadata_incomplete_records
            )));
            if newer_benchmark {
                let mut previous_card = div()
                    .id("previous-conversion")
                    .v_flex()
                    .gap_1()
                    .child(Label::new("Previous conversion").font_semibold());
                if let Some(loss) = presentation::loss_summary(
                    r.outcome == core::Outcome::Cancelled,
                    r.losses.fields,
                    r.losses.records,
                ) {
                    previous_card = previous_card.child(Label::new(loss));
                }
                technical = technical.child(previous_card.child(previous));
            } else {
                technical = technical.child(
                    div()
                        .id("conversion-verification-detail")
                        .v_flex()
                        .gap_1()
                        .child(Label::new("Verification details").font_semibold())
                        .child(previous),
                );
                if r.source_coverage.deleted != 0
                    || r.source_coverage.nonplayable != 0
                    || r.source_coverage.metadata_incomplete_records != 0
                {
                    details = details.child(
                        Label::new(format!(
                            "Source coverage: {} deleted · {} nonplayable · {} metadata-limited",
                            r.source_coverage.deleted,
                            r.source_coverage.nonplayable,
                            r.source_coverage.metadata_incomplete_records
                        ))
                        .id("material-coverage-summary"),
                    );
                }
                details = details.child(
                    Label::new(format!(
                        "{} processed · {:.3} s",
                        presentation::records(r.written_records),
                        r.elapsed_ms as f64 / 1000.
                    ))
                    .id("conversion-measured-summary")
                    .text_lg(),
                );
            }
        }
        let primary_action = div().v_flex().gap_2().child(
            reveal.wrap(
                Button::new("convert")
                    .label("Start conversion")
                    .large()
                    .h(px(52. * scale))
                    .w_full()
                    .track_focus(&self.operation_focus)
                    .primary()
                    // Preserve exact preflight including completed output collision.
                    .disabled(self.preflight().is_err())
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            ),
        );
        let mut actions = div().h_flex().flex_wrap().items_center().gap_2();
        if !busy {
            actions = actions.child(
                reveal.wrap(
                    Button::new("benchmark")
                        .label("Benchmark read")
                        .h(control_height)
                        .disabled(self.inspection.is_none())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_benchmark(None, window, cx)
                        })),
                ),
            );
        }
        if !busy {
            actions = actions.child(
                reveal.wrap(
                    Button::new("query-benchmark")
                        .label("Benchmark queries")
                        .h(control_height)
                        .disabled(self.inspection.is_none())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_query_benchmark(window, cx)
                        })),
                ),
            );
        }
        if !busy
            && self.inspection.as_ref().is_some_and(|i| {
                matches!(
                    i.driver.format,
                    core::Format::Pgn
                        | core::Format::ChessBase
                        | core::Format::ChessBase2
                        | core::Format::Scid3
                        | core::Format::Scid4
                )
            })
        {
            actions = actions.child(
                reveal.wrap(
                    Button::new("more-drivers")
                        .label(if self.show_drivers {
                            "Hide more drivers"
                        } else {
                            "More drivers…"
                        })
                        .h(control_height)
                        .aria_expanded(self.show_drivers)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_drivers = !this.show_drivers;
                            cx.notify();
                        })),
                ),
            );
        }
        if !busy
            && self.show_drivers
            && let Some(info) = &self.inspection
        {
            if info.driver.format == core::Format::Pgn && core::Format::Scid4.writable() {
                actions = actions.child(
                    reveal.wrap(
                        Button::new("compare-scid-writes")
                            .label("Compare SCID writers…")
                            .h(control_height)
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_title("Select trusted installed Scid tkscid")
                                    .pick_file()
                                {
                                    this.start_benchmark_selected(None, Some(path), window, cx);
                                }
                            })),
                    ),
                );
            }
            let choice = match info.driver.format {
                core::Format::Pgn => {
                    Some((core::ReferenceBackend::PgnExtract, "Compare PGN export…"))
                }
                core::Format::Scid3 | core::Format::Scid4 => {
                    Some((core::ReferenceBackend::OfficialScid, "Compare SCID export…"))
                }
                core::Format::ChessBase | core::Format::ChessBase2 => Some((
                    core::ReferenceBackend::OsChessCbTool,
                    "Compare ChessBase export…",
                )),
                _ => None,
            };
            if let Some((backend, label)) = choice {
                actions = actions.child(
                    reveal.wrap(
                        Button::new("compare-external")
                            .label(label)
                            .h(control_height)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_title(format!(
                                        "Select trusted installed {}",
                                        backend.label()
                                    ))
                                    .pick_file()
                                {
                                    this.start_benchmark(Some((backend, path)), window, cx);
                                }
                            })),
                    ),
                );
            }
        }
        if !busy
            && self.show_drivers
            && self
                .inspection
                .as_ref()
                .is_some_and(|i| core::ReferenceBackend::Brett.supports(i.driver.format))
        {
            actions = actions.child(
                reveal.wrap(
                    Button::new("compare-brett")
                        .label("Compare Brett export…")
                        .h(control_height)
                        .on_click(cx.listener(|this, _, window, cx| {
                            // A standalone helper distributed beside this binary is part
                            // of the trusted installation; otherwise let the operator
                            // explicitly choose its independent executable.
                            let packaged = std::env::current_exe()
                                .ok()
                                .and_then(|p| {
                                    p.parent().map(|d| {
                                        d.join(if cfg!(windows) {
                                            "brett-format-driver.exe"
                                        } else {
                                            "brett-format-driver"
                                        })
                                    })
                                })
                                .filter(|p| p.is_file());
                            let path = packaged.or_else(|| {
                                rfd::FileDialog::new()
                                    .set_title("Select trusted MIT Brett helper")
                                    .set_parent(window)
                                    .pick_file()
                            });
                            if let Some(path) = path {
                                this.start_benchmark(
                                    Some((core::ReferenceBackend::Brett, path)),
                                    window,
                                    cx,
                                );
                            }
                        })),
                ),
            );
        }
        if !busy
            && self.show_drivers
            && self
                .inspection
                .as_ref()
                .is_some_and(|i| i.driver.format == core::Format::Pgn)
        {
            for (id, format, label) in [
                (
                    "brett-cbh",
                    core::Format::ChessBase,
                    "Brett: write fresh CBH…",
                ),
                (
                    "brett-2cbh",
                    core::Format::ChessBase2,
                    "Brett: write 2CBH (no annotations)…",
                ),
                ("brett-si4", core::Format::Scid4, "Brett: write fresh SI4…"),
            ] {
                actions = actions.child(
                    reveal.wrap(Button::new(id).label(label).h(control_height).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.start_brett_write(format, window, cx)
                        }),
                    )),
                );
            }
        }
        let mut receipt_actions = div().h_flex().flex_wrap().items_center().gap_2();
        if self.brett_receipt.is_some() && !busy {
            receipt_actions = receipt_actions.child(
                reveal.wrap(
                    Button::new("brett-receipt")
                        .label(if newer_benchmark {
                            "Export earlier Brett receipt"
                        } else {
                            "Export Brett receipt"
                        })
                        .h(control_height)
                        .track_focus(&self.brett_receipt_focus)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let path = rfd::FileDialog::new()
                                .set_title("Export Brett writer receipt")
                                .set_parent(window)
                                .set_file_name("brett-write-receipt.json")
                                .save_file();
                            this.brett_receipt_focus.focus(window, cx);
                            if let Some(path) = path
                                && let Some(receipt) = &this.brett_receipt
                            {
                                let message = match core::export_brett_receipt(&path, receipt) {
                                    Ok(())
                                        if this.latest_benchmark
                                            && !this.query_result_dismissed =>
                                    {
                                        "Earlier Brett receipt exported.".into()
                                    }
                                    Ok(()) => "Brett receipt exported.".into(),
                                    Err(e)
                                        if this.latest_benchmark
                                            && !this.query_result_dismissed =>
                                    {
                                        format!("Earlier Brett receipt export failed: {e}")
                                    }
                                    Err(e) => format!("Receipt export failed: {e}"),
                                };
                                this.action_feedback = Some(message);
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        if self.receipt.is_some() && !busy {
            receipt_actions = receipt_actions.child(
                reveal.wrap(
                    Button::new("receipt")
                        .label(if newer_benchmark {
                            "Export earlier conversion receipt"
                        } else {
                            "Export receipt"
                        })
                        .h(control_height)
                        .track_focus(&self.receipt_focus)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let path = rfd::FileDialog::new()
                                .set_title("PlyBridge — Export receipt")
                                .set_parent(window)
                                .set_file_name("conversion-receipt.json")
                                .save_file();
                            this.receipt_focus.focus(window, cx);
                            if let Some(path) = path
                                && let Some(receipt) = &this.receipt
                            {
                                let message = match core::export_receipt(&path, receipt) {
                                    Ok(())
                                        if this.latest_benchmark
                                            && !this.query_result_dismissed =>
                                    {
                                        "Earlier conversion receipt exported.".into()
                                    }
                                    Ok(()) => "Receipt exported.".into(),
                                    Err(e)
                                        if this.latest_benchmark
                                            && !this.query_result_dismissed =>
                                    {
                                        format!("Earlier conversion receipt export failed: {e}")
                                    }
                                    Err(e) => format!("Receipt export failed: {e}"),
                                };
                                this.action_feedback = Some(message);
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        let border = cx.theme().border;
        let technical_button = reveal.wrap(
            Button::new("technical-details")
                .label(if self.show_details {
                    "Hide technical details"
                } else {
                    "Show technical details"
                })
                .h(control_height)
                .aria_expanded(self.show_details)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_details = !this.show_details;
                    cx.notify();
                })),
        );
        if query_open {
            let mut header = div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    Label::new("Query benchmark")
                        .id("query-result-heading")
                        .text_xl()
                        .line_height(rems(1.6))
                        .font_semibold()
                        .min_w_0()
                        .whitespace_normal(),
                );
            if let Some(save_action) = query_save_action {
                header = header.child(save_action);
            }
            let mut body = div()
                .id("query-result-workspace")
                .v_flex()
                .gap_3()
                .w_full()
                .min_w_0()
                .child(
                    div().h_flex().items_center().child(
                        reveal.wrap(
                            Button::new("query-result-back")
                                .label("Back")
                                .accessibility_label("Back to conversion")
                                .icon(IconName::ChevronLeft)
                                .h(control_height)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.query_result_dismissed = true;
                                    this.query_saved_feedback = this.action_feedback.take();
                                    if let Some(previous_status) = &this.query_previous_status {
                                        this.status = previous_status.clone();
                                    }
                                    this.focus_reveal.scroll.set_offset(point(px(0.), px(0.)));
                                    this.query_return_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        ),
                    ),
                )
                .child(header)
                .child(
                    Label::new(format!("{source_label} · {source_info}"))
                        .id("query-result-source")
                        .min_w_0()
                        .whitespace_normal(),
                )
                .child(
                    LiveRegion::new(
                        "conversion-status",
                        self.benchmark_status
                            .as_ref()
                            .unwrap_or(&self.status)
                            .clone(),
                    )
                    .font_semibold()
                    .min_w_0()
                    .whitespace_normal(),
                );
            for (index, warning) in info.warnings.iter().enumerate() {
                body = body.child(Label::new(warning.clone()).id(("query-source-warning", index)));
            }
            body = body.child(details);
            if self.receipt.is_some() || self.brett_receipt.is_some() {
                body = body.child(
                    div()
                        .id("query-earlier-outputs")
                        .v_flex()
                        .gap_2()
                        .border_t_1()
                        .border_color(border)
                        .pt_3()
                        .child(Label::new("Earlier outputs").font_semibold())
                        .child(receipt_actions),
                );
            }
            body = body.child(technical_button);
            if self.show_details {
                body = body.child(technical);
            }
            return root.child(body).into_any_element();
        }
        if query_closed {
            actions = actions.child(
                reveal.wrap(
                    Button::new("query-result-return")
                        .label("View query results")
                        .h(control_height)
                        .track_focus(&self.query_return_focus)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.query_result_dismissed = false;
                            this.query_previous_status = Some(this.status.clone());
                            this.action_feedback = this.query_saved_feedback.take();
                            this.focus_reveal.scroll.set_offset(point(px(0.), px(0.)));
                            this.benchmark_receipt_focus.focus(window, cx);
                            cx.notify();
                        })),
                ),
            );
        }
        // Source identity is the main document header, not another form card.
        let mut source_card = div()
            .id("source-document")
            .v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(IconName::FolderOpen).size(px(25. * scale)))
                            .child(
                                Label::new(source_label)
                                    .id("source-document-name")
                                    .text_xl()
                                    .line_height(rems(1.6))
                                    .font_semibold()
                                    .min_w_0(),
                            ),
                    )
                    .child(reveal.wrap(source_button)),
            )
            .child(
                div().h_flex().flex_wrap().items_center().gap_2().child(
                    Tag::secondary()
                        .text_base()
                        .child(Label::new(source_info).id("source-document-format")),
                ),
            );
        if let Some(folder) = self
            .source
            .as_ref()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
        {
            source_card = source_card.child(
                Label::new(format!("Folder: {}", folder.to_string_lossy()))
                    .id("source-document-folder")
                    .text_sm()
                    .min_w_0(),
            );
        }
        for (index, warning) in info.warnings.iter().enumerate() {
            source_card = source_card.child(
                div()
                    .id(("source-warning-row", index))
                    .h_flex()
                    .items_start()
                    .gap_2()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .p_2()
                    .child(Icon::new(IconName::TriangleAlert).size(px(20. * scale)))
                    .child(
                        Label::new(warning.clone())
                            .id(("source-warning", index))
                            .min_w_0(),
                    ),
            );
        }
        let source_format = info.driver.format;
        let mut formats = div().h_flex().flex_wrap().gap_2();
        for (format, label, id) in [
            (core::Format::Pgn, "PGN", "output-pgn"),
            (core::Format::PlyByte, "PlyByte", "output-pbyte"),
            (core::Format::Scid4, "SCID folder", "output-scid4"),
        ] {
            if format == source_format || !format.writable() {
                continue;
            }
            formats = formats.child(
                reveal.wrap(
                    Button::new(id)
                        .label(label)
                        .h(control_height)
                        .when(self.target == format, |b| {
                            b.primary().outline().icon(IconName::Check)
                        })
                        .selected(self.target == format)
                        .toggled(self.target == format)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.target != format {
                                this.target = format;
                                this.destination = None;
                                this.completed_route = None;
                                this.policy = core::Policy::Strict;
                                this.cbtool = None;
                                // The previous receipt/verification belongs to the old route.
                                this.receipt = None;
                                this.action_feedback = None;
                                this.status = "Output format changed.".into();
                                cx.notify();
                            }
                        })),
                ),
            );
        }
        let mut destination_card = div()
            .id("destination-inspector")
            .v_flex()
            .gap_3()
            .child(
                Label::new("Destination")
                    .id("destination-heading")
                    .text_xl()
                    .line_height(rems(1.6))
                    .font_semibold(),
            )
            .child(formats)
            .child(
                reveal.wrap(
                    Button::new("destination")
                        .label("Choose destination…")
                        .h(control_height)
                        .track_focus(&self.destination_focus)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let path = if this.target == core::Format::Scid4 {
                                rfd::FileDialog::new()
                                    .set_title("PlyBridge — Choose a new SCID database folder name")
                                    .set_parent(window)
                                    .add_filter("New SCID folder", &["scid4"])
                                    .set_file_name("converted.scid4")
                                    .save_file()
                            } else {
                                let ext = this.target.extension();
                                rfd::FileDialog::new()
                                    .set_title("PlyBridge — Choose destination")
                                    .set_parent(window)
                                    .add_filter(ext, &[ext])
                                    .set_file_name(format!("converted.{ext}"))
                                    .save_file()
                            };
                            this.destination_focus.focus(window, cx);
                            if let Some(path) = path {
                                this.destination = Some(path);
                                this.completed_route = None;
                                this.receipt = None;
                                this.action_feedback = None;
                                this.status = match this.preflight() {
                                    Ok(_) => "Ready to convert.".into(),
                                    Err(e) => format!("Preflight: {e}"),
                                };
                                cx.notify();
                            }
                        })),
                ),
            )
            .child(Label::new(dest_label).font_semibold());
        if let Some(folder) = self
            .destination
            .as_ref()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
        {
            destination_card = destination_card
                .child(Label::new(format!("Folder: {}", folder.to_string_lossy())).min_w_0());
        }
        if matches!(
            source_format,
            core::Format::ChessBase | core::Format::ChessBase2
        ) && self.target == core::Format::Pgn
        {
            destination_card = destination_card
                .child(Label::new(if self.cbtool.is_some() {"Driver: independent CBTool (verified PGN projection)"} else {"Driver: native CBVault"}))
                .child(div().h_flex().flex_wrap().gap_2()
                    .child(reveal.wrap(Button::new("native-conversion-driver").label("Use native CBVault").h(control_height).disabled(busy || self.cbtool.is_none()).on_click(cx.listener(|this,_,_,cx| {
                        this.cbtool = None; this.receipt = None; this.action_feedback = None; this.status = "Native CBVault selected.".into(); cx.notify();
                    }))))
                    .child(reveal.wrap(Button::new("cbtool-conversion-driver").label("Choose installed CBTool…").h(control_height).disabled(busy).on_click(cx.listener(|this,_,window,cx| {
                        if let Some(path) = rfd::FileDialog::new().set_title("Select trusted installed CBTool").set_parent(window).pick_file() {
                            this.cbtool = Some(path);
                            this.receipt = None;
                            this.action_feedback = None;
                            this.status = "Independent CBTool selected. Authorize projection before starting.".into();
                            cx.notify();
                        }
                    })))));
        }
        let fidelity_text = match self.policy {
            core::Policy::Strict => "Fidelity: Strict",
            core::Policy::DropEntityIds => "Fidelity: Allow native entity ID loss",
            core::Policy::NativeProjection => "Fidelity: Native playable projection",
            core::Policy::Scid4PortableProjection => "Fidelity: SCID portable projection",
        };
        destination_card = destination_card.child(semantic_badge(
            if self.policy == core::Policy::Strict {
                BadgeTone::Neutral
            } else {
                BadgeTone::Warning
            },
            self.dark,
            false,
            Label::new(fidelity_text).id("fidelity-status"),
        ));
        if self.policy != core::Policy::Strict {
            let caution = match self.policy {
                core::Policy::DropEntityIds => {
                    "Native entity IDs may be omitted; losses are counted."
                }
                core::Policy::NativeProjection => {
                    "Inactive slots and unsupported metadata may be omitted; losses are counted."
                }
                core::Policy::Scid4PortableProjection => {
                    "Native-only metadata, IDs and excluded slots are counted."
                }
                core::Policy::Strict => unreachable!(),
            };
            destination_card =
                destination_card.child(Label::new(caution).id("fidelity-active-warning"));
        }
        if can_loss {
            destination_card = destination_card.child(
                reveal.wrap(
                    Button::new("policy")
                        .label(if self.policy == core::Policy::Strict {
                            if self.target == core::Format::Scid4 {
                                "Allow SCID format differences"
                            } else if native_source {
                                "Allow playable-game export"
                            } else {
                                "Allow PGN format differences"
                            }
                        } else {
                            "Restore strict policy"
                        })
                        .h(control_height)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.policy = if this.policy == core::Policy::Strict {
                                if this.target == core::Format::Scid4 {
                                    core::Policy::Scid4PortableProjection
                                } else if this
                                    .inspection
                                    .as_ref()
                                    .is_some_and(|i| i.driver.format.native_source())
                                {
                                    core::Policy::NativeProjection
                                } else {
                                    core::Policy::DropEntityIds
                                }
                            } else {
                                core::Policy::Strict
                            };
                            this.receipt = None;
                            this.action_feedback = None;
                            this.status = "Fidelity policy updated.".into();
                            cx.notify();
                        })),
                ),
            );
            if self.policy == core::Policy::Strict {
                let explanation = if self.target == core::Format::Scid4 {
                    "SCID may not retain internal database IDs or native-only metadata. Strict mode refuses loss."
                } else if native_source {
                    "Inactive slots and unsupported native metadata require explicit consent. Any omissions are counted."
                } else {
                    "PGN cannot retain internal database IDs. Strict mode refuses conversion if these are present."
                };
                destination_card = destination_card.child(Label::new(explanation));
            }
        }
        let status = LiveRegion::new("conversion-status", self.status.clone()).font_semibold();
        let mut inspector = div()
            .id("route-inspector")
            .v_flex()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(cx.theme().muted)
            .p_3()
            .child(destination_card)
            .child(div().w_full().h_px().bg(border))
            .child(primary_action);
        if !has_result {
            inspector = inspector.child(status);
        }
        let route_error = if !busy && self.destination.is_some() {
            self.preflight().err()
        } else {
            None
        };
        // A completed route explains only the exact collision with its
        // published destination, never a sidecar or unrelated preflight error.
        let already_published = self.completed_route.as_ref().is_some_and(|destination| {
            route_error.as_ref().is_some_and(|error| {
                error.message == format!("Destination already exists: {}", destination.display())
            })
        });
        if !busy && already_published {
            inspector = inspector.child(
                Label::new("Output created. Choose a new destination to convert again.")
                    .id("published-route-note"),
            );
        }
        if !busy
            && self.destination.is_some()
            && !already_published
            && let Some(error) = route_error
            && (newer_benchmark || !self.status.contains(&error.to_string()))
        {
            inspector = inspector
                .child(Label::new(format!("Cannot start: {error}")).id("route-preflight-error"));
        }
        if !busy {
            inspector = inspector.child(
                div()
                    .id("convert-secondary-actions")
                    .v_flex()
                    .gap_2()
                    .border_t_1()
                    .border_color(border)
                    .pt_3()
                    .child(
                        Label::new("Tools")
                            .id("convert-tools-title")
                            .font_semibold(),
                    )
                    .child(actions)
                    .when(
                        self.receipt.is_some() || self.brett_receipt.is_some(),
                        |this| this.child(receipt_actions),
                    ),
            );
        }
        inspector = inspector.child(technical_button);
        if self.show_details {
            inspector = inspector.child(technical);
        }
        let mut result = div()
            .id("convert-outcome")
            .v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .child(
                Label::new("Results")
                    .id("convert-results-heading")
                    .text_xl()
                    .line_height(rems(1.6))
                    .font_semibold(),
            );
        if let Some(receipt) = &self.receipt
            && !newer_benchmark
        {
            let verified = receipt.outcome == core::Outcome::Completed
                && receipt.verification.as_ref().is_some_and(|v| v.equal);
            let (tone, title) = if verified {
                (BadgeTone::Success, "Verified")
            } else if receipt.outcome == core::Outcome::Cancelled {
                (BadgeTone::Neutral, "Cancelled")
            } else {
                (BadgeTone::Danger, "Not published")
            };
            let mut outcome =
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(semantic_badge(
                        tone,
                        self.dark,
                        false,
                        Label::new(title)
                            .id("convert-result-status")
                            .font_semibold(),
                    ));
            if let Some(loss) = presentation::loss_summary(
                receipt.outcome == core::Outcome::Cancelled,
                receipt.losses.fields,
                receipt.losses.records,
            ) {
                outcome = outcome.child(Label::new(loss).id("convert-result-loss"));
            }
            result = result.child(outcome);
        }
        if has_result {
            let current_status = if newer_benchmark {
                self.benchmark_status.as_ref().unwrap_or(&self.status)
            } else {
                &self.status
            };
            result = result.child(
                LiveRegion::new("conversion-status", current_status.clone()).font_semibold(),
            );
        }
        result = result.child(details);
        let shown = info.preview.len();
        let preview_title = if info.preview_complete {
            format!("Game preview · {}", presentation::records(shown as u64))
        } else {
            format!(
                "Game preview · first {}",
                presentation::records(shown as u64)
            )
        };
        let mut preview = div()
            .id("source-preview-pane")
            .v_flex()
            .gap_2()
            .w_full()
            .child(
                Label::new(preview_title)
                    .id("source-preview-heading")
                    .font_semibold(),
            );
        if shown == 0 {
            preview = preview.child(
                Label::new("No playable records in the inspected preview.")
                    .id("source-preview-empty"),
            );
        } else {
            // Show complete player/event text of the selected record without
            // opening a dialog or changing table focus. The native table
            // still carries full cell AX labels, selection and copy support.
            if let Some(row) = self.table.read(cx).selected_row()
                && let Some(record) = info.preview.get(row)
            {
                preview = preview.child(
                    div()
                        .id(("preview-selected-game", row))
                        .v_flex()
                        .gap_1()
                        .w_full()
                        .min_w_0()
                        .max_h(px(144. * scale))
                        // Malformed or unusually long metadata cannot push
                        // the table/actions arbitrarily far down. The exact
                        // text remains in the scrollable panel and AX cells.
                        .overflow_y_scroll()
                        .child(
                            Label::new(format!(
                                "{} — {}",
                                record.white.as_deref().unwrap_or("?"),
                                record.black.as_deref().unwrap_or("?")
                            ))
                            .id("preview-selected-players")
                            .font_semibold()
                            .whitespace_normal(),
                        )
                        .child(
                            Label::new(record.event.as_deref().unwrap_or("?").to_string())
                                .id("preview-selected-event")
                                .whitespace_normal(),
                        )
                        .child(
                            Label::new(format!(
                                "{} · {} plies",
                                preview_result::score_text(&record.result).1,
                                record.plies
                            ))
                            .id("preview-selected-result")
                            .whitespace_normal(),
                        ),
                );
            }
            // Occupy the useful work area with actual rows, not a huge empty
            // table. The preview's independent native scroll keeps the outer
            // route controls accessible; long names retain full AX labels.
            let row_height = if self.table.read(cx).delegate().compact() {
                self.table.read(cx).delegate().compact_row_height(window)
            } else {
                40. * scale
            };
            let header_height = 46. * scale;
            let available = (window.viewport_size().height.as_f32() - 220. * scale)
                .max(header_height + 2. * row_height);
            let wanted = (header_height + shown as f32 * row_height).min(available);
            let height = px(wanted.max(header_height + row_height));
            preview = preview.child(
                div()
                    .id("preview-table-frame")
                    .h(height)
                    .w_full()
                    .min_w_0()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .child(
                        reveal.wrap(
                            DataTable::new(&self.table)
                                .with_size(gpui_kit::component::Size::Size(px(row_height)))
                                .header_row_height(px(header_height))
                                .accessibility_label("Source game preview")
                                .stripe(true),
                        ),
                    ),
            );
        }
        if wide {
            let mut main = div()
                .id("convert-main-pane")
                .v_flex()
                .gap_3()
                .min_w_0()
                .w(relative(0.62))
                .flex_shrink_0()
                .child(source_card);
            if has_result {
                main = main.child(result);
            }
            let main = main.child(preview);
            root.child(
                div()
                    .id("convert-workspace-split")
                    .h_flex()
                    .items_start()
                    .gap_3()
                    .w_full()
                    .child(main)
                    .child(inspector.min_w_0().flex_1()),
            )
            .into_any_element()
        } else {
            let mut main = div()
                .id("convert-workspace-stack")
                .v_flex()
                .gap_3()
                .w_full()
                .child(source_card)
                .child(inspector.w_full());
            if has_result {
                main = main.child(result);
            }
            root.child(main.child(preview)).into_any_element()
        }
    }
}
fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Workspace::new(window, cx))
            })
            .expect("open window");
        });
}

#[cfg(test)]
mod preview_layout_tests {
    use super::{Games, core};

    #[test]
    fn logical_width_keeps_a_separate_result_and_both_names() {
        let preview = core::Preview {
            ordinal: 1,
            white: Some("Long White Name".into()),
            black: Some("Long Black Name".into()),
            event: Some("Full event".into()),
            result: "Value(Draw)".into(),
            plies: 42,
        };
        for (width, scale) in [(304, 200), (660, 100), (1007, 100)] {
            let games = Games(vec![preview.clone()], scale, width);
            let sum: f32 = (0..games.headers().len())
                .map(|i| games.width_fraction(i))
                .sum();
            assert!((sum - 1.0).abs() < 0.0001);
            assert_eq!(games.headers()[games.score_column()], "Result");
            assert_eq!(games.cell(0, games.score_column()), "½–½");
            if games.compact() {
                assert_eq!(games.headers(), ["No.", "Players", "Result"]);
                assert_eq!(
                    games.cell(0, 1),
                    "White: Long White Name\nBlack: Long Black Name"
                );
            } else {
                assert_eq!(games.cell(0, 1), "Long White Name");
                assert_eq!(games.cell(0, 2), "Long Black Name");
                assert_eq!(games.cell(0, 3), "Full event");
                assert_eq!(games.cell(0, 5), "42");
            }
        }
    }
}

#[cfg(test)]
mod native_icon_assets_tests {
    use gpui_kit::{
        AssetSource,
        assets::{Assets, IconName},
    };

    #[test]
    fn installed_native_asset_source_contains_every_workspace_icon() {
        for icon in [
            IconName::Check,
            IconName::ChevronLeft,
            IconName::FileText,
            IconName::FolderOpen,
            IconName::Info,
            IconName::Minus,
            IconName::Moon,
            IconName::Play,
            IconName::Plus,
            IconName::RefreshCw,
            IconName::Settings2,
            IconName::Square,
            IconName::Sun,
            IconName::TriangleAlert,
        ] {
            let path = icon.path();
            let bytes = Assets
                .load(path.as_ref())
                .expect("icon asset lookup")
                .unwrap_or_else(|| panic!("Missing native workspace icon: {path}"));
            assert!(
                std::str::from_utf8(bytes.as_ref()).is_ok_and(|svg| svg.contains("<svg")),
                "Invalid native SVG icon: {path}"
            );
        }
    }
}
