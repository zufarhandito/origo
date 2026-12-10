//! Clean, modern UI rendering for the "Tinjau Kualitas Jurnal" workspace.
use super::*;
use gpui::component::menu::{DropdownMenu, PopupMenuItem};

fn sort_label(sort: ReviewSort) -> &'static str {
    match sort {
        ReviewSort::Rank => "Peringkat",
        ReviewSort::Citations => "Sitasi",
        ReviewSort::Year => "Tahun",
        ReviewSort::FileName => "Nama",
    }
}

fn render_dot(color: Hsla) -> AnyElement {
    div()
        .w(px(7.))
        .h(px(7.))
        .rounded_full()
        .bg(color)
        .flex_shrink_0()
        .into_any_element()
}

fn render_pill(label: impl Into<gpui::SharedString>, bg: Hsla, fg: Hsla) -> AnyElement {
    div()
        .px(px(7.))
        .py(px(2.))
        .rounded(px(5.))
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_semibold()
        .flex_shrink_0()
        .child(label.into())
        .into_any_element()
}

fn render_metric_tile(
    label: &'static str,
    value: String,
    bg: Hsla,
    border: Hsla,
    muted: Hsla,
) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .px_3()
        .py_2()
        .rounded(px(7.))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_xs().text_color(muted).child(label))
        .child(div().text_sm().font_semibold().truncate().child(value))
        .into_any_element()
}

