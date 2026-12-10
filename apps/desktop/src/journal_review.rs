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
    scanner::{MAX_DISCOVERED_PDFS, discover_pdfs, enrich_review_online, scan_single_pdf_offline},
    store::{BUNDLED_SCIMAGO_YEAR, JournalStore},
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
        let task = cx.background_executor().spawn(async move {
            let mut store = JournalStore::open(&dir)?;
            let _ = store.seed_bundled_scimago_if_empty()?;
            store.stats()
        });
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
                let mut store = match JournalStore::open(&store_dir_worker) {
                    Ok(s) => s,
                    Err(e) => return Err(e.to_string()),
                };
                let _ = store.seed_bundled_scimago_if_empty();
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

    fn restore_bundled_scimago_catalog(&mut self, cx: &mut Context<Self>) {
        if self.journal.is_busy() {
            return;
        }
        self.journal.cancel_active();
        let seq = self.journal.job_seq;
        self.journal.db_busy = true;
        self.journal.error = None;
        self.journal.status_message = Some(format!(
            "Memuat katalog bawaan SCImagoJR {BUNDLED_SCIMAGO_YEAR}…"
        ));
        cx.notify();

        let store_dir = self.journal_store_dir();
        let task = cx.background_executor().spawn(async move {
            let mut store = JournalStore::open(&store_dir).map_err(|e| e.to_string())?;
            let imported = store.restore_bundled_scimago().map_err(|e| e.to_string())?;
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
                            "Katalog bawaan SCImagoJR {BUNDLED_SCIMAGO_YEAR} aktif: {imported} jurnal tersimpan lokal."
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
}

#[path = "journal_review_ui.rs"]
mod ui;
