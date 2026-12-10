//! Window-level "Tinjau Kualitas Jurnal" workspace view:
//! Batch offline scanning of academic PDFs against local SCImago (Q1-Q4) & SINTA (S1-S6)
//! SQLite catalogs, optional opt-in OpenAlex/Crossref enrichment, filtering/sorting,
//! detail inspector, CSV/Markdown export, and safe no-overwrite filtered PDF copy.
use crate::shell::WindowShell;
use crate::*;
use gpui::{
    AnyElement, Hsla,
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt,
        button::{Button, ButtonVariants},
        input::Input,
    },
    div, px,
};
use pdf_journal::{
    importers::{
        copy_filtered_pdfs_no_overwrite, export_reviews_csv, export_reviews_markdown,
        infer_year_from_filename, parse_scimago_csv, parse_sinta_csv,
    },
    model::{
        DatabaseStats, MatchSource, PaperReview, Quartile, ReviewFilter, ReviewSort, ReviewSummary,
        SintaTier, filter_and_sort, format_issn_hyphen,
    },
    online::download_scimago_csv,
    scanner::{MAX_DISCOVERED_PDFS, discover_pdfs, enrich_review_online, scan_single_pdf_offline},
    store::JournalStore,
};
use std::{
    fs::OpenOptions,
    io::Write as _,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

pub(super) struct JournalReviewState {
    pub open: bool,
    pub inputs: Vec<PathBuf>,
    pub recursive: bool,
    pub reviews: Vec<PaperReview>,
    pub selected: Option<usize>,
    pub filter: ReviewFilter,
    pub sort: ReviewSort,
    pub search_input: Entity<InputState>,
    pub db_stats: DatabaseStats,
    pub db_panel_open: bool,
    pub scanning: bool,
    pub enriching: bool,
    pub db_busy: bool,
    pub progress_done: Arc<AtomicUsize>,
    pub progress_total: usize,
    pub cancel: Arc<AtomicBool>,
    pub job_seq: u64,
    pub status_message: Option<String>,
    pub error: Option<String>,
    pub list_scroll: ScrollHandle,
    pub detail_scroll: ScrollHandle,
}

impl JournalReviewState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<WindowShell>) -> Self {
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Cari judul, jurnal, ISSN, DOI…"));
        Self {
            open: false,
            inputs: Vec::new(),
            recursive: true,
            reviews: Vec::new(),
            selected: None,
            filter: ReviewFilter::All,
            sort: ReviewSort::Rank,
            search_input,
            db_stats: DatabaseStats::default(),
            db_panel_open: false,
            scanning: false,
            enriching: false,
            db_busy: false,
            progress_done: Arc::new(AtomicUsize::new(0)),
            progress_total: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            job_seq: 0,
            status_message: None,
            error: None,
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn is_busy(&self) -> bool {
        self.scanning || self.enriching || self.db_busy
    }

    pub(super) fn cancel_active(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.job_seq = self.job_seq.wrapping_add(1);
        self.scanning = false;
        self.enriching = false;
        self.db_busy = false;
    }
}

fn write_report_no_overwrite(
    mut path: PathBuf,
    expected_ext: &str,
    content: &str,
) -> std::io::Result<PathBuf> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(expected_ext))
    {
        path.set_extension(expected_ext);
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    Ok(path)
}

