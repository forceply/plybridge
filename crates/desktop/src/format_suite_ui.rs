//! Dedicated same-corpus format comparison workspace. The core owns every
//! correctness admission, disk guard, timing and result status; the desktop
//! never invents a comparison or implicitly authorizes source data loss.
use super::*;

const GIB: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum WorkspaceMode {
    #[default]
    Convert,
    Compare,
}

pub(super) struct FormatSuiteUi {
    source: Option<PathBuf>,
    scratch_parent: Option<PathBuf>,
    record_limit: u64,
    budget_gib: u64,
    runs: usize,
    formats: Vec<core::Format>,
    brett_helper: Option<PathBuf>,
    show_advanced: bool,
    show_evidence: bool,
    receipt_status: Option<String>,
    pub(super) report: Option<core::FormatSuiteReport>,
}

impl Default for FormatSuiteUi {
    fn default() -> Self {
        Self {
            source: None,
            scratch_parent: None,
            record_limit: 100_000,
            budget_gib: 2,
            runs: 3,
            formats: vec![
                core::Format::Pgn,
                core::Format::PlyByte,
                core::Format::Scid4,
            ],
            brett_helper: std::env::current_exe().ok().and_then(|exe| {
                let name = if cfg!(windows) {
                    "brett-format-driver.exe"
                } else {
                    "brett-format-driver"
                };
                let path = exe.parent()?.join(name);
                path.is_file().then_some(path)
            }),
            show_advanced: false,
            show_evidence: false,
            receipt_status: None,
            report: None,
        }
    }
}

fn format_name(format: core::Format) -> &'static str {
    match format {
        core::Format::Pgn => "PGN",
        core::Format::PlyByte => "PlyByte",
        core::Format::Scid4 => "SCID4",
        core::Format::ChessBase => "ChessBase CBH",
        core::Format::ChessBase2 => "ChessBase 2CBH",
        core::Format::ChessBaseArchive => "ChessBase archive",
        core::Format::Scid3 => "SCID3",
        core::Format::Scid5 => "SCID5",
    }
}

fn status_name(status: core::BenchmarkStatus) -> &'static str {
    match status {
        core::BenchmarkStatus::Valid => "Verified",
        core::BenchmarkStatus::Scoped => "Verified limited scope",
        core::BenchmarkStatus::Invalid => "Invalid / not equivalent",
        core::BenchmarkStatus::Unavailable => "Unavailable",
    }
}

fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut output = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.char_indices() {
        if index != 0 && (digits.len() - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(ch);
    }
    output
}

fn bytes(value: Option<u64>) -> String {
    match value {
        Some(n) if n >= GIB => format!("{:.2} GiB", n as f64 / GIB as f64),
        Some(n) if n >= 1024 * 1024 => format!("{:.2} MiB", n as f64 / (1024. * 1024.)),
        Some(n) if n >= 1024 => format!("{:.2} KiB", n as f64 / 1024.),
        Some(n) => format!("{n} B"),
        None => "Not measured".into(),
    }
}

fn seconds(value: Option<f64>) -> String {
    value.filter(|n| n.is_finite() && *n >= 0.).map_or_else(
        || "Not measured".into(),
        |n| {
            if n < 0.01 {
                format!("{:.3} ms", n * 1000.)
            } else {
                format!("{n:.3} s")
            }
        },
    )
}

fn card(cx: &App) -> Div {
    div()
        .v_flex()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
}

fn repeat_label(runs: usize) -> String {
    if runs == 1 {
        "1 run".into()
    } else {
        format!("{runs} runs")
    }
}

fn heading(id: impl Into<ElementId>, text: &'static str) -> Label {
    // Label::new normally keys accessibility by its call site. A shared
    // helper must not give multiple section headings the same node identity.
    Label::new(text)
        .id(id)
        .text_xl()
        .line_height(rems(1.6))
        .font_semibold()
}

