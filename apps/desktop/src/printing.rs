//! Snapshot preparation and Windows print UI. Never applies a saved receipt.
use crate::*;
use gpui::component::{
    ActiveTheme, Selectable, Sizable, StyledExt, WindowExt,
    button::{Button, ButtonVariants},
    dialog::DialogFooter,
    input::Input,
};
use pdf_application::{
    ExactRenderRequest, PdfInspector,
    export::{
        AtomicOutput, ExportControl, ExportError, ExportPhase, ExportPlan, ExportScope,
        OutputTransaction,
    },
    png::{PngDpi, PngWriter, dimensions},
    printing::{
        BindingEdge, DuplexMode, PrintLayout, PrintOptions, PrintPlan, PrintSide, SheetFace,
        SignatureSize,
    },
};
use std::sync::atomic::Ordering;

#[derive(Clone)]
pub(super) struct PrintDialog {
    snapshot: ExportPlan,
    range: Entity<InputState>,
    current: usize,
    options: PrintOptions,
    error: Option<String>,
}

fn option_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    selected: bool,
) -> Button {
    let button = Button::new(id).small().label(label);
    if selected {
        button.primary().selected(true)
    } else {
        button.outline()
    }
}

fn duplex_wire_name(mode: DuplexMode) -> &'static str {
    match mode {
        DuplexMode::OneSided => "one_sided",
        DuplexMode::AutoLongEdge => "auto_long_edge",
        DuplexMode::AutoShortEdge => "auto_short_edge",
        DuplexMode::ManualGuided => "manual_guided",
        DuplexMode::FrontOnly => "front_only",
        DuplexMode::BackOnly => "back_only",
    }
}

fn side_to_json(side: PrintSide) -> serde_json::Value {
    serde_json::json!({
        "sheet": side.sheet,
        "signature": side.signature,
        "face": match side.face {
            SheetFace::Front => "front",
            SheetFace::Back => "back",
        },
        "left": side.left,
        "right": side.right,
    })
}

fn format_print_summary(plan: &PrintPlan) -> String {
    let summary = plan.summary();
    let mode_text = match plan.options.layout {
        PrintLayout::Standard => match plan.options.duplex {
            DuplexMode::OneSided => "Standar satu sisi".to_owned(),
            DuplexMode::AutoLongEdge => "Bolak-balik otomatis (tepi panjang)".to_owned(),
            DuplexMode::AutoShortEdge => "Bolak-balik otomatis (tepi pendek)".to_owned(),
            DuplexMode::ManualGuided => format!(
                "Manual terpandu ({} sisi depan → balik → {} sisi belakang)",
                summary.pass1_sides, summary.pass2_sides
            ),
            DuplexMode::FrontOnly => {
                format!("Halaman ganjil/depan saja ({} sisi)", summary.pass1_sides)
            }
            DuplexMode::BackOnly => {
                format!("Halaman genap/belakang saja ({} sisi)", summary.pass1_sides)
            }
        },
        PrintLayout::Booklet => {
            let bundle = if summary.signature_count > 1 {
                format!(", {} bundel jilid", summary.signature_count)
            } else {
                String::new()
            };
            let blanks = if summary.blank_slots > 0 {
                format!(", {} slot kosong", summary.blank_slots)
            } else {
                String::new()
            };
            let duplex_label = match plan.options.duplex {
                DuplexMode::AutoShortEdge => "Auto tepi pendek".to_owned(),
                DuplexMode::AutoLongEdge => "Auto tepi panjang".to_owned(),
                DuplexMode::ManualGuided => format!(
                    "Manual terpandu ({} depan → balik → {} belakang)",
                    summary.pass1_sides, summary.pass2_sides
                ),
                DuplexMode::FrontOnly => {
                    format!("Sisi depan saja ({} lembar)", summary.pass1_sides)
                }
                DuplexMode::BackOnly => {
                    format!("Sisi belakang saja ({} lembar)", summary.pass1_sides)
                }
                DuplexMode::OneSided => "Auto tepi pendek".to_owned(),
            };
            format!("Booklet ({duplex_label}{bundle}{blanks})")
        }
    };
    let gutter = if plan.options.gutter_mm > 0.0 {
        format!(" · Margin jilid {:.0} mm", plan.options.gutter_mm)
    } else {
        String::new()
    };
    format!(
        "{} halaman → {} lembar kertas · {}{}",
        summary.source_pages, summary.physical_sheets, mode_text, gutter
    )
}