impl WindowShell {
    pub(crate) fn render_journal_review(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = cx.theme().colors;
        let dark = cx.theme().is_dark();
        let busy = self.journal.is_busy();
        let summary = ReviewSummary::from_reviews(&self.journal.reviews);
        let query = self.journal.search_input.read(cx).value().to_string();
        let filtered_indices = filter_and_sort(
            &self.journal.reviews,
            self.journal.filter,
            self.journal.sort,
            &query,
        );
        let selected_review = self
            .journal
            .selected
            .filter(|idx| filtered_indices.contains(idx))
            .or_else(|| filtered_indices.first().copied())
            .and_then(|idx| self.journal.reviews.get(idx).cloned());
        let active_selected_idx = selected_review
            .as_ref()
            .and_then(|sel| self.journal.reviews.iter().position(|r| r.path == sel.path));

        let weak_add = cx.weak_entity();
        let recursive_now = self.journal.recursive;
        let weak_export = cx.weak_entity();
        let has_filtered = !filtered_indices.is_empty();
        let weak_sort = cx.weak_entity();
        let current_sort = self.journal.sort;

        // Soft accent colors for callout & selected row
        let callout_bg: Hsla = if dark {
            gpui::rgb(0x172554).into()
        } else {
            gpui::rgb(0xeff6ff).into()
        };
        let callout_border: Hsla = if dark {
            gpui::rgb(0x1d4ed8).into()
        } else {
            gpui::rgb(0xbfdbfe).into()
        };
        let callout_fg: Hsla = if dark {
            gpui::rgb(0xbfdbfe).into()
        } else {
            gpui::rgb(0x1e3a8a).into()
        };

        let count_pill = if summary.total > 0 {
            if filtered_indices.len() == summary.total {
                format!("{} PDF", summary.total)
            } else {
                format!("{} / {} PDF", filtered_indices.len(), summary.total)
            }
        } else {
            String::new()
        };

        // 1. Calm, uncluttered top header (only 5 logical action groups)
        let header = div()
            .id("journal-review-header")
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py(px(10.))
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded(px(6.))
                            .bg(colors.secondary)
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(Icon::new(IconName::GraduationCap).size(px(16.))),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child("Tinjau Kualitas Jurnal"),
                    )
                    .when(!count_pill.is_empty(), |el| {
                        el.child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded_full()
                                .bg(colors.secondary)
                                .text_xs()
                                .font_medium()
                                .text_color(colors.muted_foreground)
                                .child(count_pill),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("journal-add-menu")
                            .small()
                            .when(self.journal.reviews.is_empty(), |b| b.primary())
                            .icon(IconName::FolderOpen)
                            .label("Pilih Sumber")
                            .disabled(busy)
                            .dropdown_menu(move |menu, _, _| {
                                let w1 = weak_add.clone();
                                let w2 = weak_add.clone();
                                let w3 = weak_add.clone();
                                menu.min_w(px(210.))
                                    .item(
                                        PopupMenuItem::new("Pilih Folder Jurnal…")
                                            .icon(IconName::FolderOpen)
                                            .on_click(move |_, _, cx| {
                                                let _ = w1.update(cx, |this, cx| {
                                                    this.pick_journal_folder(cx);
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("Pilih File PDF…")
                                            .icon(IconName::FilePlus)
                                            .on_click(move |_, _, cx| {
                                                let _ = w2.update(cx, |this, cx| {
                                                    this.pick_journal_pdfs(cx);
                                                });
                                            }),
                                    )
                                    .separator()
                                    .item(
                                        PopupMenuItem::new("Sertakan Subfolder")
                                            .checked(recursive_now)
                                            .on_click(move |_, _, cx| {
                                                let _ = w3.update(cx, |this, cx| {
                                                    this.journal.recursive =
                                                        !this.journal.recursive;
                                                    cx.notify();
                                                });
                                            }),
                                    )
                            }),
                    )
                    .child(
                        Button::new("journal-enrich-online")
                            .small()
                            .when(summary.unmatched > 0 && !busy, |b| b.primary())
                            .icon(IconName::Globe)
                            .label(if summary.pending_online > 0 {
                                format!("Lengkapi Online ({})", summary.pending_online)
                            } else {
                                "Lengkapi Online".into()
                            })
                            .tooltip(
                                "Ambil ISSN, nama jurnal, & sitasi via DOI/judul di OpenAlex & Crossref (PDF tidak diunggah)",
                            )
                            .disabled(busy || self.journal.reviews.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_online_enrichment(window, cx);
                            })),
                    )
                    .child(
                        Button::new("journal-export-menu")
                            .small()
                            .ghost()
                            .icon(IconName::Download)
                            .label("Ekspor")
                            .disabled(!has_filtered)
                            .dropdown_menu(move |menu, _, _| {
                                let w1 = weak_export.clone();
                                let w2 = weak_export.clone();
                                let w3 = weak_export.clone();
                                menu.min_w(px(230.))
                                    .item(
                                        PopupMenuItem::new("Ekspor ke CSV (Excel)…")
                                            .icon(IconName::FileSpreadsheet)
                                            .on_click(move |_, _, cx| {
                                                let _ = w1.update(cx, |this, cx| {
                                                    this.export_journal_report(false, cx);
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("Ekspor Tabel Markdown…")
                                            .icon(IconName::FileText)
                                            .on_click(move |_, _, cx| {
                                                let _ = w2.update(cx, |this, cx| {
                                                    this.export_journal_report(true, cx);
                                                });
                                            }),
                                    )
                                    .separator()
                                    .item(
                                        PopupMenuItem::new("Salin PDF Terfilter ke Folder Baru…")
                                            .icon(IconName::Copy)
                                            .on_click(move |_, _, cx| {
                                                let _ = w3.update(cx, |this, cx| {
                                                    this.copy_filtered_journal_pdfs(cx);
                                                });
                                            }),
                                    )
                            }),
                    )
                    .child(
                        Button::new("journal-toggle-db")
                            .small()
                            .ghost()
                            .selected(self.journal.db_panel_open)
                            .icon(IconName::Database)
                            .label(if self.journal.db_stats.scimago_count > 0 {
                                format!(
                                    "Katalog ({})",
                                    self.journal
                                        .db_stats
                                        .scimago_year
                                        .unwrap_or(BUNDLED_SCIMAGO_YEAR)
                                )
                            } else {
                                "Katalog".into()
                            })
                            .tooltip("Kelola database lokal SCImagoJR & SINTA")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.journal.db_panel_open = !this.journal.db_panel_open;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("journal-close")
                            .small()
                            .ghost()
                            .icon(IconName::X)
                            .accessibility_label("Tutup Tinjau Kualitas Jurnal")
                            .tooltip("Tutup")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_journal_review(cx);
                            })),
                    ),
            );

        // 2. Collapsible Database Manager (hidden by default once catalog is populated)
        let db_panel = self.journal.db_panel_open.then(|| {
            let scimago_label = if self.journal.db_stats.scimago_count > 0 {
                format!(
                    "SCImagoJR: {} jurnal{}",
                    self.journal.db_stats.scimago_count,
                    self.journal
                        .db_stats
                        .scimago_year
                        .map(|y| format!(" ({y})"))
                        .unwrap_or_default()
                )
            } else {
                "SCImagoJR: belum diisi".into()
            };
            let sinta_label = if self.journal.db_stats.sinta_count > 0 {
                format!(
                    "SINTA: {} jurnal{}",
                    self.journal.db_stats.sinta_count,
                    self.journal
                        .db_stats
                        .sinta_year
                        .map(|y| format!(" ({y})"))
                        .unwrap_or_default()
                )
            } else {
                "SINTA: belum diisi".into()
            };
            div()
                .id("journal-db-panel")
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_3()
                .px_4()
                .py(px(10.))
                .border_b_1()
                .border_color(colors.border)
                .bg(colors.secondary)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_xs().font_semibold().child(format!(
                            "{scimago_label}  ·  {sinta_label}  ·  Cache {} PDF",
                            self.journal.db_stats.cached_papers
                        )))
                        .child(div().text_xs().text_color(colors.muted_foreground).child(
                            "Katalog disimpan lokal di SQLite. Pemindaian PDF berjalan offline.",
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            Button::new("journal-restore-bundled")
                                .xsmall()
                                .icon(IconName::Database)
                                .label(format!("Bawaan ({BUNDLED_SCIMAGO_YEAR})"))
                                .tooltip("Muat ulang katalog bawaan SCImagoJR 2025 secara offline")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.restore_bundled_scimago_catalog(cx);
                                })),
                        )
                        .child(
                            Button::new("journal-import-scimago")
                                .xsmall()
                                .icon(IconName::Upload)
                                .label("Impor CSV SCImago…")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.import_catalog_csv(false, cx);
                                })),
                        )
                        .child(
                            Button::new("journal-import-sinta")
                                .xsmall()
                                .icon(IconName::Upload)
                                .label("Impor CSV SINTA…")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.import_catalog_csv(true, cx);
                                })),
                        )
                        .child(
                            Button::new("journal-open-scimago-download")
                                .xsmall()
                                .ghost()
                                .icon(IconName::ExternalLink)
                                .label("Situs SCImagoJR")
                                .on_click(|_, _, cx| {
                                    cx.open_url("https://www.scimagojr.com/journalrank.php");
                                }),
                        )
                        .when(!self.journal.inputs.is_empty(), |el| {
                            el.child(
                                Button::new("journal-rescan")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::RefreshCw)
                                    .label("Pindai Ulang")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let inputs = this.journal.inputs.clone();
                                        this.start_journal_scan(inputs, cx);
                                    })),
                            )
                        })
                        .when(self.journal.db_stats.cached_papers > 0, |el| {
                            el.child(
                                Button::new("journal-clear-cache")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Trash)
                                    .label("Hapus Cache")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_journal_cache(cx);
                                    })),
                            )
                        }),
                )
        });

        // 3. Sleek Filter Chips (with colored dots) + Search + Sort Dropdown
        let dot_q1: Hsla = gpui::rgb(0x16a34a).into();
        let dot_q2: Hsla = gpui::rgb(0x2563eb).into();
        let dot_q34: Hsla = gpui::rgb(0xd97706).into();
        let dot_s12: Hsla = gpui::rgb(0x9333ea).into();
        let dot_s36: Hsla = gpui::rgb(0x64748b).into();

        let filter_specs: [(&str, ReviewFilter, Option<Hsla>, String); 7] = [
            (
                "jf-all",
                ReviewFilter::All,
                None,
                format!("Semua ({})", summary.total),
            ),
            (
                "jf-q1",
                ReviewFilter::Q1,
                Some(dot_q1),
                format!("Q1 ({})", summary.q1),
            ),
            (
                "jf-q2",
                ReviewFilter::Q2,
                Some(dot_q2),
                format!("Q2 ({})", summary.q2),
            ),
            (
                "jf-q3q4",
                ReviewFilter::Q3Q4,
                Some(dot_q34),
                format!("Q3–Q4 ({})", summary.q3_q4),
            ),
            (
                "jf-s12",
                ReviewFilter::Sinta12,
                Some(dot_s12),
                format!("SINTA 1–2 ({})", summary.sinta_1_2),
            ),
            (
                "jf-s36",
                ReviewFilter::Sinta36,
                Some(dot_s36),
                format!("SINTA 3–6 ({})", summary.sinta_3_6),
            ),
            (
                "jf-unmatched",
                ReviewFilter::Unmatched,
                None,
                format!("Belum terdeteksi ({})", summary.unmatched),
            ),
        ];

        let filter_bar = div()
            .id("journal-filter-bar")
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(colors.border)
            .child(div().flex().items_center().flex_wrap().gap_1().children(
                filter_specs.into_iter().map(|(id, filter, dot, label)| {
                    let active = self.journal.filter == filter;
                    Button::new(id)
                        .xsmall()
                        .ghost()
                        .selected(active)
                        .accessibility_label(label.clone())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .children(dot.map(render_dot))
                                .child(label),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.journal.filter = filter;
                            cx.notify();
                        }))
                }),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(230.))
                            .child(Input::new(&self.journal.search_input).small()),
                    )
                    .child(
                        Button::new("journal-sort-menu")
                            .xsmall()
                            .ghost()
                            .icon(IconName::ArrowUpDown)
                            .label(format!("Urut: {}", sort_label(current_sort)))
                            .dropdown_menu(move |menu, _, _| {
                                let items = [
                                    (ReviewSort::Rank, "Peringkat (Q1 → SINTA)"),
                                    (ReviewSort::Citations, "Sitasi terbanyak"),
                                    (ReviewSort::Year, "Tahun terbaru"),
                                    (ReviewSort::FileName, "Nama berkas (A–Z)"),
                                ];
                                let mut m = menu.min_w(px(195.));
                                for (sort, title) in items {
                                    let w = weak_sort.clone();
                                    m = m.item(
                                        PopupMenuItem::new(title)
                                            .checked(current_sort == sort)
                                            .on_click(move |_, _, cx| {
                                                let _ = w.update(cx, |this, cx| {
                                                    this.journal.sort = sort;
                                                    cx.notify();
                                                });
                                            }),
                                    );
                                }
                                m
                            }),
                    ),
            );

        // 4. Live progress / error / smart unmatched guidance bar
        let status_or_callout = if self.journal.scanning
            || self.journal.enriching
            || self.journal.db_busy
        {
            let done = self.journal.progress_done.load(Ordering::Relaxed);
            let total = self.journal.progress_total;
            let live_text = if self.journal.scanning && total > 0 {
                format!("Memindai halaman 1–2 PDF secara lokal: {done} / {total}…")
            } else if self.journal.enriching && total > 0 {
                format!("Melengkapi ISSN & sitasi dari OpenAlex/Crossref: {done} / {total}…")
            } else {
                self.journal.status_message.clone().unwrap_or_default()
            };
            Some(
                div()
                    .id("journal-status-bar")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .bg(colors.secondary)
                    .child(div().text_xs().font_medium().child(live_text))
                    .when(self.journal.scanning || self.journal.enriching, |el| {
                        el.child(
                            Button::new("journal-cancel-job")
                                .xsmall()
                                .ghost()
                                .label("Batal")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.journal.cancel_active();
                                    this.journal.status_message = Some("Proses dibatalkan.".into());
                                    cx.notify();
                                })),
                        )
                    }),
            )
        } else if let Some(err) = &self.journal.error {
            Some(
                div()
                    .id("journal-status-bar")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(div().text_xs().text_color(colors.danger).child(err.clone())),
            )
        } else if summary.unmatched > 0 && summary.pending_online > 0 {
            Some(
                div()
                    .id("journal-online-callout")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(callout_border)
                    .bg(callout_bg)
                    .child(
                        div()
                            .text_xs()
                            .text_color(callout_fg)
                            .child(format!(
                                "{} artikel tidak mencantumkan ISSN di halaman 1–2 (umum pada IEEE, Springer, Wiley). Klik Lengkapi Online untuk mengambil ISSN, peringkat Q1–Q4, & sitasi via DOI tanpa mengunggah PDF.",
                                summary.unmatched
                            )),
                    )
                    .child(
                        Button::new("journal-callout-enrich")
                            .xsmall()
                            .primary()
                            .icon(IconName::Globe)
                            .label(format!("Lengkapi Online ({})", summary.pending_online))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_online_enrichment(window, cx);
                            })),
                    ),
            )
        } else {
            self.journal.status_message.as_ref().map(|msg| {
                div()
                    .id("journal-status-bar")
                    .flex()
                    .items_center()
                    .px_4()
                    .py(px(6.))
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(colors.muted_foreground)
                            .child(msg.clone()),
                    )
            })
        };

        // 5. Main Body: Empty onboarding OR Split Table + Metric Card Inspector
        let main_body: AnyElement = if self.journal.reviews.is_empty() && !self.journal.scanning {
            div()
                .id("journal-empty-state")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_4()
                .p_6()
                .child(
                    div()
                        .w(px(56.))
                        .h(px(56.))
                        .rounded(px(14.))
                        .bg(colors.secondary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(IconName::Award).size(px(28.))),
                )
                .child(
                    div()
                        .text_base()
                        .font_semibold()
                        .child("Tinjau kualitas banyak jurnal PDF sekaligus"),
                )
                .child(
                    div()
                        .max_w(px(480.))
                        .text_sm()
                        .text_color(colors.muted_foreground)
                        .child(
                            "Pilih satu folder berisi paper (misalnya 40 PDF) atau beberapa file PDF. Origo membaca DOI & ISSN secara lokal terhadap katalog SCImagoJR (Q1–Q4) dan SINTA (S1–S6).",
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Button::new("journal-empty-folder")
                                .primary()
                                .icon(IconName::FolderOpen)
                                .label("Pilih Folder Jurnal…")
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.pick_journal_folder(cx)),
                                ),
                        )
                        .child(
                            Button::new("journal-empty-pdfs")
                                .icon(IconName::FilePlus)
                                .label("Pilih File PDF…")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| this.pick_journal_pdfs(cx))),
                        ),
                )
                .into_any_element()
        } else {
            let mut list_rows = div()
                .id("journal-table-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.journal.list_scroll)
                .flex()
                .flex_col();

            if filtered_indices.is_empty() {
                list_rows = list_rows.child(
                    div()
                        .p_6()
                        .text_sm()
                        .text_color(colors.muted_foreground)
                        .child(
                            "Tidak ada artikel yang cocok dengan filter atau kata kunci saat ini.",
                        ),
                );
            } else {
                for &idx in &filtered_indices {
                    let Some(item) = self.journal.reviews.get(idx) else {
                        continue;
                    };
                    let selected = active_selected_idx == Some(idx);
                    let path_for_open = item.path.clone();
                    let title = item.title.clone();
                    let file_name = item.file_name.clone();
                    let journal_display = item
                        .journal_name
                        .clone()
                        .unwrap_or_else(|| "Belum terdeteksi".into());
                    let sjr_sub = match (item.sjr, item.h_index) {
                        (Some(sjr), Some(h)) => Some(format!("SJR {sjr:.3} · H-Index {h}")),
                        (Some(sjr), None) => Some(format!("SJR {sjr:.3}")),
                        (None, Some(h)) => Some(format!("H-Index {h}")),
                        (None, None) => None,
                    };
                    let year_str = item.year.map_or_else(|| "—".to_owned(), |y| y.to_string());
                    let cites_str = item
                        .citations
                        .map_or_else(|| "—".to_owned(), |c| c.to_string());

                    let mut badges = div()
                        .w(px(104.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1();
                    if let Some(q) = item.quartile {
                        let (bg, fg) = quartile_colors(q, dark);
                        badges = badges.child(render_pill(q.label(), bg, fg));
                    }
                    if let Some(s) = item.sinta {
                        let (bg, fg) = sinta_colors(s, dark);
                        badges = badges.child(render_pill(s.short_label(), bg, fg));
                    }
                    if item.quartile.is_none() && item.sinta.is_none() {
                        badges = badges.child(render_pill(
                            "—",
                            colors.secondary,
                            colors.muted_foreground,
                        ));
                    }

                    list_rows = list_rows.child(
                        div()
                            .id(("journal-row", idx))
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_4()
                            .py(px(10.))
                            .border_b_1()
                            .border_l_2()
                            .border_color(colors.border)
                            .when(selected, |el| {
                                el.bg(colors.secondary).border_color(colors.primary)
                            })
                            .hover(move |s| s.bg(colors.secondary))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.journal.selected = Some(idx);
                                cx.notify();
                            }))
                            .child(badges)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .pr_2()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(div().text_sm().font_medium().truncate().child(title))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(colors.muted_foreground)
                                            .truncate()
                                            .child(file_name),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(210.))
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .truncate()
                                            .child(journal_display),
                                    )
                                    .when_some(sjr_sub, |el, sub| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(colors.muted_foreground)
                                                .truncate()
                                                .child(sub),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(48.))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_right()
                                    .text_color(colors.muted_foreground)
                                    .child(year_str),
                            )
                            .child(
                                div()
                                    .w(px(52.))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_medium()
                                    .text_right()
                                    .child(cites_str),
                            )
                            .child(
                                Button::new(("journal-open-row", idx))
                                    .xsmall()
                                    .ghost()
                                    .label("Buka")
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_reviewed_pdf(path_for_open.clone(), cx);
                                    })),
                            ),
                    );
                }
            }

            let table_pane = div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_4()
                        .py(px(7.))
                        .border_b_1()
                        .border_color(colors.border)
                        .bg(colors.secondary)
                        .text_xs()
                        .font_semibold()
                        .text_color(colors.muted_foreground)
                        .child(div().w(px(104.)).flex_shrink_0().child("Peringkat"))
                        .child(div().flex_1().min_w_0().pr_2().child("Artikel"))
                        .child(div().w(px(210.)).flex_shrink_0().child("Jurnal & Metrik"))
                        .child(div().w(px(48.)).flex_shrink_0().text_right().child("Tahun"))
                        .child(
                            div()
                                .w(px(52.))
                                .flex_shrink_0()
                                .text_right()
                                .child("Sitasi"),
                        )
                        .child(div().w(px(50.)).flex_shrink_0()),
                )
                .child(list_rows);

            let detail_pane = div()
                .id("journal-detail-pane")
                .w(px(350.))
                .flex_shrink_0()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.journal.detail_scroll)
                .border_l_1()
                .border_color(colors.border)
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .when_some(selected_review, |el, item| {
                    let open_path = item.path.clone();
                    let reveal_path = item.path.clone();
                    let scimago_url = item.scimago_search_url();
                    let sinta_url = item.sinta_search_url();
                    let issn_text = if item.issns.is_empty() {
                        "—".to_owned()
                    } else {
                        item.issns
                            .iter()
                            .map(|i| format_issn_hyphen(i))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };

                    let mut badge_row = div().flex().items_center().flex_wrap().gap_1();
                    if let Some(q) = item.quartile {
                        let (bg, fg) = quartile_colors(q, dark);
                        let lbl = match item.sjr_year {
                            Some(y) => format!("SCImago {} · {y}", q.label()),
                            None => format!("SCImago {}", q.label()),
                        };
                        badge_row = badge_row.child(render_pill(lbl, bg, fg));
                    }
                    if let Some(s) = item.sinta {
                        let (bg, fg) = sinta_colors(s, dark);
                        let lbl = match item.sinta_year {
                            Some(y) => format!("{} · {y}", s.label()),
                            None => s.label().to_owned(),
                        };
                        badge_row = badge_row.child(render_pill(lbl, bg, fg));
                    }
                    if item.quartile.is_none() && item.sinta.is_none() {
                        badge_row = badge_row.child(render_pill(
                            "Peringkat belum terdeteksi",
                            colors.secondary,
                            colors.muted_foreground,
                        ));
                    }

                    let source_note = match &item.match_source {
                        MatchSource::Error(msg) => format!("Gagal dibaca: {msg}"),
                        other => {
                            if item.from_cache {
                                format!("{} (cache)", other.label())
                            } else {
                                other.label().to_owned()
                            }
                        }
                    };

                    let sjr_val = item
                        .sjr
                        .map_or_else(|| "—".to_owned(), |v| format!("{v:.3}"));
                    let h_val = item
                        .h_index
                        .map_or_else(|| "—".to_owned(), |h| h.to_string());
                    let yr_val = item.year.map_or_else(|| "—".to_owned(), |y| y.to_string());
                    let cite_val = item
                        .citations
                        .map_or_else(|| "—".to_owned(), |c| c.to_string());

                    let meta_rows: [(&str, String); 6] = [
                        (
                            "Jurnal",
                            item.journal_name.clone().unwrap_or_else(|| "—".into()),
                        ),
                        ("DOI", item.doi.clone().unwrap_or_else(|| "—".into())),
                        ("ISSN", issn_text),
                        (
                            "Penerbit / Negara",
                            match (&item.publisher, &item.country) {
                                (Some(p), Some(c)) => format!("{p} ({c})"),
                                (Some(p), None) => p.clone(),
                                (None, Some(c)) => c.clone(),
                                (None, None) => "—".into(),
                            },
                        ),
                        (
                            "Bidang",
                            item.categories.clone().unwrap_or_else(|| "—".into()),
                        ),
                        ("Sumber", source_note),
                    ];

                    el.child(badge_row)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(div().text_sm().font_semibold().child(item.title.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.muted_foreground)
                                        .child(item.file_name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div().flex_1().child(
                                        Button::new("journal-detail-open-pdf")
                                            .primary()
                                            .small()
                                            .w_full()
                                            .icon(IconName::BookOpenCheck)
                                            .label("Buka PDF di Origo")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_reviewed_pdf(open_path.clone(), cx);
                                            })),
                                    ),
                                )
                                .child(
                                    Button::new("journal-detail-reveal")
                                        .small()
                                        .icon(IconName::FolderSearch)
                                        .tooltip("Tampilkan di File Explorer")
                                        .accessibility_label("Tampilkan di File Explorer")
                                        .on_click(move |_, _, _| {
                                            reveal_in_explorer(&reveal_path);
                                        }),
                                ),
                        )
                        // 2x2 Metric Stat Tiles
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(render_metric_tile(
                                            "SJR",
                                            sjr_val,
                                            colors.secondary,
                                            colors.border,
                                            colors.muted_foreground,
                                        ))
                                        .child(render_metric_tile(
                                            "H-Index",
                                            h_val,
                                            colors.secondary,
                                            colors.border,
                                            colors.muted_foreground,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(render_metric_tile(
                                            "Tahun",
                                            yr_val,
                                            colors.secondary,
                                            colors.border,
                                            colors.muted_foreground,
                                        ))
                                        .child(render_metric_tile(
                                            "Sitasi",
                                            cite_val,
                                            colors.secondary,
                                            colors.border,
                                            colors.muted_foreground,
                                        )),
                                ),
                        )
                        // Metadata card
                        .child(
                            div()
                                .p_3()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(colors.border)
                                .flex()
                                .flex_col()
                                .gap_2()
                                .children(meta_rows.into_iter().map(|(k, v)| {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(colors.muted_foreground)
                                                .child(k),
                                        )
                                        .child(div().text_xs().font_medium().child(v))
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when_some(scimago_url, |el, url| {
                                    el.child(
                                        Button::new("journal-open-scimago")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::ExternalLink)
                                            .label("SCImagoJR")
                                            .on_click(move |_, _, cx| {
                                                cx.open_url(&url);
                                            }),
                                    )
                                })
                                .when_some(sinta_url, |el, url| {
                                    el.child(
                                        Button::new("journal-open-sinta")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::ExternalLink)
                                            .label("SINTA")
                                            .on_click(move |_, _, cx| {
                                                cx.open_url(&url);
                                            }),
                                    )
                                }),
                        )
                });

            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(table_pane)
                .child(detail_pane)
                .into_any_element()
        };

        div()
            .id("journal-review-workspace")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(colors.background)
            .child(header)
            .children(db_panel)
            .child(filter_bar)
            .children(status_or_callout)
            .child(main_body)
            .into_any_element()
    }
}