fn name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl FormatSuiteUi {
    fn ready(&self) -> bool {
        self.source.is_some()
            && self.formats.len() >= 2
            && (self.record_limit <= 100_000 || self.scratch_parent.is_some())
    }

    fn config(&self) -> core::FormatSuiteConfig {
        core::FormatSuiteConfig {
            record_limit: self.record_limit,
            runs: self.runs,
            scratch_parent: self
                .scratch_parent
                .clone()
                .unwrap_or_else(std::env::temp_dir),
            scratch_budget_bytes: self.budget_gib * GIB,
            formats: self.formats.clone(),
            brett_helper: self.brett_helper.clone(),
            query: core::QueryBenchmarkConfig {
                runs: self.runs,
                membership_limit: self.record_limit,
                ..Default::default()
            },
        }
    }

    fn clear_report(&mut self) {
        self.report = None;
        self.show_evidence = false;
        self.receipt_status = None;
    }
}

impl Workspace {
    pub(super) fn switch_mode(
        &mut self,
        mode: WorkspaceMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.mode == mode {
            return;
        }
        self.mode = mode;
        self.focus_reveal.scroll.set_offset(point(px(0.), px(0.)));
        window.set_window_title(match mode {
            WorkspaceMode::Convert => "PlyBridge — Convert",
            WorkspaceMode::Compare => "PlyBridge — Compare formats",
        });
        cx.notify();
    }

    fn suite_changed(&mut self, cx: &mut Context<Self>) {
        self.suite.clear_report();
        self.suite_status = "Review the benchmark settings.".into();
        cx.notify();
    }