impl DocumentSession {
    pub(super) fn show_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = usize::from(self.navigation.current);
        if let Some(owner) = &self.document_owner {
            let _ = owner.update(cx, |s, cx| s.show_print_at(current, window, cx));
            return;
        }
        self.show_print_at(current, window, cx);
    }

    fn show_print_at(&mut self, current: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.edits_locked()
            || self.opening
            || self.resources.export_owner.load(Ordering::SeqCst) != 0
        {
            return;
        }
        let snapshot = self
            .workspace
            .as_ref()
            .and_then(|w| ExportPlan::capture(&w, self.workspace_instance, ExportScope::All).ok());
        let Some(snapshot) = snapshot else {
            return;
        };
        let range = cx
            .new(|cx| InputState::new(window, cx).placeholder("Semua halaman, atau contoh: 1-3,5"));
        cx.subscribe_in(&range, window, |s, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(ui) = &mut s.print_dialog {
                    ui.error = None;
                }
                window.refresh();
                cx.notify();
            }
        })
        .detach();
        self.print_dialog = Some(PrintDialog {
            snapshot,
            range,
            current,
            options: PrintOptions::default(),
            error: None,
        });
        self.close_annotation_popups(cx);
        self.error_popup = true;
        self.resources
            .modal_owner
            .store(self.tab_id.0, Ordering::SeqCst);
        let weak = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let Some(ui) = weak
                .read_with(cx, |s, _| s.print_dialog.clone())
                .ok()
                .flatten()
            else {
                return dialog;
            };
            let colors = cx.theme().colors;
            let opts = ui.options;
            let is_booklet = opts.layout == PrintLayout::Booklet;
            let show_reverse = matches!(opts.duplex, DuplexMode::ManualGuided | DuplexMode::BackOnly);
            let range_text = ui.range.read(cx).value().to_string();
            let preview_summary = PrintPlan::with_options(ui.snapshot.clone(), &range_text, opts)
                .map(|p| format_print_summary(&p))
                .ok();

            let all = weak.clone();
            let current_btn = weak.clone();
            let start = weak.clone();
            let close = weak.clone();

            let set_layout_std = weak.clone();
            let set_layout_book = weak.clone();
            let set_bind_left = weak.clone();
            let set_bind_right = weak.clone();
            let toggle_reverse = weak.clone();
            let toggle_fold = weak.clone();

            let duplex_choices: Vec<(&'static str, &'static str, DuplexMode)> = if is_booklet {
                vec![
                    ("duplex-auto-short", "Otomatis (Tepi Pendek)", DuplexMode::AutoShortEdge),
                    ("duplex-auto-long", "Otomatis (Tepi Panjang)", DuplexMode::AutoLongEdge),
                    ("duplex-manual", "Manual Terpandu", DuplexMode::ManualGuided),
                    ("duplex-front", "Sisi Depan saja", DuplexMode::FrontOnly),
                    ("duplex-back", "Sisi Belakang saja", DuplexMode::BackOnly),
                ]
            } else {
                vec![
                    ("duplex-one", "Satu sisi", DuplexMode::OneSided),
                    ("duplex-auto-long", "Otomatis (Tepi Panjang)", DuplexMode::AutoLongEdge),
                    ("duplex-auto-short", "Otomatis (Tepi Pendek)", DuplexMode::AutoShortEdge),
                    ("duplex-manual", "Manual Terpandu", DuplexMode::ManualGuided),
                    ("duplex-front", "Ganjil (Depan) saja", DuplexMode::FrontOnly),
                    ("duplex-back", "Genap (Belakang) saja", DuplexMode::BackOnly),
                ]
            };

            let mut duplex_row = gpui::div().flex().flex_wrap().gap_1p5();
            for (id, label, mode) in duplex_choices {
                let target = weak.clone();
                duplex_row = duplex_row.child(
                    option_button(id, label, opts.duplex == mode).on_click(
                        move |_, window, cx| {
                            let _ = target.update(cx, |s, _| {
                                if let Some(ui) = &mut s.print_dialog {
                                    ui.options.duplex = mode;
                                    ui.error = None;
                                }
                                window.refresh();
                            });
                        },
                    ),
                );
            }

            let mut gutter_row = gpui::div().flex().flex_wrap().gap_1p5();
            for (id, label, mm) in [
                ("gutter-0", "0 mm", 0.0_f32),
                ("gutter-5", "5 mm", 5.0_f32),
                ("gutter-8", "8 mm", 8.0_f32),
                ("gutter-12", "12 mm", 12.0_f32),
            ] {
                let target = weak.clone();
                let active = (opts.gutter_mm - mm).abs() < 0.05;
                gutter_row = gutter_row.child(
                    option_button(id, label, active).on_click(move |_, window, cx| {
                        let _ = target.update(cx, |s, _| {
                            if let Some(ui) = &mut s.print_dialog {
                                ui.options.gutter_mm = mm;
                                ui.error = None;
                            }
                            window.refresh();
                        });
                    }),
                );
            }

            let mut sig_row = gpui::div().flex().flex_wrap().gap_1p5();
            for (id, label, sig) in [
                ("sig-whole", "Satu tumpukan", SignatureSize::WholeDocument),
                ("sig-16", "Per 16 hal (4 lbr)", SignatureSize::Sheets(4)),
                ("sig-32", "Per 32 hal (8 lbr)", SignatureSize::Sheets(8)),
                ("sig-64", "Per 64 hal (16 lbr)", SignatureSize::Sheets(16)),
            ] {
                let target = weak.clone();
                sig_row = sig_row.child(
                    option_button(id, label, opts.signature == sig).on_click(
                        move |_, window, cx| {
                            let _ = target.update(cx, |s, _| {
                                if let Some(ui) = &mut s.print_dialog {
                                    ui.options.signature = sig;
                                    ui.error = None;
                                }
                                window.refresh();
                            });
                        },
                    ),
                );
            }

            let mut body = gpui::div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    gpui::div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(gpui::div().text_xs().font_semibold().text_color(colors.muted_foreground).child("Rentang halaman"))
                        .child(
                            gpui::div()
                                .flex()
                                .gap_2()
                                .child(Button::new("print-all").small().outline().label("Semua halaman").on_click(
                                    move |_, window, cx| {
                                        let _ = all.update(cx, |s, cx| {
                                            if let Some(ui) = &s.print_dialog {
                                                ui.range.update(cx, |i, cx| i.set_value("", window, cx));
                                            }
                                            window.refresh();
                                        });
                                    },
                                ))
                                .child(Button::new("print-current").small().outline().label("Halaman ini").on_click(
                                    move |_, window, cx| {
                                        let _ = current_btn.update(cx, |s, cx| {
                                            if let Some(ui) = &s.print_dialog {
                                                ui.range.update(cx, |i, cx| {
                                                    i.set_value((ui.current + 1).to_string(), window, cx)
                                                });
                                            }
                                            window.refresh();
                                        });
                                    },
                                )),
                        )
                        .child(Input::new(&ui.range).aria_label("Rentang halaman cetak").w_full()),
                )
                .child(
                    gpui::div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(gpui::div().text_xs().font_semibold().text_color(colors.muted_foreground).child("Tata letak cetak"))
                        .child(
                            gpui::div()
                                .flex()
                                .flex_wrap()
                                .gap_1p5()
                                .child(
                                    option_button("layout-standard", "Standar (1 hal/sisi)", !is_booklet).on_click(
                                        move |_, window, cx| {
                                            let _ = set_layout_std.update(cx, |s, _| {
                                                if let Some(ui) = &mut s.print_dialog {
                                                    ui.options.layout = PrintLayout::Standard;
                                                    if ui.options.duplex == DuplexMode::AutoShortEdge {
                                                        ui.options.duplex = DuplexMode::AutoLongEdge;
                                                    }
                                                    ui.error = None;
                                                }
                                                window.refresh();
                                            });
                                        },
                                    ),
                                )
                                .child(
                                    option_button(
                                        "layout-booklet",
                                        "Booklet (Buku lipat tengah, 2 hal/sisi)",
                                        is_booklet,
                                    )
                                    .on_click(move |_, window, cx| {
                                        let _ = set_layout_book.update(cx, |s, _| {
                                            if let Some(ui) = &mut s.print_dialog {
                                                ui.options.layout = PrintLayout::Booklet;
                                                if matches!(
                                                    ui.options.duplex,
                                                    DuplexMode::OneSided | DuplexMode::AutoLongEdge
                                                ) {
                                                    ui.options.duplex = DuplexMode::AutoShortEdge;
                                                }
                                                ui.error = None;
                                            }
                                            window.refresh();
                                        });
                                    }),
                                ),
                        ),
                )
                .child(
                    gpui::div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(gpui::div().text_xs().font_semibold().text_color(colors.muted_foreground).child("Mode bolak-balik (Duplex)"))
                        .child(duplex_row),
                );

            if is_booklet {
                body = body.child(
                    gpui::div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(gpui::div().text_xs().font_semibold().text_color(colors.muted_foreground).child("Bundel jilid (Signature untuk buku tebal)"))
                        .child(sig_row),
                );
            }

            if is_booklet || opts.duplex != DuplexMode::OneSided {
                body = body.child(
                    gpui::div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .child(
                            gpui::div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(gpui::div().text_xs().font_semibold().text_color(colors.muted_foreground).child("Arah jilid"))
                                .child(
                                    gpui::div()
                                        .flex()
                                        .gap_1p5()
                                        .child(
                                            option_button("bind-left", "Jilid Kiri", opts.binding == BindingEdge::Left)
                                                .on_click(move |_, window, cx| {
                                                    let _ = set_bind_left.update(cx, |s, _| {
                                                        if let Some(ui) = &mut s.print_dialog {
                                                            ui.options.binding = BindingEdge::Left;
                                                        }
                                                        window.refresh();
                                                    });
                                                }),
                                        )
                                        .child(
                                            option_button("bind-right", "Jilid Kanan", opts.binding == BindingEdge::Right)
                                                .on_click(move |_, window, cx| {
                                                    let _ = set_bind_right.update(cx, |s, _| {
                                                        if let Some(ui) = &mut s.print_dialog {
                                                            ui.options.binding = BindingEdge::Right;
                                                        }
                                                        window.refresh();
                                                    });
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            gpui::div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(gpui::div().text_xs().font_semibold().text_color(colors.muted_foreground).child("Margin jilid (Gutter)"))
                                .child(gutter_row),
                        ),
                );
            }

            if show_reverse || is_booklet {
                let mut extras = gpui::div().flex().flex_wrap().gap_1p5();
                if show_reverse {
                    extras = extras.child(
                        option_button(
                            "toggle-reverse-back",
                            if opts.reverse_back_pass {
                                "Urutan sisi belakang: Terbalik (akhir→1, baki laser)"
                            } else {
                                "Urutan sisi belakang: Normal (1→akhir, standar inkjet)"
                            },
                            opts.reverse_back_pass,
                        )
                        .on_click(move |_, window, cx| {
                            let _ = toggle_reverse.update(cx, |s, _| {
                                if let Some(ui) = &mut s.print_dialog {
                                    ui.options.reverse_back_pass = !ui.options.reverse_back_pass;
                                }
                                window.refresh();
                            });
                        }),
                    );
                }
                if is_booklet {
                    extras = extras.child(
                        option_button(
                            "toggle-fold-guide",
                            if opts.fold_guide {
                                "Garis lipatan cetak: Aktif"
                            } else {
                                "Garis lipatan cetak: Nonaktif"
                            },
                            opts.fold_guide,
                        )
                        .on_click(move |_, window, cx| {
                            let _ = toggle_fold.update(cx, |s, _| {
                                if let Some(ui) = &mut s.print_dialog {
                                    ui.options.fold_guide = !ui.options.fold_guide;
                                }
                                window.refresh();
                            });
                        }),
                    );
                }
                body = body.child(extras);
            }

            if let Some(summary) = preview_summary {
                body = body.child(
                    gpui::div()
                        .id("print-summary")
                        .p_2()
                        .rounded(px(6.))
                        .bg(colors.secondary)
                        .text_xs()
                        .text_color(colors.foreground)
                        .child(summary),
                );
            }

            if let Some(error) = ui.error {
                body = body.child(
                    gpui::div()
                        .text_xs()
                        .text_color(colors.danger)
                        .child(error),
                );
            }

            dialog
                .title("Cetak PDF")
                .description("Cetak susunan halaman saat ini beserta anotasi dan tanda tangan. Printer, kertas, orientasi, salinan dan skala dipilih di pratinjau berikutnya. Kualitas raster 150 DPI.")
                .centered()
                .width(px(640.))
                .child(body)
                .footer(
                    DialogFooter::new().child(
                        Button::new("print-preview")
                            .primary()
                            .label("Pratinjau cetak")
                            .on_click(move |_, window, cx| {
                                let _ = start.update(cx, |s, cx| s.start_print(window, cx));
                            }),
                    ),
                )
                .on_close(move |_, _, cx| {
                    let _ = close.update(cx, |s, cx| {
                        s.print_dialog = None;
                        s.clear_modal();
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }

    fn start_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ui) = self.print_dialog.clone() else {
            return;
        };
        let plan =
            match PrintPlan::with_options(ui.snapshot, &ui.range.read(cx).value(), ui.options) {
                Ok(p) => p,
                Err(_) => {
                    if let Some(ui) = &mut self.print_dialog {
                        ui.error = Some(
                            "Rentang tidak valid. Gunakan nomor halaman, misalnya 1-3,5.".into(),
                        );
                    }
                    window.refresh();
                    cx.notify();
                    return;
                }
            };
        if plan.expected_virtual_pdf_pages() == 0 {
            if let Some(ui) = &mut self.print_dialog {
                ui.error = Some(
                    "Tidak ada sisi yang dicetak untuk pilihan ini (misalnya halaman genap pada dokumen 1 halaman)."
                        .into(),
                );
            }
            window.refresh();
            cx.notify();
            return;
        }
        window.close_dialog(cx);
        self.print_dialog = None;
        self.clear_modal();
        let control = ExportControl::with_budget(std::time::Duration::from_secs(1800));
        self.start_export_job(control.clone(), cx);
        self.export.printing = true;
        self.export.pages = plan.indices.len();
        self.export.png_total = plan.indices.len();
        let renderer = self.renderer.clone();
        let progress = self.export.png_done.clone();
        cx.spawn(async move |this, cx| {
            let render = renderer.clone();
            let task_control = control.clone();
            let captured = plan.clone();
            let task = cx.background_executor().spawn(async move {
                let dir = prepare_print(&captured, &render, &task_control, |done| {
                    progress.store(done, Ordering::SeqCst);
                })?;
                let status = pdf_platform::printing::show(
                    dir.path(),
                    include_str!("../resources/print-helper.ps1"),
                    &task_control,
                )?;
                Ok::<_, ExportError>((dir, status))
            });
            let result = task.await;
            let result = match result {
                Ok((dir, status)) if status == "pdf" => {
                    let parent = plan.snapshot.sources()[0]
                        .path
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("."))
                        .to_path_buf();
                    let default_name = if plan.options.layout == PrintLayout::Booklet {
                        "Origo-booklet.pdf"
                    } else {
                        "Origo-cetak.pdf"
                    };
                    let picker = this.update(cx, |_, cx| {
                        cx.prompt_for_new_path(&parent, Some(default_name))
                    });
                    let destination = match picker {
                        Ok(picker) => match picker.await {
                            Ok(Ok(Some(p))) => Some(p),
                            _ => None,
                        },
                        Err(_) => None,
                    };
                    if let Some(destination) = destination {
                        let task_control = control.clone();
                        let snapshot = plan.snapshot.clone();
                        let count = plan.expected_virtual_pdf_pages();
                        cx.background_executor()
                            .spawn(async move {
                                publish_print_pdf(
                                    &dir.path().join("output.pdf"),
                                    &destination,
                                    &snapshot,
                                    count,
                                    &renderer,
                                    &task_control,
                                )
                            })
                            .await
                            .map(|_| "PDF hasil cetak disimpan ke file baru.".to_string())
                    } else {
                        Err(ExportError::Cancelled)
                    }
                }
                Ok((_dir, _)) => Ok("Dikirim ke antrean printer.".into()),
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |s, cx| {
                s.resources.export_owner.store(0, Ordering::SeqCst);
                s.export.running = false;
                s.export.printing = false;
                s.export.control = None;
                s.export.completed += 1;
                let success = result.is_ok();
                s.export.success = success;
                match result {
                    Ok(message) => s.export.notice = Some(message),
                    Err(ExportError::Cancelled) => {
                        s.export.notice = Some(
                            "Cetak dibatalkan. Halaman yang sudah dikirim mungkin tetap tercetak."
                                .into(),
                        )
                    }
                    Err(error) => s.show_error_popup("Cetak belum selesai", error.to_string(), cx),
                }
                s.transition_export_finished(success, false, cx);
                s.report(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

pub(super) fn prepare_print(
    plan: &PrintPlan,
    renderer: &PdfiumRenderer,
    control: &ExportControl,
    mut progress: impl FnMut(usize),
) -> Result<tempfile::TempDir, ExportError> {
    let dir = tempfile::tempdir().map_err(|_| ExportError::Io)?;
    let mut pages = Vec::new();
    let mut remaining = 512 * 1024 * 1024;
    control.set_phase(ExportPhase::Writing);
    for (position, index) in plan.indices.iter().enumerate() {
        control.checkpoint()?;
        let page = &plan.snapshot.pages()[*index];
        let source = plan
            .snapshot
            .sources()
            .iter()
            .find(|s| s.id == page.entry.source_id)
            .ok_or(ExportError::InvalidPlan)?;
        let (width, height) =
            dimensions(page.geometry, PngDpi::Dpi150).map_err(|_| ExportError::ResourceLimit)?;
        let raster = renderer
            .render_print(&ExactRenderRequest {
                path: source.path.clone(),
                page_index: page.entry.source_page_index,
                rotation_delta: page.entry.rotation_delta,
                fingerprint: source.fingerprint,
                width,
                height,
                annotations: Some(page.annotations.clone()),
            })
            .map_err(|_| ExportError::Validation)?;
        let file = format!("page-{position:04}.png");
        let size = pdf_platform::png::LocalPngWriter
            .write_png(&raster, &dir.path().join(&file), remaining, control)
            .map_err(|_| ExportError::Io)?;
        remaining -= size;
        pages.push(serde_json::json!({
            "file": file,
            "width": page.geometry.width_points,
            "height": page.geometry.height_points,
            "label": index + 1
        }));
        progress(position + 1);
    }
    for source in plan.snapshot.sources() {
        if pdf_platform::fingerprint(&source.path)? != source.fingerprint {
            return Err(ExportError::SourceChanged);
        }
    }
    let (pass1, pass2) = plan.passes();
    let pass1_json: Vec<serde_json::Value> = pass1.into_iter().map(side_to_json).collect();
    let pass2_json: Vec<serde_json::Value> = pass2.into_iter().map(side_to_json).collect();
    let manifest = serde_json::json!({
        "pages": pages,
        "options": {
            "layout": match plan.options.layout {
                PrintLayout::Standard => "standard",
                PrintLayout::Booklet => "booklet",
            },
            "duplex": duplex_wire_name(plan.options.duplex),
            "binding": match plan.options.binding {
                BindingEdge::Left => "left",
                BindingEdge::Right => "right",
            },
            "gutterMm": plan.options.gutter_mm,
            "reverseBackPass": plan.options.reverse_back_pass,
            "foldGuide": plan.options.fold_guide,
            "landscape": plan.options.is_landscape_preferred(),
        },
        "pass1": pass1_json,
        "pass2": pass2_json,
    });
    std::fs::write(
        dir.path().join("job.json"),
        serde_json::to_vec(&manifest).map_err(|_| ExportError::Io)?,
    )
    .map_err(|_| ExportError::Io)?;
    Ok(dir)
}

fn publish_print_pdf(
    source: &std::path::Path,
    destination: &std::path::Path,
    snapshot: &ExportPlan,
    count: usize,
    renderer: &PdfiumRenderer,
    control: &ExportControl,
) -> Result<(), ExportError> {
    control.checkpoint()?;
    if std::fs::metadata(source)
        .map_err(|_| ExportError::Io)?
        .len()
        > 128 * 1024 * 1024
    {
        return Err(ExportError::ResourceLimit);
    }
    let transaction = pdf_platform::LocalOutput.stage(snapshot, destination, control)?;
    std::fs::copy(source, transaction.output()).map_err(|_| ExportError::Io)?;
    let info = renderer
        .inspect_output(transaction.output())
        .map_err(|_| ExportError::Validation)?;
    if info.pages.len() != count {
        return Err(ExportError::Validation);
    }
    transaction.verify_sources()?;
    transaction.commit(control)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn virtual_print_publication_never_replaces_source_or_existing_file() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.pdf");
        std::fs::write(&source, b"source bytes")?;
        let output = dir.path().join("printed.pdf");
        std::fs::write(&output, b"generated bytes")?;
        let w = pdf_domain::Workspace::new(pdf_domain::SourceDocument {
            id: pdf_domain::SourceId(1),
            path: source.clone(),
            fingerprint: pdf_platform::fingerprint(&source)?,
            geometries: vec![pdf_domain::PageGeometry {
                width_points: 300.,
                height_points: 420.,
                quarter_turns: 0,
            }],
            annotations: vec![],
            export_support: pdf_domain::ExportSupport::NotPreflighted,
        })?;
        let plan = ExportPlan::capture(&w, 1, ExportScope::All)?;
        let renderer = PdfiumRenderer::new(dir.path());
        let control = ExportControl::default();
        assert!(publish_print_pdf(&output, &source, &plan, 1, &renderer, &control).is_err());
        assert!(publish_print_pdf(&output, &output, &plan, 1, &renderer, &control).is_err());
        assert_eq!(std::fs::read(&source)?, b"source bytes");
        assert_eq!(std::fs::read(&output)?, b"generated bytes");
        Ok(())
    }
}
