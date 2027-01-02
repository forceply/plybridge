//! Dedicated same-corpus format comparison workspace. The core owns every
//! correctness admission, disk guard, timing and result status; the desktop
//! never invents a comparison or implicitly authorizes source data loss.
use super::*;
use gpui_kit::component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
use gpui_kit::component::tag::Tag;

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

fn short_query_name(operation: &str) -> &str {
    match operation {
        "Player (either colour, folded exact name)" => "Player",
        "Year at or after given year" => "Year",
        "Exact position (mainline)" => "Position",
        "Queenless material (both sides, mainline)" => "Material",
        "Player AND exact position" => "Player + position",
        "Opening explorer (first mainline occurrence)" => "Opening explorer",
        _ => operation,
    }
}

fn query_metric(case: Option<&core::FormatSuiteQueryCase>) -> String {
    case.map_or_else(
        || "Unavailable".into(),
        |case| match case.median_count_or_statistics_seconds {
            Some(t)
                if matches!(
                    case.status,
                    core::BenchmarkStatus::Valid | core::BenchmarkStatus::Scoped
                ) && case.membership_sha256.is_some()
                    && t.is_finite()
                    && t >= 0. =>
            {
                if case.status == core::BenchmarkStatus::Scoped {
                    format!("Scoped · {}", seconds(Some(t)))
                } else {
                    seconds(Some(t))
                }
            }
            _ if matches!(
                case.status,
                core::BenchmarkStatus::Valid | core::BenchmarkStatus::Scoped
            ) && case.membership_sha256.is_none() =>
            {
                "Not verified".into()
            }
            _ if case.status == core::BenchmarkStatus::Valid => "Verified · Not measured".into(),
            _ => status_name(case.status).into(),
        },
    )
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
        self.suite_status = if self.suite.source.is_none() {
            "Choose a benchmark PGN."
        } else if self.suite.formats.len() < 2 {
            "Select another format to compare."
        } else if self.suite.record_limit > 100_000 && self.suite.scratch_parent.is_none() {
            "Choose a scratch folder for this scale."
        } else {
            "Ready to compare."
        }
        .into();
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
        self.operation_progress = Default::default();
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

    pub(super) fn render_format_suite(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        pinned: bool,
    ) -> Stateful<Div> {
        let scale = self.scale as f32 / 100.;
        let h = px(44. * scale);
        let busy = self.busy();
        let reveal = &self.focus_reveal;
        let source_button = reveal.wrap(
            Button::new("suite-source")
                .label("Open benchmark PGN…")
                .icon(IconName::FolderOpen)
                .h(h)
                .when(self.suite.source.is_none(), |button| button.primary())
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
                                this.suite_status = "Select an authored PGN source file.".into();
                                cx.notify();
                            }
                        }
                    }
                })),
        );
        let source_card = card(cx)
            .id("suite-source-card")
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .v_flex()
                            .min_w_0()
                            .gap_1()
                            .child(heading("suite-source-heading", "Source PGN"))
                            .child(
                                Label::new(
                                    self.suite
                                        .source
                                        .as_deref()
                                        .map_or_else(|| "No PGN selected".into(), name),
                                )
                                .id("suite-source-name")
                                .font_semibold(),
                            ),
                    )
                    .child(source_button),
            )
            .when(
                self.suite.report.is_none() && self.suite.source.is_none(),
                |card| {
                    card.child(
                        Label::new("Same games in every format. Source stays unchanged.")
                            .id("suite-source-scope"),
                    )
                },
            );
        // At ordinary widths two format tiles per row avoid four giant blank
        // buttons. At enlarged/narrow widths stack without shrinking the text.
        let two_tiles = window.viewport_size().width >= px(740. * scale);
        let mut formats = if two_tiles {
            div().h_flex().flex_wrap().gap_2()
        } else {
            div().v_flex().gap_2()
        };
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
            let visible = match format {
                core::Format::PlyByte => "PlyByte · Compact",
                core::Format::Scid4 => "SCID4",
                core::Format::ChessBase => "ChessBase CBH",
                core::Format::ChessBase2 => "ChessBase 2CBH",
                _ => label,
            };
            formats = formats.child(
                reveal.wrap(
                    Button::new(id)
                        .label(visible)
                        .accessibility_label(label)
                        .icon(if chosen {
                            IconName::Check
                        } else {
                            IconName::Square
                        })
                        .h(h)
                        .w(relative(if two_tiles { 0.48 } else { 1.0 }))
                        .text_base()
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
            .child(heading("suite-formats-heading", "Formats"))
            .child(
                Label::new("PGN baseline · always included")
                    .id("suite-baseline")
                    .font_semibold(),
            )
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
            .child(heading("suite-settings-heading", "Scale and resources"))
            .child(sizes)
            .child(
                Label::new(format!(
                    "{} GiB scratch limit · {}",
                    self.suite.budget_gib,
                    repeat_label(self.suite.runs)
                ))
                .font_semibold(),
            )
            .when(needs_folder, |settings| {
                settings.child(Label::new("Scratch folder required at this scale."))
            })
            .when_some(self.suite.scratch_parent.as_deref(), |settings, path| {
                settings.child(Label::new(format!("Scratch: {}", name(path))))
            })
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        reveal.wrap(
                            Button::new("suite-scratch")
                                .label("Choose scratch folder…")
                                .icon(IconName::FolderOpen)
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
                                .icon(IconName::Settings2)
                                .aria_expanded(self.suite.show_advanced)
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.suite.show_advanced = !this.suite.show_advanced;
                                    cx.notify();
                                })),
                        ),
                    ),
            );
        if self.suite.show_advanced {
            settings = settings.child(Label::new(
                self.suite.scratch_parent.as_deref().map_or_else(
                    || "Scratch: system temporary folder".into(),
                    |path| format!("Scratch: {}", path.display()),
                ),
            ));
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
        let settings = settings.when(!pinned, |settings| {
            settings.child(self.render_suite_action(cx, false))
        });
        // Keep a coherent, responsive main workspace with a compact settings
        // inspector. Actual results replace setup; source and formats stay
        // discoverable; the primary action has one identity.
        let mut content = div()
            .id("suite-workspace")
            .v_flex()
            .gap_3()
            .when(self.suite.report.is_none(), |content| {
                content.child(
                    Label::new("Compare database formats")
                        .id("suite-page-heading")
                        .text_xl()
                        .line_height(rems(1.6))
                        .font_semibold(),
                )
            })
            .child(source_card);
        if let Some(report) = &self.suite.report {
            content = content.child(self.render_format_report(report, window, cx));
        } else {
            let pair = if window.viewport_size().width >= px(960. * scale) {
                div()
                    .h_flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .flex_basis(relative(0.52))
                            .child(format_card),
                    )
                    .child(div().min_w_0().flex_1().child(settings))
            } else {
                div().v_flex().gap_3().child(format_card).child(settings)
            };
            content = content.child(pair);
        }
        content
    }

    pub(super) fn render_suite_action(
        &self,
        cx: &mut Context<Self>,
        pinned: bool,
    ) -> Stateful<Div> {
        let scale = self.scale as f32 / 100.;
        let busy = self.busy();
        let action = if busy {
            Button::new("suite-operation")
                .label(if self.operation_progress.cancelling() {
                    "Cancelling…"
                } else {
                    "Cancel format benchmark"
                })
                .disabled(self.operation_progress.cancelling())
                .icon(IconName::Square)
                .h(px(if pinned { 48. * scale } else { 56. * scale }))
                .track_focus(&self.suite_operation_focus)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.request_cancel(cx);
                }))
        } else {
            Button::new("suite-operation")
                .label("Start format benchmark")
                .icon(IconName::Play)
                .h(px(if pinned { 48. * scale } else { 56. * scale }))
                .primary()
                .track_focus(&self.suite_operation_focus)
                .disabled(!self.suite.ready())
                .on_click(cx.listener(|this, _, w, cx| this.start_format_suite(w, cx)))
        };
        let action = action.w_full();
        let mut action_card = div()
            .id("suite-action-card")
            .v_flex()
            .gap_2()
            .w_full()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .when(pinned, |card| card.px_4().py_2().bg(cx.theme().background))
            .when(!pinned, |card| card.pt_3())
            .child(if pinned {
                // Already visible outside the scroll region. Do not let
                // focusing this control scroll the separate settings pane.
                action.into_any_element()
            } else {
                self.focus_reveal.wrap(action).into_any_element()
            })
            .child(
                LiveRegion::new("format-suite-status", self.suite_status.clone()).font_semibold(),
            );
        if busy {
            action_card = action_card.child(
                self.operation_bar("suite-progress", "Format benchmark phase progress")
                    .w_full(),
            );
        }
        action_card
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
                LiveRegion::new(
                    "format-suite-status",
                    format!("Same corpus: {selected} games · requested up to {requested}"),
                )
                .font_semibold(),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Tag::secondary().outline().text_base().child(
                            Label::new(if report.source_exhausted {
                                "Selected all available games."
                            } else {
                                "Selected the requested prefix."
                            })
                            .id("suite-corpus-scope"),
                        ),
                    )
                    .child(semantic_badge(
                        if report.source_unchanged {
                            BadgeTone::Success
                        } else {
                            BadgeTone::Danger
                        },
                        self.dark,
                        true,
                        Label::new(if report.source_unchanged {
                            "Source unchanged."
                        } else {
                            "Source changed — results are not ranked."
                        })
                        .id("suite-corpus-integrity"),
                    ))
                    .child(semantic_badge(
                        if report.scratch_cleaned {
                            BadgeTone::Success
                        } else {
                            BadgeTone::Danger
                        },
                        self.dark,
                        true,
                        Label::new(if report.scratch_cleaned {
                            "Temporary benchmark files removed."
                        } else {
                            "Scratch cleanup incomplete — results are not ranked."
                        })
                        .id("suite-scratch-integrity"),
                    )),
            );
        if let Some(warning) = &report.scratch_cleanup_warning {
            result = result.child(Label::new(warning.clone()).id("suite-scratch-warning"));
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
        let scale = self.scale as f32 / 100.;
        let wide_summary = window.viewport_size().width >= px(1100. * scale);
        let mut summary = div().id("suite-comparison-summary").v_flex().gap_2();
        let mut body = TableBody::new();
        let mut rejected = div().id("suite-summary-rejections").v_flex().gap_1();
        let mut has_rejected = false;
        for (index, lane) in report.lanes.iter().enumerate() {
            let format = Label::new(format!(
                "{} — {}",
                format_name(lane.format),
                status_name(lane.status)
            ))
            .font_semibold()
            .min_w_0()
            .whitespace_normal()
            .id(("suite-summary-format", index));
            let format = semantic_badge(benchmark_tone(lane.status), self.dark, true, format)
                .self_start()
                .max_w(relative(1.))
                .min_w_0();
            let storage = Label::new(if wide_summary {
                bytes(lane.storage_bytes)
            } else {
                format!("Storage: {}", bytes(lane.storage_bytes))
            })
            .id(("suite-summary-storage", index));
            let build = Label::new(if lane.format == core::Format::Pgn {
                if wide_summary {
                    "Baseline".into()
                } else {
                    "Build: shared PGN".into()
                }
            } else if wide_summary {
                seconds(lane.build_seconds)
            } else {
                format!("Build: {}", seconds(lane.build_seconds))
            })
            .id(("suite-summary-build", index));
            let mut read = if lane.status == core::BenchmarkStatus::Valid
                && lane.read_status == core::BenchmarkStatus::Valid
            {
                if wide_summary {
                    seconds(lane.read_median_seconds)
                } else {
                    format!("Full read: {}", seconds(lane.read_median_seconds))
                }
            } else {
                format!(
                    "{}{}: {}",
                    if wide_summary { "" } else { "Full read — " },
                    status_name(lane.read_status),
                    seconds(lane.read_median_seconds)
                )
            };
            if report.source_unchanged
                && lane.read_status == core::BenchmarkStatus::Valid
                && let Some(rate) = lane.read_records_per_second
                && rate.is_finite()
                && rate >= 0.
            {
                // The actual 1160px table showed adjoining labels bleeding
                // into each other. Use separate lines in table cells, never
                // constrain the user's readable font to force a single line.
                read.push_str(&format!(
                    "{}{} games/s",
                    if wide_summary { "\n" } else { " · " },
                    grouped(rate.round() as u64)
                ));
            }
            let read = Label::new(read)
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .id(("suite-summary-read", index));
            let relative = if comparable(lane)
                && let (Some(best), Some(time)) = (best_read, lane.read_median_seconds)
                && time.is_finite()
                && time > 0.
            {
                presentation::relative_read_time(time, best, wide_summary)
            } else {
                "Not ranked".into()
            };
            let ranking = Label::new(relative)
                .font_semibold()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .id(("suite-summary-relative", index));
            // Keep actual format outcomes together, with an ordinary accessible
            // data table on wide screens and larger labeled rows at narrow/200%.
            let mut identity = div().v_flex().gap_1().w_full().min_w_0().child(format);
            if lane.format == core::Format::PlyByte {
                identity = identity.child(
                    Label::new("Compact storage profile").id(("suite-summary-profile", index)),
                );
            }
            let reason = if lane.status != core::BenchmarkStatus::Valid
                || lane.read_status != core::BenchmarkStatus::Valid
            {
                lane.reason.as_ref().or(lane.read_reason.as_ref())
            } else {
                None
            };
            if wide_summary {
                body = body.child(
                    TableRow::new()
                        .id(("suite-summary-row", index))
                        .child(TableCell::new().col_span(2).child(identity))
                        .child(TableCell::new().child(storage))
                        .child(TableCell::new().child(build))
                        .child(TableCell::new().col_span(2).child(read))
                        .child(TableCell::new().col_span(2).child(ranking)),
                );
                if let Some(reason) = reason {
                    has_rejected = true;
                    rejected = rejected.child(
                        Label::new(format!("{}: {reason}", format_name(lane.format)))
                            .id(("suite-summary-reason", index)),
                    );
                }
            } else {
                let mut row = div()
                    .id(("suite-summary-row", index))
                    .v_flex()
                    .gap_1()
                    .p_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(identity)
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_3()
                            .child(storage)
                            .child(build),
                    )
                    .child(read)
                    .child(ranking);
                if let Some(reason) = reason {
                    row = row.child(Label::new(reason.clone()).id(("suite-summary-reason", index)));
                }
                summary = summary.child(row);
            }
        }
        if wide_summary {
            let heads = TableRow::new().children(
                [
                    ("Format / status", 2usize),
                    ("Storage", 1),
                    ("Build", 1),
                    ("Full read", 2),
                    ("Time vs fastest", 2),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (text, span))| {
                    TableHead::new().col_span(span).child(
                        Label::new(text)
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .id(("suite-summary-header", i)),
                    )
                }),
            );
            summary = summary.child(
                div()
                    .id("suite-summary-table-container")
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .overflow_hidden()
                    .child(
                        Table::new()
                            .accessibility_label("Format comparison summary table")
                            .text_base()
                            .child(TableHeader::new().child(heads))
                            .child(body),
                    ),
            );
            if has_rejected {
                summary = summary.child(rejected);
            }
        }
        result = result
            .child(summary)
            .child(
                Label::new("Fresh handles · cache may be warm · measured medians")
                    .id("suite-read-scope"),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        self.focus_reveal.wrap(
                            Button::new("suite-evidence")
                                .icon(IconName::Info)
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
                                .icon(IconName::FileText)
                                .primary()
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
                    )
                    .child(
                        self.focus_reveal.wrap(
                            Button::new("suite-change-settings")
                                .label("Change settings")
                                .icon(IconName::Settings2)
                                .h(px(44. * scale))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.suite_changed(cx);
                                    this.focus_reveal.scroll.set_offset(point(px(0.), px(0.)));
                                    this.suite_source_focus.focus(w, cx);
                                })),
                        ),
                    )
                    .child(
                        self.focus_reveal.wrap(
                            Button::new("suite-operation")
                                .label("Run again")
                                .icon(IconName::RefreshCw)
                                .h(px(44. * scale))
                                .track_focus(&self.suite_operation_focus)
                                .disabled(!self.suite.ready())
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.start_format_suite(w, cx)),
                                ),
                        ),
                    ),
            );
        if let Some(message) = &self.suite.receipt_status {
            result = result
                .child(LiveRegion::new("suite-receipt-status", message.clone()).font_semibold());
        }
        let mut query_overview = div()
            .id("suite-query-overview")
            .v_flex()
            .gap_2()
            .child(heading("suite-query-overview-heading", "Query results"))
            .child(
                Label::new("Queries — independently timed; not ranked. Times without a status are verified count/statistics medians. Scoped = limited verified work.")
                    .id("suite-query-scope"),
            );
        if let Some(first) = report.lanes.first() {
            if wide_summary {
                let mut heads = TableRow::new().child(
                    TableHead::new().col_span(2).child(
                        Label::new("Query")
                            .id("suite-query-overview-header")
                            .font_semibold(),
                    ),
                );
                for (index, lane) in report.lanes.iter().enumerate() {
                    heads = heads.child(
                        TableHead::new().child(
                            Label::new(format_name(lane.format))
                                .id(("suite-query-overview-lane", index))
                                .font_semibold(),
                        ),
                    );
                }
                let mut rows = TableBody::new();
                for (qindex, query) in first.query_cases.iter().enumerate() {
                    let mut row = TableRow::new()
                        .id(("suite-query-overview-row", qindex))
                        .child(
                            TableCell::new().col_span(2).child(
                                Label::new(short_query_name(&query.operation))
                                    .id(("suite-query-overview-name", qindex))
                                    .font_semibold(),
                            ),
                        );
                    for (index, lane) in report.lanes.iter().enumerate() {
                        let observation = lane
                            .query_cases
                            .iter()
                            .find(|case| case.operation == query.operation);
                        row = row.child(
                            TableCell::new().child(
                                Label::new(query_metric(observation))
                                    .w_full()
                                    .py_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .id(("suite-query-overview-cell", qindex * 100 + index)),
                            ),
                        );
                    }
                    rows = rows.child(row);
                }
                query_overview = query_overview.child(
                    div()
                        .id("suite-query-table-container")
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded_md()
                        .overflow_hidden()
                        .child(
                            Table::new()
                                .accessibility_label("Independently timed query results")
                                .text_base()
                                .child(
                                    TableHeader::new()
                                        .text_color(cx.theme().foreground)
                                        .child(heads),
                                )
                                .child(rows),
                        ),
                );
            } else {
                for (qindex, query) in first.query_cases.iter().enumerate() {
                    let mut row = div()
                        .id(("suite-query-overview-row", qindex))
                        .v_flex()
                        .gap_1()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .py_2()
                        .child(
                            Label::new(short_query_name(&query.operation))
                                .font_semibold()
                                .id(("suite-query-overview-name", qindex)),
                        );
                    for (index, lane) in report.lanes.iter().enumerate() {
                        let observation = lane
                            .query_cases
                            .iter()
                            .find(|case| case.operation == query.operation);
                        row = row.child(
                            Label::new(format!(
                                "{} · {}",
                                format_name(lane.format),
                                query_metric(observation)
                            ))
                            .id(("suite-query-overview-cell", qindex * 100 + index)),
                        );
                    }
                    query_overview = query_overview.child(row);
                }
            }
        }
        result = result.child(query_overview);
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
            .child(
                Label::new(format!(
                    "Shared PGN preparation: {} · scratch limit {} · reserve {}",
                    seconds(Some(report.canonicalization_seconds)),
                    bytes(Some(report.scratch_budget_bytes)),
                    bytes(Some(report.scratch_reserve_bytes))
                ))
                .id("suite-technical-preparation"),
            )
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
    use super::{FormatSuiteUi, bytes, grouped, query_metric, seconds, short_query_name};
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
    fn compact_query_metrics_never_display_unadmitted_timing() {
        let mut case = core::FormatSuiteQueryCase {
            operation: "Opening explorer (first mainline occurrence)".into(),
            status: core::BenchmarkStatus::Valid,
            reason: None,
            membership_sha256: Some("verified".into()),
            explorer_sha256: Some("verified".into()),
            median_count_or_statistics_seconds: Some(0.001),
            median_first_page_seconds: None,
        };
        assert_eq!(short_query_name(&case.operation), "Opening explorer");
        assert_eq!(query_metric(Some(&case)), "1.000 ms");
        case.status = core::BenchmarkStatus::Scoped;
        assert_eq!(query_metric(Some(&case)), "Scoped · 1.000 ms");
        for status in [
            core::BenchmarkStatus::Invalid,
            core::BenchmarkStatus::Unavailable,
        ] {
            case.status = status;
            assert!(!query_metric(Some(&case)).contains(" ms"));
        }
        case.status = core::BenchmarkStatus::Valid;
        case.median_count_or_statistics_seconds = Some(f64::NAN);
        assert_eq!(query_metric(Some(&case)), "Verified · Not measured");
        case.membership_sha256 = None;
        case.median_count_or_statistics_seconds = Some(0.001);
        assert_eq!(query_metric(Some(&case)), "Not verified");
        case.status = core::BenchmarkStatus::Scoped;
        assert_eq!(query_metric(Some(&case)), "Not verified");
        assert_eq!(query_metric(None), "Unavailable");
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