fn default_export_dir(inputs: &[PathBuf]) -> PathBuf {
    if let Some(first) = inputs.first() {
        if first.is_dir() {
            return first.clone();
        }
        if let Some(parent) = first.parent()
            && parent.is_dir()
        {
            return parent.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn quartile_colors(q: Quartile, dark: bool) -> (Hsla, Hsla) {
    match (q, dark) {
        (Quartile::Q1, false) => (gpui::rgb(0xdcfce7).into(), gpui::rgb(0x166534).into()),
        (Quartile::Q1, true) => (gpui::rgb(0x14532d).into(), gpui::rgb(0x86efac).into()),
        (Quartile::Q2, false) => (gpui::rgb(0xdbeafe).into(), gpui::rgb(0x1e40af).into()),
        (Quartile::Q2, true) => (gpui::rgb(0x1e3a8a).into(), gpui::rgb(0x93c5fd).into()),
        (Quartile::Q3, false) => (gpui::rgb(0xfef3c7).into(), gpui::rgb(0x92400e).into()),
        (Quartile::Q3, true) => (gpui::rgb(0x78350f).into(), gpui::rgb(0xfcd34d).into()),
        (Quartile::Q4, false) => (gpui::rgb(0xffedd5).into(), gpui::rgb(0x9a3412).into()),
        (Quartile::Q4, true) => (gpui::rgb(0x7c2d12).into(), gpui::rgb(0xfdba74).into()),
    }
}

fn sinta_colors(s: SintaTier, dark: bool) -> (Hsla, Hsla) {
    match (s, dark) {
        (SintaTier::S1 | SintaTier::S2, false) => {
            (gpui::rgb(0xf3e8ff).into(), gpui::rgb(0x6b21a8).into())
        }
        (SintaTier::S1 | SintaTier::S2, true) => {
            (gpui::rgb(0x581c87).into(), gpui::rgb(0xd8b4fe).into())
        }
        (_, false) => (gpui::rgb(0xe2e8f0).into(), gpui::rgb(0x334155).into()),
        (_, true) => (gpui::rgb(0x334155).into(), gpui::rgb(0xcbd5e1).into()),
    }
}

fn render_badge(label: impl Into<gpui::SharedString>, bg: Hsla, fg: Hsla) -> AnyElement {
    div()
        .px_2()
        .py(px(2.))
        .rounded(px(4.))
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_semibold()
        .flex_shrink_0()
        .child(label.into())
        .into_any_element()
}

fn reveal_in_explorer(path: &Path) {
    #[cfg(windows)]
    {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path.as_os_str());
        let _ = std::process::Command::new("explorer.exe").arg(arg).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

impl WindowShell {
    fn journal_store_dir(&self) -> PathBuf {
        self.state_dir
            .clone()
            .or_else(crate::local_state::directory)
            .unwrap_or_else(|| std::env::temp_dir().join("origo-journal"))
    }

    pub(super) fn show_journal_review(
        &mut self,
        inputs: Vec<PathBuf>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_picker_open = false;
        self.journal.open = true;
        self.journal.error = None;
        self.refresh_journal_db_stats(cx);
        if !inputs.is_empty() {
            self.start_journal_scan(inputs, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn close_journal_review(&mut self, cx: &mut Context<Self>) {
        self.journal.cancel_active();
        self.journal.open = false;
        cx.notify();
    }

    fn refresh_journal_db_stats(&mut self, cx: &mut Context<Self>) {
        let dir = self.journal_store_dir();
        let task = cx
            .background_executor()
            .spawn(async move { JournalStore::open(&dir).and_then(|store| store.stats()) });
        cx.spawn(async move |this, cx| {
            let stats = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(stats) = stats {
                    this.journal.db_stats = stats;
                    if this.journal.db_stats.scimago_count == 0
                        && this.journal.db_stats.sinta_count == 0
                        && this.journal.reviews.is_empty()
                    {
                        this.journal.db_panel_open = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_journal_folder(&mut self, cx: &mut Context<Self>) {
        if self.journal.is_busy() {
            return;
        }
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Pilih folder berisi PDF jurnal".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok(Some(paths))) = picked
                    && !paths.is_empty()
                {
                    this.start_journal_scan(paths, cx);
                }
            });
        })
        .detach();
    }

    fn pick_journal_pdfs(&mut self, cx: &mut Context<Self>) {
        if self.journal.is_busy() {
            return;
        }
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Pilih satu atau lebih PDF jurnal".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok(Some(paths))) = picked
                    && !paths.is_empty()
                {
                    this.start_journal_scan(paths, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn start_journal_scan(&mut self, inputs: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.journal.cancel_active();
        let seq = self.journal.job_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        let done_counter = Arc::new(AtomicUsize::new(0));
        self.journal.cancel = cancel.clone();
        self.journal.progress_done = done_counter.clone();
        self.journal.inputs = inputs.clone();
        self.journal.reviews.clear();
        self.journal.selected = None;
        self.journal.scanning = true;
        self.journal.progress_total = 0;
        self.journal.error = None;
        self.journal.status_message = Some("Menemukan berkas PDF…".into());
        cx.notify();

        let recursive = self.journal.recursive;
        let renderer = self.renderer.clone();
        let store_dir = self.journal_store_dir();

        let discover_task = cx
            .background_executor()
            .spawn(async move { discover_pdfs(&inputs, recursive) });

        cx.spawn(async move |this, cx| {
            let (pdfs, truncated) = discover_task.await;
            let total = pdfs.len();
            let proceed = this
                .update(cx, |this, cx| {
                    if this.journal.job_seq != seq {
                        return false;
                    }
                    this.journal.progress_total = total;
                    if total == 0 {
                        this.journal.scanning = false;
                        this.journal.status_message =
                            Some("Tidak ada berkas PDF ditemukan pada pilihan tersebut.".into());
                        cx.notify();
                        return false;
                    }
                    this.journal.status_message = Some(if truncated {
                        format!("Memindai {total} PDF pertama (batas {MAX_DISCOVERED_PDFS})…")
                    } else {
                        format!("Memindai {total} PDF secara lokal (offline)…")
                    });
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !proceed {
                return;
            }

            let (tx, rx) = std::sync::mpsc::channel::<PaperReview>();
            let cancel_worker = cancel.clone();
            let done_worker = done_counter.clone();
            let store_dir_worker = store_dir.clone();
            let worker = cx.background_executor().spawn(async move {
                let store = match JournalStore::open(&store_dir_worker) {
                    Ok(s) => s,
                    Err(e) => return Err(e.to_string()),
                };
                for path in &pdfs {
                    if cancel_worker.load(Ordering::Relaxed) {
                        break;
                    }
                    let review = scan_single_pdf_offline(path, &renderer, &store);
                    done_worker.fetch_add(1, Ordering::Relaxed);
                    if tx.send(review).is_err() {
                        break;
                    }
                }
                let stats = store.stats().ok();
                Ok(stats)
            });

            // Periodically drain streaming results so the table populates live.
            let mut finished = false;
            while !finished {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
                let mut batch = Vec::new();
                loop {
                    match rx.try_recv() {
                        Ok(item) => batch.push(item),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            finished = true;
                            break;
                        }
                    }
                }
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.journal.job_seq != seq {
                            return false;
                        }
                        if !batch.is_empty() {
                            let had_none = this.journal.selected.is_none();
                            this.journal.reviews.extend(batch);
                            if had_none && !this.journal.reviews.is_empty() {
                                this.journal.selected = Some(0);
                            }
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    cancel.store(true, Ordering::SeqCst);
                    return;
                }
            }

            let worker_result = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.journal.job_seq != seq {
                    return;
                }
                this.journal.scanning = false;
                match worker_result {
                    Ok(stats) => {
                        if let Some(s) = stats {
                            this.journal.db_stats = s;
                        }
                        let count = this.journal.reviews.len();
                        let summary = ReviewSummary::from_reviews(&this.journal.reviews);
                        this.journal.status_message = Some(format!(
                            "Selesai memindai {count} PDF · {} terdeteksi, {} belum terdeteksi.",
                            count.saturating_sub(summary.unmatched),
                            summary.unmatched
                        ));
                    }
                    Err(err) => {
                        this.journal.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prompt_online_enrichment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.journal.is_busy() || self.journal.reviews.is_empty() {
            return;
        }
        let target_indices: Vec<usize> = self
            .journal
            .reviews
            .iter()
            .enumerate()
            .filter(|(_, r)| r.needs_online_lookup || r.citations.is_none())
            .map(|(i, _)| i)
            .collect();
        if target_indices.is_empty() {
            self.journal.status_message =
                Some("Semua jurnal pada daftar ini sudah memiliki metadata lengkap.".into());
            cx.notify();
            return;
        }
        let detail = format!(
            "Origo akan memeriksa {} artikel ke API publik OpenAlex & Crossref untuk melengkapi ISSN, nama jurnal, tahun, dan jumlah sitasi.\n\nPrivasi: hanya DOI atau judul artikel yang dikirim — berkas PDF tidak pernah diunggah.",
            target_indices.len()
        );
        let reply = window.prompt(
            gpui::PromptLevel::Info,
            "Lengkapi metadata jurnal secara online?",
            Some(&detail),
            &["Lengkapi Sekarang", "Batal"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if reply.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.start_journal_online_enrichment(target_indices, cx);
                });
            }
        })
        .detach();
    }

    fn start_journal_online_enrichment(
        &mut self,
        target_indices: Vec<usize>,
        cx: &mut Context<Self>,
    ) {
        self.journal.cancel_active();
        let seq = self.journal.job_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        let done_counter = Arc::new(AtomicUsize::new(0));
        self.journal.cancel = cancel.clone();
        self.journal.progress_done = done_counter.clone();
        self.journal.enriching = true;
        self.journal.progress_total = target_indices.len();
        self.journal.error = None;
        self.journal.status_message = Some(format!(
            "Melengkapi metadata online untuk {} artikel…",
            target_indices.len()
        ));
        cx.notify();

        let items: Vec<(usize, PaperReview)> = target_indices
            .into_iter()
            .filter_map(|idx| self.journal.reviews.get(idx).cloned().map(|r| (idx, r)))
            .collect();
        let store_dir = self.journal_store_dir();

        let (tx, rx) = std::sync::mpsc::channel::<(usize, PaperReview, bool)>();
        let cancel_worker = cancel.clone();
        let done_worker = done_counter.clone();
        let worker = cx.background_executor().spawn(async move {
            let store = JournalStore::open(&store_dir).map_err(|e| e.to_string())?;
            let mut updated_count = 0usize;
            for (idx, mut review) in items {
                if cancel_worker.load(Ordering::Relaxed) {
                    break;
                }
                let updated = enrich_review_online(&mut review, &store);
                if updated {
                    updated_count += 1;
                }
                done_worker.fetch_add(1, Ordering::Relaxed);
                if tx.send((idx, review, updated)).is_err() {
                    break;
                }
            }
            let stats = store.stats().ok();
            Ok::<(usize, Option<DatabaseStats>), String>((updated_count, stats))
        });

        cx.spawn(async move |this, cx| {
            let mut finished = false;
            while !finished {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(120))
                    .await;
                let mut batch = Vec::new();
                loop {
                    match rx.try_recv() {
                        Ok(item) => batch.push(item),
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            finished = true;
                            break;
                        }
                    }
                }
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.journal.job_seq != seq {
                            return false;
                        }
                        if !batch.is_empty() {
                            for (idx, review, _) in batch {
                                if let Some(slot) = this.journal.reviews.get_mut(idx) {
                                    *slot = review;
                                }
                            }
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    cancel.store(true, Ordering::SeqCst);
                    return;
                }
            }

            let result = worker.await;
            let _ = this.update(cx, |this, cx| {
                if this.journal.job_seq != seq {
                    return;
                }
                this.journal.enriching = false;
                match result {
                    Ok((updated_count, stats)) => {
                        if let Some(s) = stats {
                            this.journal.db_stats = s;
                        }
                        this.journal.status_message = Some(format!(
                            "Selesai melengkapi metadata online: {updated_count} artikel diperbarui."
                        ));
                    }
                    Err(err) => {
                        this.journal.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prompt_download_scimago(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.journal.is_busy() {
            return;
        }
        let reply = window.prompt(
            gpui::PromptLevel::Info,
            "Unduh katalog SCImagoJR terbaru?",
            Some(
                "Origo akan mengunduh berkas CSV peringkat jurnal dari scimagojr.com (sekitar 8-15 MB) dan menyimpannya ke database lokal agar pengecekan Q1-Q4 dapat berjalan offline.",
            ),
            &["Unduh Sekarang", "Batal"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if reply.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    this.run_download_scimago(cx);
                });
            }
        })
        .detach();
    }

    fn run_download_scimago(&mut self, cx: &mut Context<Self>) {
        self.journal.cancel_active();
        let seq = self.journal.job_seq;
        self.journal.db_busy = true;
        self.journal.error = None;
        self.journal.status_message =
            Some("Mengunduh katalog SCImagoJR dari scimagojr.com…".into());
        cx.notify();

        let store_dir = self.journal_store_dir();
        let task = cx.background_executor().spawn(async move {
            let csv = download_scimago_csv().map_err(|e| e.to_string())?;
            let records = parse_scimago_csv(&csv, Some(2024)).map_err(|e| e.to_string())?;
            let mut store = JournalStore::open(&store_dir).map_err(|e| e.to_string())?;
            let imported = store
                .replace_scimago(&records, Some(2024))
                .map_err(|e| e.to_string())?;
            let stats = store.stats().map_err(|e| e.to_string())?;
            Ok::<(usize, DatabaseStats), String>((imported, stats))
        });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.journal.job_seq != seq {
                    return;
                }
                this.journal.db_busy = false;
                match result {
                    Ok((imported, stats)) => {
                        this.journal.db_stats = stats;
                        this.journal.status_message = Some(format!(
                            "Katalog SCImagoJR berhasil diunduh: {imported} jurnal tersimpan lokal."
                        ));
                        if !this.journal.inputs.is_empty() {
                            let inputs = this.journal.inputs.clone();
                            this.start_journal_scan(inputs, cx);
                            return;
                        }
                    }
                    Err(err) => {
                        this.journal.error = Some(format!(
                            "Gagal mengunduh SCImagoJR ({err}). Anda tetap dapat mengimpor file CSV SCImago secara manual."
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import_catalog_csv(&mut self, is_sinta: bool, cx: &mut Context<Self>) {
        if self.journal.is_busy() {
            return;
        }
        let prompt_text = if is_sinta {
            "Pilih berkas CSV katalog SINTA"
        } else {
            "Pilih berkas CSV katalog SCImagoJR"
        };
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt_text.into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let Ok(Ok(Some(paths))) = picked else {
                return;
            };
            let Some(csv_path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.run_import_catalog_csv(csv_path, is_sinta, cx);
            });
        })
        .detach();
    }

    fn run_import_catalog_csv(
        &mut self,
        csv_path: PathBuf,
        is_sinta: bool,
        cx: &mut Context<Self>,
    ) {
        self.journal.cancel_active();
        let seq = self.journal.job_seq;
        self.journal.db_busy = true;
        self.journal.error = None;
        self.journal.status_message = Some(if is_sinta {
            "Mengimpor katalog SINTA ke database lokal…".into()
        } else {
            "Mengimpor katalog SCImagoJR ke database lokal…".into()
        });
        cx.notify();

        let store_dir = self.journal_store_dir();
        let task = cx.background_executor().spawn(async move {
            let raw = std::fs::read_to_string(&csv_path).map_err(|e| e.to_string())?;
            let year = infer_year_from_filename(&csv_path);
            let mut store = JournalStore::open(&store_dir).map_err(|e| e.to_string())?;
            let imported = if is_sinta {
                let records = parse_sinta_csv(&raw, year).map_err(|e| e.to_string())?;
                store
                    .replace_sinta(&records, year)
                    .map_err(|e| e.to_string())?
            } else {
                let records = parse_scimago_csv(&raw, year).map_err(|e| e.to_string())?;
                store
                    .replace_scimago(&records, year)
                    .map_err(|e| e.to_string())?
            };
            let stats = store.stats().map_err(|e| e.to_string())?;
            Ok::<(usize, DatabaseStats), String>((imported, stats))
        });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.journal.job_seq != seq {
                    return;
                }
                this.journal.db_busy = false;
                match result {
                    Ok((imported, stats)) => {
                        this.journal.db_stats = stats;
                        let kind = if is_sinta { "SINTA" } else { "SCImagoJR" };
                        this.journal.status_message = Some(format!(
                            "Berhasil mengimpor {imported} jurnal {kind} ke database lokal."
                        ));
                        if !this.journal.inputs.is_empty() {
                            let inputs = this.journal.inputs.clone();
                            this.start_journal_scan(inputs, cx);
                            return;
                        }
                    }
                    Err(err) => {
                        this.journal.error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_journal_cache(&mut self, cx: &mut Context<Self>) {
        if self.journal.is_busy() {
            return;
        }
        let store_dir = self.journal_store_dir();
        let task = cx.background_executor().spawn(async move {
            let store = JournalStore::open(&store_dir).map_err(|e| e.to_string())?;
            store.clear_paper_cache().map_err(|e| e.to_string())?;
            store.stats().map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(stats) => {
                        this.journal.db_stats = stats;
                        this.journal.status_message =
                            Some("Cache hasil pemindaian PDF berhasil dibersihkan.".into());
                    }
                    Err(err) => this.journal.error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn visible_reviews(&self, cx: &App) -> Vec<PaperReview> {
        let query = self.journal.search_input.read(cx).value();
        let indices = filter_and_sort(
            &self.journal.reviews,
            self.journal.filter,
            self.journal.sort,
            query.as_str(),
        );
        indices
            .into_iter()
            .filter_map(|i| self.journal.reviews.get(i).cloned())
            .collect()
    }

    fn export_journal_report(&mut self, markdown: bool, cx: &mut Context<Self>) {
        let rows = self.visible_reviews(cx);
        if rows.is_empty() {
            return;
        }
        let dir = default_export_dir(&self.journal.inputs);
        let suggested = if markdown {
            "tinjauan-jurnal.md"
        } else {
            "tinjauan-jurnal.csv"
        };
        let ext = if markdown { "md" } else { "csv" };
        let content = if markdown {
            export_reviews_markdown(&rows)
        } else {
            export_reviews_csv(&rows)
        };
        let picker = cx.prompt_for_new_path(&dir, Some(suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = picker.await else {
                return;
            };
            let written = cx
                .background_executor()
                .spawn(async move { write_report_no_overwrite(dest, ext, &content) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match written {
                    Ok(saved) => {
                        this.journal.error = None;
                        this.journal.status_message =
                            Some(format!("Laporan berhasil diekspor ke {}", saved.display()));
                    }
                    Err(err) => {
                        this.journal.error = Some(format!(
                            "Gagal mengekspor laporan (pilih nama file baru agar tidak menimpa): {err}"
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn copy_filtered_journal_pdfs(&mut self, cx: &mut Context<Self>) {
        let rows = self.visible_reviews(cx);
        if rows.is_empty() {
            return;
        }
        let sources: Vec<PathBuf> = rows.into_iter().map(|r| r.path).collect();
        let dir = default_export_dir(&self.journal.inputs);
        let picker = cx.prompt_for_new_path(&dir, Some("jurnal-terfilter"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest_dir))) = picker.await else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    copy_filtered_pdfs_no_overwrite(&sources, &dest_dir)
                        .map(|count| (count, dest_dir))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((count, folder)) => {
                        this.journal.error = None;
                        this.journal.status_message = Some(format!(
                            "{count} PDF terfilter disalin ke {} (berkas asli tidak diubah).",
                            folder.display()
                        ));
                    }
                    Err(err) => {
                        this.journal.error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_reviewed_pdf(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.journal.open = false;
        self.open_paths(vec![path], cx);
    }

    pub(super) fn render_journal_review(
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

        let header = div()
            .id("journal-review-header")
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(colors.border)
            .bg(colors.background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(Icon::new(IconName::GraduationCap).size(px(18.)))
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .child("Tinjau Kualitas Jurnal"),
                    )
                    .when(summary.total > 0, |el| {
                        el.child(
                            div()
                                .px_2()
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(colors.secondary)
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .child(format!(
                                    "{} / {} PDF",
                                    filtered_indices.len(),
                                    summary.total
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        Button::new("journal-pick-folder")
                            .small()
                            .primary()
                            .icon(IconName::FolderOpen)
                            .label("Pilih Folder…")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_journal_folder(cx))),
                    )
                    .child(
                        Button::new("journal-pick-pdfs")
                            .small()
                            .icon(IconName::FilePlus)
                            .label("Pilih PDF…")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_journal_pdfs(cx))),
                    )
                    .child(
                        Button::new("journal-toggle-recursive")
                            .small()
                            .ghost()
                            .selected(self.journal.recursive)
                            .label(if self.journal.recursive {
                                "Subfolder: Ya"
                            } else {
                                "Subfolder: Tidak"
                            })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.journal.recursive = !this.journal.recursive;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("journal-enrich-online")
                            .small()
                            .icon(IconName::Globe)
                            .label(if summary.pending_online > 0 {
                                format!("Lengkapi Online ({})", summary.pending_online)
                            } else {
                                "Lengkapi Online".into()
                            })
                            .tooltip(
                                "Kirim hanya DOI/judul ke OpenAlex & Crossref (PDF tidak diunggah)",
                            )
                            .disabled(busy || self.journal.reviews.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_online_enrichment(window, cx);
                            })),
                    )
                    .child(
                        Button::new("journal-toggle-db")
                            .small()
                            .ghost()
                            .selected(self.journal.db_panel_open)
                            .icon(IconName::Database)
                            .label(format!(
                                "Database ({}/{})",
                                self.journal.db_stats.scimago_count,
                                self.journal.db_stats.sinta_count
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.journal.db_panel_open = !this.journal.db_panel_open;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("journal-export-csv")
                            .small()
                            .ghost()
                            .icon(IconName::FileSpreadsheet)
                            .label("CSV")
                            .tooltip("Ekspor daftar terfilter ke CSV (Excel)")
                            .disabled(filtered_indices.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_journal_report(false, cx);
                            })),
                    )
                    .child(
                        Button::new("journal-export-md")
                            .small()
                            .ghost()
                            .icon(IconName::FileText)
                            .label("Markdown")
                            .tooltip("Ekspor tabel Markdown untuk catatan/tesis")
                            .disabled(filtered_indices.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_journal_report(true, cx);
                            })),
                    )
                    .child(
                        Button::new("journal-copy-filtered")
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .label("Salin Terfilter…")
                            .tooltip("Salin PDF terfilter ke folder baru (PDF asli tidak diubah)")
                            .disabled(filtered_indices.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.copy_filtered_journal_pdfs(cx);
                            })),
                    )
                    .child(
                        Button::new("journal-close")
                            .small()
                            .ghost()
                            .icon(IconName::X)
                            .label("Tutup")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_journal_review(cx);
                            })),
                    ),
            );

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
                "SCImagoJR: belum diisi (Q1–Q4 offline belum aktif)".into()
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
                "SINTA: belum diisi (impor CSV SINTA untuk S1–S6 lokal)".into()
            };
            div()
                .id("journal-db-panel")
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(colors.border)
                .bg(colors.secondary)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_xs().font_semibold().child(format!(
                            "{scimago_label}  ·  {sinta_label}  ·  Cache: {} PDF",
                            self.journal.db_stats.cached_papers
                        )))
                        .child(
                            div()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .child("Semua katalog disimpan lokal (SQLite). Pengecekan berkas PDF berjalan offline."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            Button::new("journal-download-scimago")
                                .small()
                                .icon(IconName::Download)
                                .label("Unduh SCImagoJR…")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.prompt_download_scimago(window, cx);
                                })),
                        )
                        .child(
                            Button::new("journal-import-scimago")
                                .small()
                                .icon(IconName::Upload)
                                .label("Impor CSV SCImago…")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.import_catalog_csv(false, cx);
                                })),
                        )
                        .child(
                            Button::new("journal-import-sinta")
                                .small()
                                .icon(IconName::Upload)
                                .label("Impor CSV SINTA…")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.import_catalog_csv(true, cx);
                                })),
                        )
                        .when(!self.journal.inputs.is_empty(), |el| {
                            el.child(
                                Button::new("journal-rescan")
                                    .small()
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
                                    .small()
                                    .ghost()
                                    .icon(IconName::Trash)
                                    .label("Bersihkan Cache")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_journal_cache(cx);
                                    })),
                            )
                        }),
                )
        });

        let filter_specs: [(&str, ReviewFilter, String); 7] = [
            (
                "jf-all",
                ReviewFilter::All,
                format!("Semua ({})", summary.total),
            ),
            ("jf-q1", ReviewFilter::Q1, format!("Q1 ({})", summary.q1)),
            ("jf-q2", ReviewFilter::Q2, format!("Q2 ({})", summary.q2)),
            (
                "jf-q3q4",
                ReviewFilter::Q3Q4,
                format!("Q3–Q4 ({})", summary.q3_q4),
            ),
            (
                "jf-s12",
                ReviewFilter::Sinta12,
                format!("SINTA 1–2 ({})", summary.sinta_1_2),
            ),
            (
                "jf-s36",
                ReviewFilter::Sinta36,
                format!("SINTA 3–6 ({})", summary.sinta_3_6),
            ),
            (
                "jf-unmatched",
                ReviewFilter::Unmatched,
                format!("Belum terdeteksi ({})", summary.unmatched),
            ),
        ];

        let sort_specs: [(&str, ReviewSort, &str); 4] = [
            ("js-rank", ReviewSort::Rank, "Peringkat"),
            ("js-cites", ReviewSort::Citations, "Sitasi"),
            ("js-year", ReviewSort::Year, "Tahun"),
            ("js-name", ReviewSort::FileName, "Nama"),
        ];

        let filter_bar = div()
            .id("journal-filter-bar")
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(colors.border)
            .child(div().flex().items_center().flex_wrap().gap_1().children(
                filter_specs.into_iter().map(|(id, filter, label)| {
                    Button::new(id)
                        .xsmall()
                        .ghost()
                        .selected(self.journal.filter == filter)
                        .label(label)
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
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.muted_foreground)
                                    .child("Urutkan:"),
                            )
                            .children(sort_specs.into_iter().map(|(id, sort, label)| {
                                Button::new(id)
                                    .xsmall()
                                    .ghost()
                                    .selected(self.journal.sort == sort)
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.journal.sort = sort;
                                        cx.notify();
                                    }))
                            })),
                    ),
            );

        let progress_bar = (self.journal.scanning
            || self.journal.enriching
            || self.journal.db_busy
            || self.journal.status_message.is_some()
            || self.journal.error.is_some())
        .then(|| {
            let done = self.journal.progress_done.load(Ordering::Relaxed);
            let total = self.journal.progress_total;
            let live_text = if self.journal.scanning && total > 0 {
                format!("Memindai halaman pertama PDF: {done} / {total}…")
            } else if self.journal.enriching && total > 0 {
                format!("Melengkapi metadata online (OpenAlex/Crossref): {done} / {total}…")
            } else if let Some(err) = &self.journal.error {
                err.clone()
            } else {
                self.journal.status_message.clone().unwrap_or_default()
            };
            let is_error = self.journal.error.is_some() && !busy;
            div()
                .id("journal-status-bar")
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py(px(6.))
                .border_b_1()
                .border_color(colors.border)
                .child(
                    div()
                        .text_xs()
                        .text_color(if is_error {
                            colors.danger
                        } else {
                            colors.muted_foreground
                        })
                        .child(live_text),
                )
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
                })
        });

        let main_body: AnyElement = if self.journal.reviews.is_empty() && !self.journal.scanning {
            div()
                .id("journal-empty-state")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(Icon::new(IconName::Award).size(px(40.)))
                .child(
                    div()
                        .text_base()
                        .font_semibold()
                        .child("Tinjau kualitas banyak jurnal PDF sekaligus"),
                )
                .child(
                    div()
                        .max_w(px(520.))
                        .text_sm()
                        .text_color(colors.muted_foreground)
                        .child(
                            "Pilih satu folder berisi paper (misalnya 40 PDF) atau beberapa PDF sekaligus. Origo membaca DOI/ISSN dari halaman pertama secara lokal untuk menampilkan peringkat SCImago (Q1–Q4) dan SINTA (S1–S6).",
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
                            "Tidak ada jurnal yang cocok dengan filter atau kata kunci saat ini.",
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
                        .unwrap_or_else(|| "Jurnal belum terdeteksi".into());
                    let sjr_sub = match (item.sjr, item.h_index) {
                        (Some(sjr), Some(h)) => Some(format!("SJR {sjr:.3} · H {h}")),
                        (Some(sjr), None) => Some(format!("SJR {sjr:.3}")),
                        (None, Some(h)) => Some(format!("H-Index {h}")),
                        (None, None) => None,
                    };
                    let year_str = item.year.map_or_else(|| "—".to_owned(), |y| y.to_string());
                    let cites_str = item
                        .citations
                        .map_or_else(|| "—".to_owned(), |c| c.to_string());

                    let mut badges = div()
                        .w(px(120.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1();
                    if let Some(q) = item.quartile {
                        let (bg, fg) = quartile_colors(q, dark);
                        badges = badges.child(render_badge(q.label(), bg, fg));
                    }
                    if let Some(s) = item.sinta {
                        let (bg, fg) = sinta_colors(s, dark);
                        badges = badges.child(render_badge(s.short_label(), bg, fg));
                    }
                    if item.quartile.is_none() && item.sinta.is_none() {
                        badges = badges.child(render_badge(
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
                            .gap_2()
                            .px_3()
                            .py_2()
                            .border_b_1()
                            .border_color(colors.border)
                            .when(selected, |el| el.bg(colors.secondary))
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
                                    .w(px(220.))
                                    .flex_shrink_0()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(div().text_xs().truncate().child(journal_display))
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
                                    .w(px(52.))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_right()
                                    .child(year_str),
                            )
                            .child(
                                div()
                                    .w(px(56.))
                                    .flex_shrink_0()
                                    .text_xs()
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
                        .gap_2()
                        .px_3()
                        .py(px(6.))
                        .border_b_1()
                        .border_color(colors.border)
                        .bg(colors.secondary)
                        .text_xs()
                        .font_semibold()
                        .text_color(colors.muted_foreground)
                        .child(div().w(px(120.)).flex_shrink_0().child("Peringkat"))
                        .child(div().flex_1().min_w_0().child("Judul & Nama Berkas"))
                        .child(div().w(px(220.)).flex_shrink_0().child("Jurnal / Metrik"))
                        .child(div().w(px(52.)).flex_shrink_0().text_right().child("Tahun"))
                        .child(
                            div()
                                .w(px(56.))
                                .flex_shrink_0()
                                .text_right()
                                .child("Sitasi"),
                        )
                        .child(div().w(px(54.)).flex_shrink_0().text_right().child("Aksi")),
                )
                .child(list_rows);

            let detail_pane = div()
                .id("journal-detail-pane")
                .w(px(330.))
                .flex_shrink_0()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.journal.detail_scroll)
                .border_l_1()
                .border_color(colors.border)
                .p_3()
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
                            Some(y) => format!("SCImago {} ({y})", q.label()),
                            None => format!("SCImago {}", q.label()),
                        };
                        badge_row = badge_row.child(render_badge(lbl, bg, fg));
                    }
                    if let Some(s) = item.sinta {
                        let (bg, fg) = sinta_colors(s, dark);
                        let lbl = match item.sinta_year {
                            Some(y) => format!("{} ({y})", s.label()),
                            None => s.label().to_owned(),
                        };
                        badge_row = badge_row.child(render_badge(lbl, bg, fg));
                    }
                    if item.quartile.is_none() && item.sinta.is_none() {
                        badge_row = badge_row.child(render_badge(
                            "Peringkat belum terdeteksi",
                            colors.secondary,
                            colors.muted_foreground,
                        ));
                    }

                    let source_note = match &item.match_source {
                        MatchSource::Error(msg) => format!("Gagal dibaca: {msg}"),
                        other => {
                            if item.from_cache {
                                format!("{} (cache lokal)", other.label())
                            } else {
                                other.label().to_owned()
                            }
                        }
                    };

                    let meta_rows: [(&str, String); 8] = [
                        (
                            "Jurnal",
                            item.journal_name.clone().unwrap_or_else(|| "—".into()),
                        ),
                        (
                            "SJR / H-Index",
                            format!(
                                "{} / {}",
                                item.sjr
                                    .map_or_else(|| "—".to_owned(), |v| format!("{v:.3}")),
                                item.h_index
                                    .map_or_else(|| "—".to_owned(), |h| h.to_string()),
                            ),
                        ),
                        (
                            "Tahun / Sitasi",
                            format!(
                                "{} / {}",
                                item.year.map_or_else(|| "—".to_owned(), |y| y.to_string()),
                                item.citations
                                    .map_or_else(|| "—".to_owned(), |c| c.to_string()),
                            ),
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
                            "Kategori",
                            item.categories.clone().unwrap_or_else(|| "—".into()),
                        ),
                        ("Sumber Deteksi", source_note),
                    ];

                    el.child(badge_row)
                        .child(div().text_sm().font_semibold().child(item.title.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .child(item.file_name.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    Button::new("journal-detail-open-pdf")
                                        .primary()
                                        .small()
                                        .icon(IconName::BookOpenCheck)
                                        .label("Buka PDF di Origo")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_reviewed_pdf(open_path.clone(), cx);
                                        })),
                                )
                                .child(
                                    Button::new("journal-detail-reveal")
                                        .small()
                                        .icon(IconName::FolderSearch)
                                        .label("Tampilkan di File Explorer")
                                        .on_click(move |_, _, _| {
                                            reveal_in_explorer(&reveal_path);
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .pt_2()
                                .border_t_1()
                                .border_color(colors.border)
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
                                        .child(div().text_xs().child(v))
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap_1()
                                .pt_2()
                                .border_t_1()
                                .border_color(colors.border)
                                .when_some(scimago_url, |el, url| {
                                    el.child(
                                        Button::new("journal-open-scimago")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::ExternalLink)
                                            .label("Cek SCImagoJR")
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
                                            .label("Cek SINTA")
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
            .children(progress_bar)
            .child(main_body)
            .into_any_element()
    }
}
