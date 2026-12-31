use gpui_kit::component::button::*;
use gpui_kit::component::label::Label;
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::component::*;
use gpui_kit::*;
use plybridge_conversion as core;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Games(Vec<core::Preview>, u32);
impl Games {
    fn cell(&self, row: usize, col: usize) -> String {
        let Some(r) = self.0.get(row) else {
            return String::new();
        };
        match col {
            0 => r.ordinal.to_string(),
            1 => r.white.clone().unwrap_or_else(|| "?".into()),
            2 => r.black.clone().unwrap_or_else(|| "?".into()),
            3 => r.event.clone().unwrap_or_else(|| "?".into()),
            4 => match r.result.as_str() {
                "WhiteWin" => "1–0".into(),
                "BlackWin" => "0–1".into(),
                "Draw" => "½–½".into(),
                "Unfinished" => "*".into(),
                _ => r.result.clone(),
            },
            5 => r.plies.to_string(),
            _ => String::new(),
        }
    }
}
impl TableDelegate for Games {
    fn columns_count(&self, _: &App) -> usize {
        6
    }
    fn rows_count(&self, _: &App) -> usize {
        self.0.len()
    }
    fn column(&self, column: usize, _: &App) -> Column {
        let name = ["Game", "White", "Black", "Event", "Result", "Plies"][column];
        Column::new(name, name).width(px([64., 150., 150., 210., 105., 62.][column]
            * self.1.max(100) as f32
            / 100.))
    }
    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        self.cell(row, column)
    }
    fn cell_label(&self, row: usize, column: usize, _: &App) -> Option<SharedString> {
        Some(self.cell(row, column).into())
    }
    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        self.cell(row, column)
    }
}