    fn start_format_suite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.suite.ready() {
            return;
        }
        let Some(source) = self.suite.source.clone() else {
            return;
        };
        let config = self.suite.config();
        self.suite.clear_report();
        self.suite_status = "Preparing a verified same-corpus comparison…".into();
        let cancel = core::Cancel::default();
        self.cancel = Some(cancel.clone());
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let worker = mailbox.clone();
        let spawned = std::thread::Builder::new()
            .name("plybridge-format-suite".into())
            .stack_size(core::WORKER_STACK_BYTES)
            .spawn(move || {
                let report = core::benchmark_formats(&source, config, &cancel, |p| {
                    worker.lock().expect("mailbox").progress = Some(p);
                });
                worker.lock().expect("mailbox").finished = Some(Finished::FormatSuite(report));
            });
        if let Err(e) = spawned {
            self.cancel = None;
            self.suite_status = format!("Cannot start benchmark: {e}");
            cx.notify();
            return;
        }
        self.poll(mailbox, window, cx);
    }

    pub(super) fn render_format_suite(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let scale = self.scale as f32 / 100.;
        let h = px(44. * scale);
        let busy = self.busy();
        let reveal = &self.focus_reveal;
        let source_card = card(cx)
            .id("suite-source-card")
            .child(heading("suite-source-heading", "1. Source PGN"))
            .child(
                Label::new(
                    self.suite
                        .source
                        .as_deref()
                        .map_or_else(|| "No PGN selected".into(), name),
                )
                .font_semibold(),
            )
            .child(
                reveal.wrap(
                    Button::new("suite-source")
                        .label("Open benchmark PGN…")
                        .h(h)
                        .primary()
                        .disabled(busy)
                        .track_focus(&self.suite_source_focus)
                        .on_click(cx.listener(|this, _, w, cx| {
                            let path = rfd::FileDialog::new()
                                .set_title("PlyBridge — Open benchmark PGN")
                                .set_parent(w)
                                .add_filter("Portable Game Notation", &["pgn"])
                                .pick_file();
                            this.suite_source_focus.focus(w, cx);
                            if let Some(path) = path {
                                // Do not accept a different format based on a misleading name.
                                // The core still performs full strict authored PGN admission.
                                match core::detect(&path) {
                                    Ok(core::Format::Pgn) => {
                                        this.suite.source = Some(path);
                                        this.suite_changed(cx);
                                    }
                                    _ => {
                                        this.suite.source = None;
                                        this.suite.clear_report();
                                        this.suite_status =
                                            "Select an authored PGN source file.".into();
                                        cx.notify();
                                    }
                                }
                            }
                        })),
                ),
            )
            .child(Label::new(
                "All formats use exactly the same selected games. Source is never modified.",
            ));
        let mut formats = div().h_flex().flex_wrap().gap_2();
        for (format, id, label) in [
            (core::Format::PlyByte, "suite-plybyte", "Compare PlyByte"),
            (core::Format::Scid4, "suite-scid", "Compare SCID4"),
            (core::Format::ChessBase, "suite-cbh", "Compare CBH (Brett)"),
            (
                core::Format::ChessBase2,
                "suite-2cbh",
                "Compare 2CBH (Brett)",
            ),
        ] {
            let chosen = self.suite.formats.contains(&format);
            formats = formats.child(
                reveal.wrap(
                    Button::new(id)
                        .label(label)
                        .h(h)
                        .selected(chosen)
                        .toggled(chosen)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.suite.formats.contains(&format) {
                                this.suite.formats.retain(|f| *f != format);
                            } else {
                                this.suite.formats.push(format);
                            }
                            this.suite_changed(cx);
                        })),
                ),
            );
        }
        let mut format_card = card(cx)
            .id("suite-formats-card")
            .child(heading("suite-formats-heading", "2. Formats"))
            .child(Label::new("PGN baseline · always included").font_semibold())
            .child(formats);
        if self
            .suite
            .formats
            .iter()
            .any(|f| matches!(f, core::Format::ChessBase | core::Format::ChessBase2))
        {
            format_card = format_card
                .child(Label::new(if self.suite.brett_helper.is_some() {
                    "Brett helper ready · 2CBH does not preserve annotations."
                } else {
                    "Brett helper unavailable. Selected ChessBase formats will report unavailable."
                }))
                .child(
                    reveal.wrap(
                        Button::new("suite-brett-helper")
                            .label("Choose trusted Brett helper…")
                            .h(h)
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, w, cx| {
                                let path = rfd::FileDialog::new()
                                    .set_title("Choose trusted Brett format helper")
                                    .set_parent(w)
                                    .pick_file();
                                if let Some(path) = path {
                                    this.suite.brett_helper = Some(path);
                                    this.suite_changed(cx);
                                }
                            })),
                    ),
                );
        }
        let mut sizes = div().h_flex().flex_wrap().gap_2();
        for (limit, budget, id, label) in [
            (100_000, 2, "suite-100k", "Up to 100K"),
            (1_000_000, 8, "suite-1m", "Up to 1M"),
            (10_000_000, 32, "suite-10m", "Up to 10M"),
        ] {
            let chosen = self.suite.record_limit == limit;
            sizes = sizes.child(
                reveal.wrap(
                    Button::new(id)
                        .label(label)
                        .h(h)
                        .selected(chosen)
                        .toggled(chosen)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.suite.record_limit = limit;
                            this.suite.budget_gib = budget;
                            this.suite_changed(cx);
                        })),
                ),
            );
        }
        let needs_folder = self.suite.record_limit > 100_000 && self.suite.scratch_parent.is_none();
        let mut settings = card(cx)
            .id("suite-settings-card")
            .child(heading("suite-settings-heading", "3. Scale and resources"))
            .child(sizes)
            .child(
                Label::new(format!(
                    "{} GiB scratch limit · {}",
                    self.suite.budget_gib,
                    repeat_label(self.suite.runs)
                ))
                .font_semibold(),
            )
            .child(Label::new(
                self.suite.scratch_parent.as_deref().map_or_else(
                    || {
                        if needs_folder {
                            "Choose a scratch folder for million-game comparisons.".into()
                        } else {
                            "Scratch: system temporary folder".into()
                        }
                    },
                    |path| format!("Scratch: {}", path.display()),
                ),
            ))
            .child(
                reveal.wrap(
                    Button::new("suite-scratch")
                        .label("Choose scratch folder…")
                        .h(h)
                        .track_focus(&self.suite_scratch_focus)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, w, cx| {
                            let path = rfd::FileDialog::new()
                                .set_title("PlyBridge — Choose scratch folder")
                                .set_parent(w)
                                .pick_folder();
                            this.suite_scratch_focus.focus(w, cx);
                            if let Some(path) = path {
                                this.suite.scratch_parent = Some(path);
                                this.suite_changed(cx);
                            }
                        })),
                ),
            )
            .child(
                reveal.wrap(
                    Button::new("suite-advanced")
                        .label(if self.suite.show_advanced {
                            "Hide resource options"
                        } else {
                            "Resource options"
                        })
                        .h(h)
                        .aria_expanded(self.suite.show_advanced)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.suite.show_advanced = !this.suite.show_advanced;
                            cx.notify();
                        })),
                ),
            );
        if self.suite.show_advanced {
            let mut budgets = div().h_flex().flex_wrap().gap_2();
            for (gib, id, label) in [
                (1, "budget1", "1 GiB"),
                (2, "budget2", "2 GiB"),
                (8, "budget8", "8 GiB"),
                (32, "budget32", "32 GiB"),
                (64, "budget64", "64 GiB"),
            ] {
                let chosen = self.suite.budget_gib == gib;
                budgets = budgets.child(
                    reveal.wrap(
                        Button::new(id)
                            .label(label)
                            .h(h)
                            .selected(chosen)
                            .toggled(chosen)
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.suite.budget_gib = gib;
                                this.suite_changed(cx);
                            })),
                    ),
                );
            }
            let mut runs = div().h_flex().flex_wrap().gap_2();
            for (n, id, label) in [
                (1, "runs1", "1 run"),
                (3, "runs3", "3 runs"),
                (5, "runs5", "5 runs"),
            ] {
                let chosen = self.suite.runs == n;
                runs = runs.child(
                    reveal.wrap(
                        Button::new(id)
                            .label(label)
                            .h(h)
                            .selected(chosen)
                            .toggled(chosen)
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.suite.runs = n;
                                this.suite_changed(cx);
                            })),
                    ),
                );
            }
            settings = settings.child(Label::new("Maximum scratch space (not preallocated)")).child(budgets)
                .child(Label::new("Repeated measured read and query runs")).child(runs)
                .child(Label::new("Large inputs or unsupported queries can be refused safely. Smaller files use their actual game count."));
        }
        let action = if busy {
            Button::new("suite-operation")
                .label("Cancel format benchmark")
                .h(px(56. * scale))
                .track_focus(&self.suite_operation_focus)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(cancel) = &this.cancel {
                        cancel.cancel();
                        this.suite_status = "Cancellation requested…".into();
                        cx.notify();
                    }
                }))
        } else {
            Button::new("suite-operation")
                .label("Start format benchmark")
                .h(px(56. * scale))
                .primary()
                .track_focus(&self.suite_operation_focus)
                .disabled(!self.suite.ready())
                .on_click(cx.listener(|this, _, w, cx| this.start_format_suite(w, cx)))
        };
        let action_card = card(cx).id("suite-action-card").bg(cx.theme().muted)
            .child(reveal.wrap(action.w_full()))
            .child(LiveRegion::new("format-suite-status", self.suite_status.clone()).font_semibold())
            .child(Label::new("Storage, verified preparation, full read and six query workflows. Temporary outputs are removed."));
        let pair = if window.viewport_size().width >= px(1040. * scale) {
            div()
                .h_flex()
                .items_start()
                .gap_3()
                .child(div().min_w_0().flex_1().child(source_card))
                .child(div().min_w_0().flex_1().child(format_card))
        } else {
            div().v_flex().gap_3().child(source_card).child(format_card)
        };
        let mut content = div()
            .v_flex()
            .gap_3()
            .child(
                Label::new("Compare database formats")
                    .id("suite-page-heading")
                    .text_2xl()
                    .line_height(rems(1.8))
                    .font_semibold(),
            )
            .child(pair)
            .child(settings)
            .child(action_card);
        if let Some(report) = &self.suite.report {
            content = content.child(self.render_format_report(report, window, cx));
        }
        content
    }

    fn render_format_report(
        &self,
        report: &core::FormatSuiteReport,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = grouped(report.selected_records);
        let requested = grouped(report.requested_records);
        let mut result = card(cx)
            .id("suite-result-card")
            .child(heading(
                "suite-results-heading",
                "Format comparison results",
            ))
            .child(
                Label::new(format!(
                    "Same corpus: {selected} games · requested up to {requested}"
                ))
                .font_semibold(),
            )
            .child(Label::new(if report.source_exhausted {
                "Selected all available games."
            } else {
                "Selected the requested prefix."
            }))
            .child(Label::new(if report.source_unchanged {
                "Source unchanged."
            } else {
                "Source changed — results are not ranked."
            }))
            .child(Label::new(format!(
                "Shared PGN preparation: {} · scratch limit {} · reserve {}",
                seconds(Some(report.canonicalization_seconds)),
                bytes(Some(report.scratch_budget_bytes)),
                bytes(Some(report.scratch_reserve_bytes))
            )));
        result = result.child(
            Label::new(if report.scratch_cleaned {
                "Temporary benchmark files removed."
            } else {
                "Scratch cleanup incomplete — results are not ranked."
            })
            .font_semibold(),
        );
        if let Some(warning) = &report.scratch_cleanup_warning {
            result = result.child(Label::new(warning.clone()));
        }
        // Only exact, admitted full-read observations may be compared, and
        // only when the source and complete scratch cleanup were verified.
        let comparable = |lane: &core::FormatSuiteLane| {
            report.source_unchanged
                && report.scratch_cleaned
                && lane.status == core::BenchmarkStatus::Valid
                && lane.read_status == core::BenchmarkStatus::Valid
                && lane.logical_sha256.as_deref() == Some(report.canonical_sha256.as_str())
        };
        let read_times = report
            .lanes
            .iter()
            .filter(|lane| comparable(lane))
            .filter_map(|lane| lane.read_median_seconds)
            .filter(|s| s.is_finite() && *s > 0.)
            .collect::<Vec<_>>();
        let best_read = (read_times.len() >= 2)
            .then(|| read_times.iter().copied().min_by(f64::total_cmp))
            .flatten();
        let wide_summary = window.viewport_size().width >= px(980. * self.scale as f32 / 100.);
        let mut summary = div()
            .id("suite-comparison-summary")
            .v_flex()
            .gap_2()
            .child(heading(
                "suite-summary-heading",
                "Format comparison summary",
            ));
        for (index, lane) in report.lanes.iter().enumerate() {
            let format = Label::new(format!(
                "{} — {}",
                format_name(lane.format),
                status_name(lane.status)
            ))
            .font_semibold()
            .id(("suite-summary-format", index));
            let storage = Label::new(format!("Storage: {}", bytes(lane.storage_bytes)))
                .id(("suite-summary-storage", index));
            let mut read = format!(
                "Full read — {}: {}",
                status_name(lane.read_status),
                seconds(lane.read_median_seconds)
            );
            if report.source_unchanged
                && lane.read_status == core::BenchmarkStatus::Valid
                && let Some(rate) = lane.read_records_per_second
                && rate.is_finite()
                && rate >= 0.
            {
                read.push_str(&format!(" · {} games/s", grouped(rate.round() as u64)));
            }
            let read = Label::new(read).id(("suite-summary-read", index));
            let relative = if comparable(lane)
                && let (Some(best), Some(time)) = (best_read, lane.read_median_seconds)
                && time.is_finite()
                && time > 0.
            {
                if (time - best).abs() <= f64::EPSILON {
                    "Fastest measured read".into()
                } else {
                    format!("{:.2}× fastest measured read time", time / best)
                }
            } else {
                "Not ranked".into()
            };
            let ranking = Label::new(relative)
                .font_semibold()
                .id(("suite-summary-relative", index));
            // Keep all alternatives next to each other, rather than making
            // the user scroll through six query details to see the next lane.
            let row = if wide_summary {
                div()
                    .h_flex()
                    .items_center()
                    .gap_3()
                    .child(div().min_w_0().flex_1().child(format))
                    .child(div().min_w_0().flex_1().child(storage))
                    .child(div().min_w_0().flex_1().child(read))
                    .child(div().min_w_0().flex_1().child(ranking))
            } else {
                div()
                    .v_flex()
                    .gap_1()
                    .child(format)
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_3()
                            .child(storage)
                            .child(ranking),
                    )
                    .child(read)
            };
            let mut row = div().v_flex().gap_1().child(row);
            if (lane.status != core::BenchmarkStatus::Valid
                || lane.read_status != core::BenchmarkStatus::Valid)
                && let Some(reason) = lane.reason.as_ref().or(lane.read_reason.as_ref())
            {
                row = row.child(Label::new(reason.clone()).id(("suite-summary-reason", index)));
            }
            summary = summary.child(
                div()
                    .id(("suite-summary-row", index))
                    .w_full()
                    .p_3()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .child(row),
            );
        }
        result = result
            .child(summary)
            .child(Label::new("Full read uses a fresh native handle with warm filesystem cache possible; measured medians, not statistical winners."))
            .child(Label::new("Queries — independently timed; not ranked"))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        self.focus_reveal.wrap(
                            Button::new("suite-evidence")
                                .label(if self.suite.show_evidence {
                                    "Hide comparison evidence"
                                } else {
                                    "Show comparison evidence"
                                })
                                .h(px(44. * self.scale as f32 / 100.))
                                .aria_expanded(self.suite.show_evidence)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.suite.show_evidence = !this.suite.show_evidence;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        self.focus_reveal.wrap(
                            Button::new("suite-receipt")
                                .label("Save comparison receipt…")
                                .h(px(44. * self.scale as f32 / 100.))
                                .track_focus(&self.suite_receipt_focus)
                                .on_click(cx.listener(|this, _, w, cx| {
                                    let path = rfd::FileDialog::new()
                                        .set_title("PlyBridge — Save comparison receipt")
                                        .set_parent(w)
                                        .add_filter("JSON receipt", &["json"])
                                        .set_file_name("format-comparison.json")
                                        .save_file();
                                    this.suite_receipt_focus.focus(w, cx);
                                    if let Some(path) = path
                                        && let Some(report) = &this.suite.report
                                    {
                                        this.suite.receipt_status = Some(
                                            match core::export_format_suite_receipt(&path, report) {
                                                Ok(()) => "Comparison receipt saved.".into(),
                                                Err(e) => format!("Receipt export failed: {e}"),
                                            },
                                        );
                                        cx.notify();
                                    }
                                })),
                        ),
                    ),
            );
        if let Some(message) = &self.suite.receipt_status {
            result = result
                .child(LiveRegion::new("suite-receipt-status", message.clone()).font_semibold());
        }
        if !self.suite.show_evidence {
            return result;
        }
        // Only the explicit evidence disclosure expands detailed query cards.
        let mut lanes = div().flex().flex_wrap().gap_3();
        let wide = window.viewport_size().width >= px(1240. * self.scale as f32 / 100.);
        for (index, lane) in report.lanes.iter().enumerate() {
            let mut lane_card = card(cx)
                .id(("suite-result-lane", index))
                .min_w_0()
                .w(if wide { relative(0.48) } else { relative(1.) })
                .child(
                    Label::new(format!(
                        "{} evidence — {}",
                        format_name(lane.format),
                        status_name(lane.status)
                    ))
                    .font_semibold()
                    .id(("suite-lane-title", index)),
                )
                .child(
                    Label::new(format!("Read driver: {}", lane.driver))
                        .id(("suite-lane-driver", index)),
                )
                .child(
                    Label::new(format!("Builder: {}", lane.build_driver))
                        .id(("suite-lane-builder", index)),
                )
                .child(
                    Label::new(format!("Storage: {}", bytes(lane.storage_bytes)))
                        .id(("suite-lane-bytes", index)),
                )
                .child(
                    Label::new(if lane.format == core::Format::Pgn {
                        "Preparation / write: shared PGN baseline".into()
                    } else {
                        format!("Preparation / write: {}", seconds(lane.build_seconds))
                    })
                    .id(("suite-lane-build", index)),
                );
            if let Some(hash) = &lane.builder_executable_sha256 {
                lane_card = lane_card.child(
                    Label::new(format!("Builder SHA-256: {hash}"))
                        .id(("suite-lane-builder-hash", index)),
                );
            }
            if let Some(auxiliary) = lane.storage_auxiliary_bytes.filter(|n| *n != 0) {
                lane_card = lane_card.child(
                    Label::new(format!(
                        "Includes {} in native auxiliary files",
                        bytes(Some(auxiliary))
                    ))
                    .id(("suite-lane-aux", index)),
                );
            }
            if let Some(reason) = &lane.reason {
                lane_card =
                    lane_card.child(Label::new(reason.clone()).id(("suite-lane-reason", index)));
            }
            lane_card = lane_card.child(
                Label::new(format!(
                    "Full read — {}: {}",
                    status_name(lane.read_status),
                    seconds(lane.read_median_seconds)
                ))
                .font_semibold()
                .id(("suite-read", index)),
            );
            if !lane.read_trials_seconds.is_empty() {
                lane_card = lane_card.child(
                    Label::new(format!(
                        "{} measured read trials",
                        lane.read_trials_seconds.len()
                    ))
                    .id(("suite-read-trials", index)),
                );
            }
            if let Some(reason) = &lane.read_reason {
                lane_card =
                    lane_card.child(Label::new(reason.clone()).id(("suite-read-reason", index)));
            }
            if let Some(query) = &lane.query_report {
                lane_card = lane_card
                    .child(
                        Label::new(format!(
                            "Query preparation: {}",
                            seconds(query.preparation_seconds)
                        ))
                        .id(("suite-query-prep", index)),
                    )
                    .child(
                        Label::new(format!(
                            "Index scratch: {}",
                            bytes(query.disposable_index_bytes)
                        ))
                        .id(("suite-query-index", index)),
                    );
            }
            if lane.query_cases.is_empty() {
                lane_card = lane_card.child(
                    Label::new("Queries unavailable / not measured").id(("suite-no-query", index)),
                );
            } else {
                lane_card = lane_card.child(
                    Label::new("Queries — independently timed; not ranked")
                        .font_semibold()
                        .id(("suite-query-title", index)),
                );
                for (qindex, query) in lane.query_cases.iter().enumerate() {
                    let mut row = div()
                        .id(("suite-query-row", index * 100 + qindex))
                        .v_flex()
                        .gap_1()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .pt_2()
                        .child(
                            Label::new(format!(
                                "{} — {}",
                                query.operation,
                                status_name(query.status)
                            ))
                            .font_semibold()
                            .id(("suite-query-operation", index * 100 + qindex)),
                        )
                        .child(
                            Label::new(format!(
                                "Count / statistics: {} · first page: {}",
                                seconds(query.median_count_or_statistics_seconds),
                                seconds(query.median_first_page_seconds)
                            ))
                            .id(("suite-query-metrics", index * 100 + qindex)),
                        );
                    if query.status != core::BenchmarkStatus::Valid
                        && let Some(reason) = &query.reason
                    {
                        row = row.child(
                            Label::new(reason.clone())
                                .id(("suite-query-reason", index * 100 + qindex)),
                        );
                    }
                    lane_card = lane_card.child(row);
                }
            }
            lanes = lanes.child(lane_card);
        }
        result
            .child(lanes)
            .child(Label::new(report.methodology.clone()))
            .child(Label::new(format!(
                "Source: {} · SHA-256 {}",
                bytes(Some(report.source_bytes)),
                report.source_sha256
            )))
            .child(Label::new(format!(
                "Canonical logical digest: {}",
                report.canonical_sha256
            )))
            .child(Label::new(format!(
                "Canonical PGN: {}",
                bytes(Some(report.canonical_bytes))
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::{FormatSuiteUi, bytes, grouped, seconds};
    use plybridge_conversion as core;
    #[test]
    fn exact_units_and_missing_values_are_distinct() {
        assert_eq!(grouped(10_000_000), "10,000,000");
        assert_eq!(bytes(Some(0)), "0 B");
        assert_eq!(bytes(None), "Not measured");
        assert_eq!(seconds(None), "Not measured");
        assert_eq!(seconds(Some(0.001)), "1.000 ms");
    }
    #[test]
    fn large_benchmark_requires_explicit_scratch_and_alternative() {
        let mut state = FormatSuiteUi {
            source: Some("source.pgn".into()),
            record_limit: 1_000_000,
            ..Default::default()
        };
        assert!(!state.ready());
        state.scratch_parent = Some("scratch".into());
        assert!(state.ready());
        state.formats = vec![core::Format::Pgn];
        assert!(!state.ready());
    }
}