enum Finished {
    Inspection(core::Result<core::Inspection>),
    Conversion(Box<core::Receipt>),
    Benchmark(core::Result<core::BenchmarkReport>),
}
#[derive(Default)]
struct Mailbox {
    progress: Option<core::Progress>,
    finished: Option<Finished>,
}
struct Workspace {
    source: Option<PathBuf>,
    destination: Option<PathBuf>,
    inspection: Option<core::Inspection>,
    receipt: Option<core::Receipt>,
    benchmark_report: Option<core::BenchmarkReport>,
    target: core::Format,
    cbtool: Option<PathBuf>,
    status: String,
    policy: core::Policy,
    cancel: Option<core::Cancel>,
    table: Entity<TableState<Games>>,
    scale: u32,
    source_focus: FocusHandle,
    destination_focus: FocusHandle,
    receipt_focus: FocusHandle,
    operation_focus: FocusHandle,
    restore_source_focus: bool,
    dark: bool,
}
impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        window.set_window_title("PlyBridge — Convert");
        let dark = ThemeMode::from(window.appearance()).is_dark();
        Theme::change(ThemeMode::from(window.appearance()), Some(window), cx);
        let table = cx.new(|cx| TableState::new(Games::default(), window, cx).row_selectable(true));
        let mut this = Self {
            source: None,
            destination: None,
            inspection: None,
            receipt: None,
            benchmark_report: None,
            target: core::Format::Pgn,
            cbtool: None,
            status: "Open a local chess database.".into(),
            policy: core::Policy::Strict,
            cancel: None,
            table,
            scale: 100,
            source_focus: cx.focus_handle(),
            destination_focus: cx.focus_handle(),
            receipt_focus: cx.focus_handle(),
            operation_focus: cx.focus_handle(),
            restore_source_focus: false,
            dark,
        };
        // Optional local source argument for opening files and reproducible runtime tests.
        let mut args = std::env::args_os().skip(1);
        if let Some(source) = args.next() {
            this.select(PathBuf::from(source), window, cx);
            this.destination = args.next().map(PathBuf::from);
        }
        this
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
    fn select(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.source = Some(path.clone());
        self.destination = None;
        self.inspection = None;
        self.receipt = None;
        self.benchmark_report = None;
        self.policy = core::Policy::Strict;
        self.cbtool = None;
        self.table.update(cx, |t, cx| {
            t.delegate_mut().0.clear();
            t.refresh(cx);
            t.clear_selection(cx);
        });
        self.status = "Inspecting source…".into();
        let cancel = core::Cancel::default();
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
                self.status = e.to_string();
                cx.notify();
                return;
            }
        };
        self.receipt = None;
        let cbtool = self.cbtool.clone();
        self.status = if cbtool.is_some() {
            "Starting independent CBTool conversion…"
        } else {
            "Starting native conversion…"
        }
        .into();
        let cancel = core::Cancel::default();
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
    fn start_benchmark(
        &mut self,
        reference: Option<(core::ReferenceBackend, PathBuf)>,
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
        self.status = if reference.is_some() {
            "Comparing verified PGN exports…"
        } else {
            "Benchmarking full logical read…"
        }
        .into();
        let cancel = core::Cancel::default();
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
                let r = if let Some((backend, exe)) = reference {
                    core::benchmark_export(&source, format, backend, &exe, 3, &cancel, progress)
                } else {
                    core::benchmark_read(&source, format, 3, &cancel, progress)
                };
                worker.lock().expect("mailbox").finished = Some(Finished::Benchmark(r));
            });
        if let Err(e) = spawned {
            self.cancel = None;
            self.status = format!("Cannot start benchmark: {e}");
            cx.notify();
            return;
        }
        self.poll(mailbox, window, cx);
    }
    fn poll(&self, mailbox: Arc<Mutex<Mailbox>>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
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
                    if let Some(p) = progress {
                        this.status = format!("{:?}: {} records", p.phase, p.records);
                    }
                    if let Some(done) = finished {
                        this.cancel = None;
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
                                    "Source inspected. Review the destination and start conversion."
                                } else {
                                    "Source inspected. Choose a new destination."
                                }
                                .into();
                                this.table.update(cx, |t, cx| {
                                    t.delegate_mut().0 = info.preview.clone();
                                    t.refresh(cx);
                                });
                                this.inspection = Some(info);
                            }
                            Finished::Inspection(Err(e)) => {
                                this.status = format!("Inspection failed: {e}")
                            }
                            Finished::Conversion(receipt) => {
                                this.status = format!(
                                    "{:?}: {} records; verification {}; {} lost fields.",
                                    receipt.outcome,
                                    receipt.written_records,
                                    if receipt.verification.as_ref().is_some_and(|v| v.equal) {
                                        "passed"
                                    } else {
                                        "not passed"
                                    },
                                    receipt.losses.fields
                                );
                                this.receipt = Some(*receipt);
                            }
                            Finished::Benchmark(Ok(report)) => {
                                this.status = format!(
                                    "Benchmark completed: {} records; {} measured driver lanes.",
                                    report.reference_records,
                                    report.lanes.iter().filter(|l| !l.trials.is_empty()).count()
                                );
                                this.benchmark_report = Some(report);
                            }
                            Finished::Benchmark(Err(e)) => {
                                this.status = format!("Benchmark failed: {e}")
                            }
                        }
                    }
                    cx.notify();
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy();
        let source_label = self
            .source
            .as_ref()
            .map_or("No source selected".into(), |p| p.display().to_string());
        let dest_label = self
            .destination
            .as_ref()
            .map_or("No destination selected".into(), |p| {
                p.display().to_string()
            });
        let source_info =
            self.inspection
                .as_ref()
                .map_or("Format and driver not yet identified".into(), |i| {
                    format!(
                        "{}  •  {}  •  {} records",
                        i.driver.id,
                        i.driver.version,
                        i.record_count
                            .map_or("not counted".into(), |n| n.to_string())
                    )
                });
        let destination_info =
            self.inspection
                .as_ref()
                .map_or("Choose a source first".into(), |_| {
                    let target = self.target.driver();
                    format!(
                        "Output: {}  •  {} {}",
                        if target.format == core::Format::Scid4 {
                            "SCID4 folder"
                        } else {
                            target.format.extension()
                        },
                        target.id,
                        target.version
                    )
                });
        let can_loss = self.inspection.as_ref().is_some_and(|i| {
            i.driver.format.native_source()
                || (i.driver.format == core::Format::PlyByte
                    && matches!(self.target, core::Format::Pgn | core::Format::Scid4))
        });
        let native_source = self
            .inspection
            .as_ref()
            .is_some_and(|i| i.driver.format.native_source());
        let mut details = div()
            .v_flex()
            .gap_1()
            .p_3()
            .rounded_md()
            .bg(cx.theme().muted);
        if let Some(i) = &self.inspection {
            details = details.child(Label::new("Fidelity and format capabilities").font_semibold())
                .child(Label::new("Only qualified representable fields are accepted. Unsupported records or fields are rejected."));
            for (index, message) in i.driver.limitations.iter().chain(&i.warnings).enumerate() {
                details = details.child(Label::new(message.clone()).id(("source-detail", index)));
            }
            let destination_driver = self.target.driver();
            for (index, message) in destination_driver.limitations.iter().enumerate() {
                details = details.child(
                    Label::new(format!("Output: {message}")).id(("destination-detail", index)),
                );
            }
        }
        if let Some(r) = &self.receipt {
            if let Some(e) = &r.external_execution {
                details = details.child(Label::new(format!(
                    "Driver: {} · SHA-256 {}",
                    e.driver, e.executable_sha256
                )));
            }
            for (index, message) in r
                .errors
                .iter()
                .chain(&r.warnings)
                .chain(&r.losses.examples)
                .enumerate()
            {
                details = details.child(Label::new(message.clone()).id(("receipt-detail", index)));
            }
            if let Some(residue) = &r.staging_residue {
                details = details.child(Label::new(format!(
                    "Staging residue: {}",
                    residue.display()
                )));
            }
        }
        if let Some(r) = &self.benchmark_report {
            details = details.child(Label::new(r.operation.clone()).font_semibold());
            details = details.child(Label::new(format!(
                "{} records · {:.2} MiB {}",
                r.reference_records,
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
                let mut measurement = match (lane.median_seconds, lane.records_per_second) {
                    (Some(s), Some(rate)) => format!("{s:.3} s · {rate:.0} records/s"),
                    _ => "Not ranked".into(),
                };
                if let Some(bytes) = lane.trials.first().and_then(|t| t.output_bytes) {
                    measurement.push_str(&format!(" · {:.2} MiB output", bytes as f64 / 1048576.));
                }
                details = details.child(
                    Label::new(format!(
                        "{} · {} · {}{}",
                        lane.driver,
                        match lane.status {
                            core::BenchmarkStatus::Valid => "Verified",
                            core::BenchmarkStatus::Scoped => "Verified projection",
                            core::BenchmarkStatus::Invalid => "Not equivalent / failed",
                            core::BenchmarkStatus::Unavailable => "Unavailable",
                        },
                        measurement,
                        lane.reason
                            .as_ref()
                            .map(|s| format!(" — {s}"))
                            .unwrap_or_default()
                    ))
                    .id(("benchmark-lane", index)),
                );
            }
        }
        if let Some(r) = &self.receipt {
            details = details.child(Label::new(format!(
                "Verified conversion + reopen: {:.3} s · {} records",
                r.elapsed_ms as f64 / 1000.,
                r.written_records
            )));
            details = details.child(Label::new(format!(
                "Source slots: {} · deleted: {} · nonplayable: {} · metadata coverage limited: {}",
                r.source_coverage.slots,
                r.source_coverage.deleted,
                r.source_coverage.nonplayable,
                r.source_coverage.metadata_incomplete_records
            )));
        }
        let mut actions = div().h_flex().flex_wrap().gap_2();
        if busy {
            actions = actions.child(
                Button::new("cancel")
                    .label("Cancel operation")
                    .track_focus(&self.operation_focus)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(c) = &this.cancel {
                            c.cancel();
                            this.status = "Cancellation requested…".into();
                            cx.notify();
                        }
                    })),
            );
        } else {
            actions = actions.child(
                Button::new("convert")
                    .label("Start conversion")
                    .track_focus(&self.operation_focus)
                    .primary()
                    .disabled(self.inspection.is_none() || self.destination.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            );
        }
        if !busy {
            actions = actions.child(
                Button::new("benchmark")
                    .label("Benchmark read")
                    .disabled(self.inspection.is_none())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.start_benchmark(None, window, cx)),
                    ),
            );
        }
        if !busy && let Some(info) = &self.inspection {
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
                actions = actions.child(Button::new("compare-external").label(label).on_click(
                    cx.listener(move |this, _, window, cx| {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title(format!("Select trusted installed {}", backend.label()))
                            .pick_file()
                        {
                            this.start_benchmark(Some((backend, path)), window, cx);
                        }
                    }),
                ));
            }
        }
        if self.receipt.is_some() && !busy {
            actions = actions.child(
                Button::new("receipt")
                    .label("Export receipt")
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
                            this.status = match core::export_receipt(&path, receipt) {
                                Ok(()) => "Receipt exported.".into(),
                                Err(e) => format!("Receipt export failed: {e}"),
                            };
                            cx.notify();
                        }
                    })),
            );
        }
        div().id("conversion-workspace").v_flex().size_full().overflow_y_scroll().p_5().gap_3().bg(cx.theme().background).text_color(cx.theme().foreground)
            .child(div().h_flex().flex_wrap().justify_between().items_center()
                .child(div().text_2xl().font_semibold().child("PlyBridge"))
                .child(div().h_flex().flex_wrap().gap_2().items_center()
                    .child(Label::new(format!("Text size {}%", self.scale)))
                    .child(Button::new("smaller").label("Smaller text").on_click(cx.listener(|this, _, w, cx| { this.set_scale(this.scale.saturating_sub(25), w, cx); })))
                    .child(Button::new("larger").label("Larger text").on_click(cx.listener(|this, _, w, cx| { this.set_scale(this.scale + 25, w, cx); })))
                    .child(Button::new("appearance").label(if self.dark { "Light appearance" } else { "Dark appearance" }).on_click(cx.listener(|this, _, w, cx| {
                        this.dark = !this.dark;
                        Theme::change(if this.dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(w), cx);
                        this.set_scale(this.scale, w, cx);
                    })))))

            .child(Label::new("Convert chess databases locally • Verify before publishing"))
            .child(div().v_flex().gap_1()
                .child(div().h_flex().gap_3().items_center().child(Label::new("1. Source").font_semibold()).child(Button::new("source").label("Open source…").track_focus(&self.source_focus).disabled(busy).on_click(cx.listener(|this, _, window, cx| {
                    let path = rfd::FileDialog::new().set_title("PlyBridge — Open source").set_parent(window).add_filter("Chess databases", &["pgn", "pbyte", "cbh", "2cbh", "cbv", "cbz", "si3", "si4", "si5"]).pick_file();
                    this.source_focus.focus(window, cx);
                    if let Some(path) = path { this.restore_source_focus = true; this.select(path, window, cx); }
                }))))
                .child(Label::new(source_label)).child(Label::new(source_info)))
            .child(div().flex_1().min_h(px(180. * self.scale as f32 / 100.)).child(DataTable::new(&self.table).with_size(gpui_kit::component::Size::Size(px(32. * self.scale as f32 / 100.))).accessibility_label("Source game preview").stripe(true)))
            .child(div().v_flex().gap_1()
                .child(div().h_flex().gap_3().items_center().child(Label::new("2. Destination").font_semibold()).child(Button::new("destination").label("Choose destination…").track_focus(&self.destination_focus).disabled(busy || self.inspection.is_none()).on_click(cx.listener(|this, _, window, cx| {
                    if this.inspection.is_some() {
                        let path = if this.target==core::Format::Scid4 {
                            rfd::FileDialog::new().set_title("PlyBridge — Choose a new SCID database folder name").set_parent(window).add_filter("New SCID folder",&["scid4"]).set_file_name("converted.scid4").save_file()
                        } else {
                            let ext=this.target.extension();
                            rfd::FileDialog::new().set_title("PlyBridge — Choose destination").set_parent(window).add_filter(ext, &[ext]).set_file_name(format!("converted.{ext}")).save_file()
                        };
                        this.destination_focus.focus(window, cx);
                        if let Some(path) = path {
                            this.destination = Some(path);
                            this.status = match this.preflight() { Ok(_) => "Path preflight passed. Existing files will not be replaced.".into(), Err(e) => format!("Preflight: {e}") };
                            cx.notify();
                        }
                    }
                }))))
                .child(if let Some(i)=&self.inspection {
                    let source_format=i.driver.format;
                    div().h_flex().gap_2().flex_wrap()
                        .child(Button::new("output-pgn").label("PGN").disabled(busy||self.target==core::Format::Pgn||source_format==core::Format::Pgn).on_click(cx.listener(|this,_,_,cx|{this.target=core::Format::Pgn;this.destination=None;this.policy=core::Policy::Strict;this.cbtool=None;cx.notify();})))
                        .child(Button::new("output-pbyte").label("PlyByte").disabled(busy||self.target==core::Format::PlyByte||source_format==core::Format::PlyByte).on_click(cx.listener(|this,_,_,cx|{this.target=core::Format::PlyByte;this.destination=None;this.policy=core::Policy::Strict;this.cbtool=None;cx.notify();})))
                        .child(Button::new("output-scid4").label("SCID folder").disabled(busy||self.target==core::Format::Scid4||source_format==core::Format::Scid4||!core::Format::Scid4.writable()).on_click(cx.listener(|this,_,_,cx|{this.target=core::Format::Scid4;this.destination=None;this.policy=core::Policy::Strict;this.cbtool=None;cx.notify();})))
                } else {div()})
                .child(if self.inspection.as_ref().is_some_and(|i| matches!(i.driver.format, core::Format::ChessBase | core::Format::ChessBase2)) && self.target == core::Format::Pgn {
                    div().v_flex().gap_1()
                        .child(Label::new(if self.cbtool.is_some() {"Driver: independent CBTool (verified PGN projection)"} else {"Driver: native CBVault"}))
                        .child(div().h_flex().flex_wrap().gap_2()
                            .child(Button::new("native-conversion-driver").label("Use native CBVault").disabled(busy || self.cbtool.is_none()).on_click(cx.listener(|this,_,_,cx| { this.cbtool = None; this.status = "Native CBVault selected.".into(); cx.notify(); })))
                            .child(Button::new("cbtool-conversion-driver").label("Choose installed CBTool…").disabled(busy).on_click(cx.listener(|this,_,window,cx| {
                                if let Some(path) = rfd::FileDialog::new().set_title("Select trusted installed CBTool").set_parent(window).pick_file() {
                                    this.cbtool = Some(path);
                                    this.status = "Independent CBTool selected. Authorize projection before starting.".into();
                                    cx.notify();
                                }
                            }))))
                } else { div() })
                .child(Label::new(dest_label)).child(Label::new(destination_info))
                .child(Label::new(match self.policy { core::Policy::Strict=>"Fidelity: Strict",core::Policy::DropEntityIds=>"Fidelity: Allow native entity ID loss",core::Policy::NativeProjection=>"Fidelity: Native playable projection; inactive slots and unsupported metadata may be omitted.",core::Policy::Scid4PortableProjection=>"Fidelity: SCID portable projection; native-only metadata/IDs and excluded slots are counted." }))
                .child(div().h_flex().child(Button::new("policy").label(if self.policy == core::Policy::Strict { if self.target==core::Format::Scid4 {"Allow SCID portable projection"} else if native_source {"Authorize native projection"} else {"Authorize entity ID loss"} } else { "Restore strict policy" }).disabled(busy || !can_loss).on_click(cx.listener(|this, _, _, cx| {
                    this.policy = if this.policy == core::Policy::Strict { if this.target==core::Format::Scid4 {core::Policy::Scid4PortableProjection} else if this.inspection.as_ref().is_some_and(|i|i.driver.format.native_source()) {core::Policy::NativeProjection} else {core::Policy::DropEntityIds} } else { core::Policy::Strict };
                    cx.notify();
                })))))
            .child(div().v_flex().gap_2().p_3().rounded_md().border_1().border_color(cx.theme().border)
                .child(Label::new("3. Conversion and verification").font_semibold())
                .child(actions)
                .child(LiveRegion::new("conversion-status", self.status.clone()).font_semibold()))
            .child(details)
            .into_any_element()
    }
}
fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Workspace::new(window, cx))
        })
        .expect("open window");
    });
}
