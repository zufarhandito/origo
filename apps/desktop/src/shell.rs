//! Window ownership, stable document identities and transactional close sequencing.
use crate::*;
use gpui::assets::IconName;
use gpui::component::{
    ActiveTheme, Disableable, Selectable, Theme, ThemeMode, WindowExt,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    empty::{
        Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant,
        EmptyTitle,
    },
    menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
    tab::Tab as DocumentTab,
};
use gpui::{AnyElement, Render, div};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub(super) const MAX_TABS: usize = 8;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TabId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ViewId(pub u64);
#[derive(Default)]
pub(super) struct WindowResources {
    pub templates_dir: Option<PathBuf>,
    pub templates_lock: Arc<std::sync::Mutex<()>>,
    pub export_owner: AtomicU64,
    pub modal_owner: AtomicU64,
    pub annotation_popup_owner: AtomicU64,
    pub closing: AtomicBool,
    pub tab_picker_open: AtomicBool,
    pub organizer_drawer: AtomicBool,
    pub tab_count: std::sync::atomic::AtomicUsize,
    pub metrics_sequence: Arc<AtomicU64>,
    pub metrics_lock: Arc<std::sync::Mutex<()>>,
    pub gpu_releases: Arc<AtomicU64>,
    pub gpu_release_errors: Arc<AtomicU64>,
}
pub(super) struct Tab {
    pub(super) id: TabId,
    pub(super) path: PathBuf,
    pub(super) session: Option<Entity<DocumentSession>>,
    pub(super) secondary: Option<Entity<DocumentSession>>,
    pub(super) preferred_secondary: bool,
    pub(super) dual_split: Option<split_view::SplitView>,
}
pub(super) struct CloseBatch {
    ids: Vec<TabId>,
    index: usize,
    waiting: bool,
    window: bool,
    previous: Option<TabId>,
    external_export: Option<(TabId, u64)>,
    session_snapshot: Option<crate::local_state::SessionSnapshot>,
    previous_split: Option<split_view::SplitView>,
}
pub(super) struct WindowShell {
    pub(super) tabs: Vec<Tab>,
    active: Option<TabId>,
    pub(super) next_id: u64,
    pub(super) sidecars: PathBuf,
    pub(super) renderer: PdfiumRenderer,
    pub(super) ocr: Entity<ocr::OcrJobs>,
    #[cfg(windows)]
    ocr_tray: Option<ocr_tray::OcrTray>,
    #[cfg(windows)]
    updater: Option<Entity<updates::Updater>>,
    pub(super) resources: Arc<WindowResources>,
    pub(super) page_budget: usize,
    pub(super) thumbnail_budget: usize,
    version: String,
    pub(super) metrics: Option<PathBuf>,
    focus: FocusHandle,
    tab_scroll: ScrollHandle,
    pub(super) handle: gpui::AnyWindowHandle,
    pub(super) opening: bool,
    pub(super) close: Option<CloseBatch>,
    pub(super) notice: Option<String>,
    favorites: std::collections::BTreeSet<String>,
    favorites_ready: bool,
    recents: Vec<PathBuf>,
    recents_ready: bool,
    recent_modified: HashMap<String, Option<std::time::SystemTime>>,
    recent_metadata_revision: u64,
    recents_revision: u64,
    recents_writer: Arc<std::sync::Mutex<u64>>,
    favorites_revision: u64,
    favorites_writer: Arc<std::sync::Mutex<u64>>,
    pending_preferences: usize,
    pub(super) state_dir: Option<PathBuf>,
    closed_tabs: std::collections::VecDeque<ClosedTab>,
    reopening_tab: Option<ClosedTab>,
    pub(super) tab_picker_open: bool,
    tab_picker_input: Entity<InputState>,
    tab_picker_selected: usize,
    tab_picker_scroll: ScrollHandle,
    session_ready: bool,
    pub(super) session_offer: Option<crate::local_state::SessionSnapshot>,
    pub(super) session_offer_dismissed: bool,
    restoring_session: Option<crate::local_state::SessionSnapshot>,
    session_last: Option<crate::local_state::SessionSnapshot>,
    session_writing: bool,
    session_queued: Option<crate::local_state::SessionSnapshot>,
    session_cleared: bool,
    split_view: Option<split_view::SplitView>,
    tab_picker_pairing: bool,
    pub(super) images_pdf: images_to_pdf::ImagesPdfState,
    pub(super) pdf_merge: pdf_shell_actions::PdfMergeState,
    pub(super) security: pdf_security::SecurityState,
    pub(super) compress: pdf_compress::CompressState,
    pub(super) redact: pdf_redact::RedactState,
    pub(super) page_box: pdf_crop::PageBoxState,
    pub(super) meta_flatten: pdf_metadata_flatten::MetaFlattenState,
    pub(super) quick_export: pdf_quick_export::QuickExportState,
    pub(super) journal: journal_review::JournalReviewState,
    pub(super) quick_capture_window: Option<gpui::AnyWindowHandle>,
    pub(super) pending_pdf_action: Option<ipc::PdfShellAction>,
    #[cfg(windows)]
    pub(super) shell_ext_dialog: Option<pdf_shell_actions::ShellExtDialog>,
    _ipc_guard: Option<ipc::IpcGuard>,
}

fn path_key(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}
fn capacity(count: usize, added: usize) -> bool {
    added <= MAX_TABS.saturating_sub(count)
}
impl WindowShell {
    pub fn new(window: &mut Window, cx: &mut App, options: ShellOptions) -> Entity<Self> {
        let ShellOptions {
            sidecars,
            page_budget,
            thumbnail_budget,
            version,
            metrics,
            state_dir,
            initial,
            ipc_guard,
            ipc_rx,
        } = options;
        cx.new(|cx| {
            let weak = cx.weak_entity();
            window.on_window_should_close(cx, move |_, cx| {
                weak.update(cx, |this: &mut Self, cx| this.begin_close(true, cx))
                    .unwrap_or(true)
            });
            let renderer = PdfiumRenderer::new(&sidecars);
            let ocr =
                cx.new(|_| ocr::OcrJobs::new(&sidecars, state_dir.as_deref(), renderer.clone()));
            cx.observe(&ocr, |this: &mut Self, _, cx| {
                #[cfg(windows)]
                this.sync_ocr_tray(cx);
                if this.close.is_some() {
                    this.advance_close(cx);
                }
                this.report(cx);
                cx.notify();
            })
            .detach();
            cx.subscribe(&ocr, |this: &mut Self, _, change, cx| {
                if let ocr::Change::Notice(message) = change {
                    this.notice = Some(message.clone());
                    cx.notify();
                }
            })
            .detach();
            let mut shell = Self {
                tabs: vec![],
                active: None,
                next_id: 1,
                renderer,
                ocr,
                #[cfg(windows)]
                ocr_tray: None,
                #[cfg(windows)]
                updater: None,
                sidecars,
                resources: Arc::new(WindowResources {
                    templates_dir: state_dir.clone(),
                    ..Default::default()
                }),
                page_budget,
                thumbnail_budget,
                version,
                metrics,
                focus: cx.focus_handle(),
                tab_scroll: ScrollHandle::new(),
                handle: window.window_handle(),
                opening: false,
                close: None,
                notice: None,
                favorites: Default::default(),
                favorites_ready: false,
                recents: vec![],
                recents_ready: false,
                recent_modified: HashMap::new(),
                recent_metadata_revision: 0,
                recents_revision: 0,
                recents_writer: Arc::default(),
                favorites_revision: 0,
                favorites_writer: Arc::default(),
                pending_preferences: 0,
                state_dir,
                closed_tabs: Default::default(),
                reopening_tab: None,
                tab_picker_open: false,
                tab_picker_input: cx.new(|cx| {
                    InputState::new(window, cx).placeholder("Cari nama PDF atau folder…")
                }),
                tab_picker_selected: 0,
                tab_picker_scroll: ScrollHandle::new(),
                session_ready: false,
                session_offer: None,
                session_offer_dismissed: false,
                restoring_session: None,
                session_last: None,
                session_writing: false,
                session_queued: None,
                session_cleared: false,
                split_view: None,
                tab_picker_pairing: false,
                images_pdf: images_to_pdf::ImagesPdfState::default(),
                pdf_merge: pdf_shell_actions::PdfMergeState::default(),
                security: pdf_security::SecurityState::default(),
                compress: pdf_compress::CompressState::default(),
                redact: pdf_redact::RedactState::default(),
                page_box: pdf_crop::PageBoxState::default(),
                meta_flatten: pdf_metadata_flatten::MetaFlattenState::default(),
                quick_export: pdf_quick_export::QuickExportState::default(),
                journal: journal_review::JournalReviewState::new(window, cx),
                quick_capture_window: None,
                pending_pdf_action: None,
                #[cfg(windows)]
                shell_ext_dialog: None,
                _ipc_guard: ipc_guard,
            };
            cx.subscribe(&shell.tab_picker_input, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.tab_picker_selected = 0;
                    cx.notify();
                }
            })
            .detach();
            cx.subscribe(&shell.journal.search_input, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            shell.load_favorites(cx);
            shell.load_recents(cx);
            shell.initialize_session_restore(initial.has_document_open(), cx);
            shell.focus.focus(window, cx);
            if shell.metrics.is_some() {
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(500))
                            .await;
                        if this.update(cx, |this, cx| this.report(cx)).is_err() {
                            break;
                        }
                    }
                })
                .detach();
            }
            if let Some(rx) = ipc_rx {
                let handle = window.window_handle();
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(150))
                            .await;
                        let mut pending = Vec::new();
                        loop {
                            match rx.try_recv() {
                                Ok(intent) => pending.push(intent),
                                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                            }
                        }
                        if pending.is_empty() {
                            continue;
                        }
                        for intent in pending {
                            let ok = handle
                                .update(cx, |_, window, cx| {
                                    window.activate_window();
                                    let _ = this.update(cx, |this, cx| {
                                        this.handle_launch_intent(intent, window, cx);
                                    });
                                })
                                .is_ok();
                            if !ok {
                                return;
                            }
                        }
                    }
                })
                .detach();
            }
            match initial {
                ipc::LaunchIntent::None => {}
                ipc::LaunchIntent::OpenPdf(path) => {
                    shell.open_paths(vec![path], cx);
                }
                ipc::LaunchIntent::PdfAction { path, action } => {
                    shell.open_pdf_with_action(path, action, cx);
                }
                ipc::LaunchIntent::PdfCombineOrganize(paths) => {
                    shell.combine_pdfs_in_organizer(paths, cx);
                }
                ipc::LaunchIntent::PdfCombineQuick(paths) => {
                    shell.quick_combine_pdfs(paths, cx);
                }
                ipc::LaunchIntent::ImagesToPdfDialog(paths) => {
                    let weak = cx.weak_entity();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.show_images_to_pdf_with_paths(paths, window, cx);
                        });
                    });
                }
                ipc::LaunchIntent::ImagesToPdfQuick(paths) => {
                    shell.quick_convert_images_to_pdf(paths, cx);
                }
                ipc::LaunchIntent::JournalReview(paths) => {
                    let weak = cx.weak_entity();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.show_journal_review(paths, window, cx);
                        });
                    });
                }
            }
            shell
        })
    }

    pub(super) fn handle_launch_intent(
        &mut self,
        intent: ipc::LaunchIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match intent {
            ipc::LaunchIntent::None => {}
            ipc::LaunchIntent::OpenPdf(path) => {
                self.open_paths(vec![path], cx);
            }
            ipc::LaunchIntent::PdfAction { path, action } => {
                self.open_pdf_with_action(path, action, cx);
            }
            ipc::LaunchIntent::PdfCombineOrganize(paths) => {
                self.combine_pdfs_in_organizer(paths, cx);
            }
            ipc::LaunchIntent::PdfCombineQuick(paths) => {
                self.quick_combine_pdfs(paths, cx);
            }
            ipc::LaunchIntent::ImagesToPdfDialog(paths) => {
                self.show_images_to_pdf_with_paths(paths, window, cx);
            }
            ipc::LaunchIntent::ImagesToPdfQuick(paths) => {
                self.quick_convert_images_to_pdf(paths, cx);
            }
            ipc::LaunchIntent::JournalReview(paths) => {
                self.show_journal_review(paths, window, cx);
            }
        }
    }
    pub(super) fn active_tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| Some(t.id) == self.active)
    }
    pub(super) fn session(&self) -> Option<Entity<DocumentSession>> {
        self.active_tab().and_then(Tab::preferred_session)
    }
    pub(super) fn report(&self, cx: &mut Context<Self>) {
        let Some(path) = self.metrics.clone() else {
            return;
        };
        let sessions: Vec<_> = self
            .tabs
            .iter()
            .flat_map(Tab::views)
            .map(|s| s.read(cx).diagnostics())
            .collect();
        let mut json = self
            .session()
            .map(|s| s.read(cx).diagnostics())
            .unwrap_or_else(|| {
                serde_json::json!({
                    "pageCount": 0, "activePage": 0, "tabId": 0, "queue": 0, "rendering": false,
                    "opening": false, "textLoading": false, "exporting": false, "dirty": false,
                    "pageCacheBytes": 0, "thumbnailCacheBytes": 0, "textCacheBytes": 0,
                    "selectedChars": 0, "copyingText": false, "transition": "Idle",
                })
            });
        let sum = |key: &str| sessions.iter().filter_map(|s| s[key].as_u64()).sum::<u64>();
        json["tabCount"] = serde_json::json!(self.tabs.len());
        json["tabOrder"] = serde_json::json!(self.tabs.iter().map(|t| t.id.0).collect::<Vec<_>>());
        json["starredTabIds"] = serde_json::json!(
            self.tabs
                .iter()
                .filter(|t| self.favorites.contains(&path_key(&t.path)))
                .map(|t| t.id.0)
                .collect::<Vec<_>>()
        );
        json["favoritesReady"] = serde_json::json!(self.favorites_ready);
        json["pendingPreferences"] = serde_json::json!(self.pending_preferences);
        json["closedTabCount"] = serde_json::json!(self.closed_tabs.len());
        json["tabPickerOpen"] = serde_json::json!(self.tab_picker_open);
        json["sessionReady"] = serde_json::json!(self.session_ready);
        json["sessionRestoreOffered"] = serde_json::json!(self.session_offer.is_some());
        json["sessionRecording"] = serde_json::json!(!self.session_cleared && self.session_ready);
        json["splitView"] = serde_json::json!(self.split_view.is_some());
        json["visibleViewIds"] = serde_json::json!(
            sessions
                .iter()
                .filter(|s| s["visible"] == true)
                .map(|s| s["viewId"].clone())
                .collect::<Vec<_>>()
        );
        json["splitGeometry"] = serde_json::json!(self.split_view.as_ref().map(|s| (
            s.origin_x,
            s.divider_x,
            s.width,
            s.dragging
        )));
        json["visibleTabIds"] = serde_json::json!(
            self.tabs
                .iter()
                .filter(|t| t.views().any(|s| s.read(cx).visible_for_render))
                .map(|t| t.id.0)
                .collect::<Vec<_>>()
        );
        json["tabsOpening"] = serde_json::json!(self.opening);
        json["closingTabs"] = serde_json::json!(self.close.is_some());
        json["windowExportOwner"] =
            serde_json::json!(self.resources.export_owner.load(Ordering::SeqCst));
        json["totalPageCacheBytes"] = serde_json::json!(sum("pageCacheBytes"));
        json["totalThumbnailCacheBytes"] = serde_json::json!(sum("thumbnailCacheBytes"));
        json["totalTextCacheBytes"] = serde_json::json!(sum("textCacheBytes"));
        json["ocrBatch"] = self.ocr.read(cx).batch_diagnostics();
        #[cfg(windows)]
        {
            json["ocrInTray"] = serde_json::json!(self.ocr_tray.is_some());
        }
        json["totalCopyBufferBytes"] = serde_json::json!(sum("copyBufferBytes"));
        json["totalGpuImages"] = serde_json::json!(sum("gpuImages"));
        json["windowGpuReleases"] =
            serde_json::json!(self.resources.gpu_releases.load(Ordering::SeqCst));
        json["windowGpuReleaseErrors"] =
            serde_json::json!(self.resources.gpu_release_errors.load(Ordering::SeqCst));
        json["inactiveCacheBytes"] = serde_json::json!(
            sessions
                .iter()
                .filter(|s| s["visible"] == false)
                .map(|s| {
                    [
                        "pageCacheBytes",
                        "thumbnailCacheBytes",
                        "textCacheBytes",
                        "copyBufferBytes",
                    ]
                    .iter()
                    .filter_map(|key| s[*key].as_u64())
                    .sum::<u64>()
                })
                .sum::<u64>()
        );
        json["inactiveGpuImages"] = serde_json::json!(
            sessions
                .iter()
                .filter(|s| s["visible"] == false)
                .filter_map(|s| s["gpuImages"].as_u64())
                .sum::<u64>()
        );
        json["nativeActiveDocuments"] =
            serde_json::json!(self.renderer.session_stats().active_documents);
        json["imagesPdfDialog"] = serde_json::json!(self.images_pdf.dialog.is_some());
        json["imagesPdfRunning"] = serde_json::json!(self.images_pdf.job.is_some());
        json["imagesPdfTotal"] =
            serde_json::json!(self.images_pdf.job.as_ref().map_or(0, |j| j.total));
        json["imagesPdfDone"] = serde_json::json!(
            self.images_pdf
                .job
                .as_ref()
                .map_or(0, |j| j.done.load(Ordering::SeqCst))
        );
        json["imagesPdfCompleted"] = serde_json::json!(self.images_pdf.completed);
        json["imagesPdfSuccess"] = serde_json::json!(self.images_pdf.success);
        json["imagesPdfPages"] = serde_json::json!(self.images_pdf.pages);
        json["pdfMergeRunning"] = serde_json::json!(self.pdf_merge.job.is_some());
        json["pdfMergeCompleted"] = serde_json::json!(self.pdf_merge.completed);
        json["pdfMergeSuccess"] = serde_json::json!(self.pdf_merge.success);
        json["pdfMergePages"] = serde_json::json!(self.pdf_merge.pages);
        json["securityDialog"] = serde_json::json!(self.security.dialog.is_some());
        json["passwordPromptDialog"] = serde_json::json!(self.security.password_prompt.is_some());
        json["passwordPromptError"] = serde_json::json!(
            self.security
                .password_prompt
                .as_ref()
                .is_some_and(|d| d.error.is_some())
        );
        json["securityRunning"] = serde_json::json!(self.security.job.is_some());
        json["securityCompleted"] = serde_json::json!(self.security.completed);
        json["securitySuccess"] = serde_json::json!(self.security.success);
        json["compressDialog"] = serde_json::json!(self.compress.dialog.is_some());
        json["compressRunning"] = serde_json::json!(self.compress.job.is_some());
        json["compressCompleted"] = serde_json::json!(self.compress.completed);
        json["compressSuccess"] = serde_json::json!(self.compress.success);
        json["compressBeforeBytes"] = serde_json::json!(self.compress.last_before_bytes);
        json["compressAfterBytes"] = serde_json::json!(self.compress.last_after_bytes);
        json["journalReviewOpen"] = serde_json::json!(self.journal.open);
        json["journalReviewCount"] = serde_json::json!(self.journal.reviews.len());
        json["journalReviewScanning"] = serde_json::json!(self.journal.scanning);
        json["journalReviewScimagoCount"] = serde_json::json!(self.journal.db_stats.scimago_count);
        json["journalReviewSintaCount"] = serde_json::json!(self.journal.db_stats.sinta_count);
        json["sessions"] = serde_json::json!(sessions);
        let sequence = self.resources.metrics_sequence.clone();
        let number = sequence.fetch_add(1, Ordering::SeqCst) + 1;
        let lock = self.resources.metrics_lock.clone();
        cx.background_executor()
            .spawn(async move {
                if let Ok(_guard) = lock.lock()
                    && sequence.load(Ordering::SeqCst) == number
                {
                    let _ = std::fs::write(path, json.to_string());
                }
            })
            .detach();
    }
    pub(super) fn modal(&self, cx: &App) -> bool {
        self.resources.modal_owner.load(Ordering::SeqCst) != 0
            || self.security.dialog.is_some()
            || self.security.password_prompt.is_some()
            || self.compress.dialog.is_some()
            || self.redact.dialog.is_some()
            || self.page_box.dialog.is_some()
            || self.meta_flatten.has_dialog()
            || self.quick_export.has_dialog()
            || self.tabs.iter().flat_map(Tab::views).any(|s| {
                let s = s.read(cx);
                s.error_popup
                    || s.split_dialog.is_some()
                    || s.page_numbers_dialog.is_some()
                    || s.watermark_dialog.is_some()
                    || s.transition.active()
            })
    }
    pub(super) fn choose_open(&mut self, cx: &mut Context<Self>) {
        if self.opening || self.close.is_some() || self.modal(cx) {
            return;
        }
        self.opening = true;
        self.tab_picker_open = false;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Pilih PDF (maksimal 8 tab)".into()),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.opening = false;
                match result {
                    Ok(Ok(Some(paths))) => this.open_paths(paths, cx),
                    Ok(Ok(None)) => cx.notify(),
                    _ => {
                        this.notice = Some("Dialog file gagal dibuka.".into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn open_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.opening || self.close.is_some() {
            return;
        }
        if paths.is_empty() {
            return;
        }
        self.session_offer = None;
        self.session_offer_dismissed = true;
        self.opening = true;
        let task = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .map(|p| dunce::canonicalize(&p).map_err(|e| format!("{}: {e}", p.display())))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let paths = task.await;
            let _ = this.update(cx, |this, cx| this.reserve_paths(paths, cx));
        })
        .detach();
        cx.notify();
    }
    fn reserve_paths(&mut self, results: Vec<Result<PathBuf, String>>, cx: &mut Context<Self>) {
        // Source-change invalidation requires reopening, rather than focusing an
        // unusable old session forever. Only discard an already-invalidated tab.
        let reopening: Vec<_> = results
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .map(|p| path_key(p))
            .collect();
        self.tabs.retain(|tab| {
            !(reopening.contains(&path_key(&tab.path))
                && tab.session.as_ref().is_some_and(|s| {
                    let s = s.read(cx);
                    s.workspace.is_none() && !s.export.running && !s.opening
                }))
        });
        if !self.tabs.iter().any(|t| Some(t.id) == self.active) {
            self.active = None;
        }
        let mut failures = vec![];
        let mut paths = vec![];
        let mut first_existing = None;
        for result in results {
            match result {
                Err(e) => failures.push(e),
                Ok(path) => {
                    if let Some(tab) = self
                        .tabs
                        .iter()
                        .find(|t| path_key(&t.path) == path_key(&path))
                    {
                        first_existing.get_or_insert(tab.id);
                    } else if !paths
                        .iter()
                        .any(|p: &PathBuf| path_key(p) == path_key(&path))
                    {
                        paths.push(path);
                    }
                }
            }
        }
        if !capacity(self.tabs.len(), paths.len()) {
            self.opening = false;
            self.reopening_tab = None;
            self.pending_pdf_action = None;
            self.finish_session_restore(cx);
            self.notice = Some(format!(
                "Maksimal 8 tab. Tersisa {} slot; tutup tab atau pilih lebih sedikit PDF.",
                MAX_TABS - self.tabs.len()
            ));
            cx.notify();
            return;
        }
        if paths.is_empty() {
            self.opening = false;
            if let Some(id) = first_existing {
                self.activate(id, cx);
                self.trigger_pending_pdf_action(cx);
                if self.reopening_tab.take().is_some() {
                    self.closed_tabs.pop_back();
                }
            } else {
                self.pending_pdf_action = None;
            }
            self.reopening_tab = None;
            self.finish_session_restore(cx);
            self.notice = (!failures.is_empty()).then(|| failures.join("\n"));
            cx.notify();
            return;
        }
        let mut jobs = vec![];
        for path in paths {
            let id = TabId(self.next_id);
            self.next_id += 1;
            self.tabs.push(Tab {
                id,
                path: path.clone(),
                session: None,
                secondary: None,
                preferred_secondary: false,
                dual_split: None,
            });
            jobs.push((id, path));
        }
        enum OpenOutcome {
            Opened(pdf_domain::Workspace),
            PasswordRequired(PathBuf),
            Failed(String),
        }
        let renderer = self.renderer.clone();
        self.resources
            .tab_count
            .store(self.tabs.len(), Ordering::SeqCst);
        let task = cx.background_executor().spawn(async move {
            jobs.into_iter()
                .map(|(id, path)| {
                    let outcome = match pdf_application::open_document(
                        &renderer,
                        &path,
                        pdf_domain::SourceId(id.0 << 32),
                    )
                    .and_then(|w| {
                        let actual = pdf_platform::fingerprint(&path)
                            .map_err(|_| pdf_application::RenderError::SourceChanged)?;
                        if actual != w.source().fingerprint {
                            return Err(pdf_application::RenderError::SourceChanged);
                        }
                        Ok(w)
                    }) {
                        Ok(w) => OpenOutcome::Opened(w),
                        Err(pdf_application::RenderError::PasswordRequired) => {
                            renderer.clear_password(&path);
                            OpenOutcome::PasswordRequired(path)
                        }
                        Err(e) => OpenOutcome::Failed(format!("{}: {e}", path.display())),
                    };
                    (id, outcome)
                })
                .collect::<Vec<_>>()
        });
        let handle = self.handle;
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    let mut first = None;
                    let mut password_paths = Vec::new();
                    for (id, outcome) in results {
                        match outcome {
                            OpenOutcome::Opened(workspace) => {
                                let owner = cx.weak_entity();
                                let session = DocumentSession::new(
                                    window,
                                    cx,
                                    &this.sidecars,
                                    this.renderer.clone(),
                                    this.page_budget,
                                    this.thumbnail_budget,
                                    this.metrics.clone(),
                                    owner,
                                    this.resources.clone(),
                                    this.ocr.clone(),
                                    id,
                                    ViewId(id.0 * 2),
                                );
                                session.update(cx, |s, cx| s.install_workspace(workspace, cx));
                                if let Some(path) = this
                                    .tabs
                                    .iter()
                                    .find(|t| t.id == id)
                                    .map(|t| t.path.clone())
                                {
                                    this.record_recent(path, cx);
                                }
                                this.finish_reopen(id, &session, cx);
                                this.apply_session_position(id, &session, cx);
                                this.observe_document_view(&session, id, true, cx);
                                if let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) {
                                    tab.session = Some(session);
                                }
                                first.get_or_insert(id);
                            }
                            OpenOutcome::PasswordRequired(path) => {
                                this.tabs.retain(|t| t.id != id);
                                password_paths.push(path);
                            }
                            OpenOutcome::Failed(e) => {
                                failures.push(e);
                                this.tabs.retain(|t| t.id != id);
                            }
                        }
                    }
                    this.opening = false;
                    this.reopening_tab = None;
                    this.resources
                        .tab_count
                        .store(this.tabs.len(), Ordering::SeqCst);
                    this.notice = (!failures.is_empty())
                        .then(|| format!("PDF yang gagal dibuka:\n{}", failures.join("\n")));
                    if let Some(id) = first.or(first_existing) {
                        this.activate(id, cx);
                        this.trigger_pending_pdf_action(cx);
                    } else if password_paths.is_empty()
                        && this.security.pending_passwords.is_empty()
                    {
                        this.pending_pdf_action = None;
                    }
                    this.finish_session_restore(cx);
                    if !password_paths.is_empty() {
                        for path in password_paths {
                            this.queue_password_prompt(path, window, cx);
                        }
                    } else if !this.security.pending_passwords.is_empty() {
                        this.show_next_password_prompt(window, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn park_same_document_split(&mut self) {
        if let Some(mut split) = self.split_view.take()
            && split.is_same_document()
        {
            split.dragging = false;
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == split.ids[0]) {
                tab.dual_split = Some(split);
            }
        }
    }
    pub(super) fn activate(&mut self, id: TabId, cx: &mut Context<Self>) {
        if !self.tabs.iter().any(|t| t.id == id && t.session.is_some()) {
            return;
        }
        self.tab_picker_open = false;
        self.tab_picker_pairing = false;
        self.journal.open = false;
        if let Some(ids) = self.split_view.as_ref().map(|s| s.ids) {
            match split_view::split_switch_action(ids, id) {
                split_view::SplitSwitchAction::Keep => {}
                split_view::SplitSwitchAction::ParkSameDocument => self.park_same_document_split(),
                split_view::SplitSwitchAction::ClearCrossDocument => self.split_view = None,
            }
        }
        if self.split_view.is_none()
            && let Some(mut saved) = self
                .tabs
                .iter_mut()
                .find(|t| t.id == id)
                .and_then(|t| t.dual_split.take())
        {
            let ready = self.tabs.iter().find(|t| t.id == id).is_some_and(|t| {
                t.session
                    .as_ref()
                    .is_some_and(|s| s.read(cx).workspace.is_some())
                    && t.secondary
                        .as_ref()
                        .is_some_and(|s| s.read(cx).workspace.is_some())
            });
            if ready {
                saved.dragging = false;
                self.split_view = Some(saved);
            }
        }
        self.active = Some(id);
        self.sync_visible_sessions(cx);
        if let Some(session) = self.session() {
            let focus = session.read(cx).focus.clone();
            let handle = self.handle;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| focus.focus(window, cx));
            });
        }
        if let Some(index) = self.tabs.iter().position(|t| t.id == id) {
            self.tab_scroll.scroll_to_item(index);
        }
        cx.notify();
    }
    fn switch(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self.close.is_none() && !self.modal(cx) {
            self.activate(id, cx);
        }
    }
    fn cycle(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let ids: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.session.is_some())
            .map(|t| t.id)
            .collect();
        if ids.is_empty() {
            return;
        }
        let index = ids
            .iter()
            .position(|id| Some(*id) == self.active)
            .unwrap_or(0);
        let next = if backwards {
            (index + ids.len() - 1) % ids.len()
        } else {
            (index + 1) % ids.len()
        };
        self.switch(ids[next], cx);
    }
    fn begin_close(&mut self, window: bool, cx: &mut Context<Self>) -> bool {
        self.begin_close_target(window, None, cx)
    }
    fn begin_close_target(
        &mut self,
        window: bool,
        target: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let ids = if window {
            self.tabs.iter().map(|t| t.id).collect()
        } else {
            target.or(self.active).into_iter().collect()
        };
        self.begin_close_ids(window, ids, cx)
    }
    fn begin_close_ids(&mut self, window: bool, ids: Vec<TabId>, cx: &mut Context<Self>) -> bool {
        if self.close.is_some()
            || self.opening
            || self.modal(cx)
            || self
                .tabs
                .iter()
                .flat_map(Tab::views)
                .any(|s| s.read(cx).opening || s.read(cx).workspace.importing())
        {
            return false;
        }
        let ids: Vec<_> = ids
            .into_iter()
            .filter(|id| self.tabs.iter().any(|t| t.id == *id))
            .collect();
        if ids.is_empty() && !window {
            return false;
        }
        let session_snapshot = (window && self.session_ready && self.session_offer.is_none())
            .then(|| self.capture_session(cx));
        self.resources.closing.store(true, Ordering::SeqCst);
        self.tab_picker_open = false;
        self.close = Some(CloseBatch {
            ids,
            index: 0,
            waiting: false,
            window,
            previous: self.active,
            external_export: None,
            session_snapshot,
            previous_split: self.split_view.clone(),
        });
        self.advance_close(cx);
        false
    }
    fn cancel_close(&mut self, cx: &mut Context<Self>) {
        let batch = self.close.take();
        let previous = batch.as_ref().and_then(|b| b.previous);
        self.park_same_document_split();
        if let Some(previous_split) = batch.and_then(|b| b.previous_split) {
            if previous_split.is_same_document()
                && let Some(tab) = self.tabs.iter_mut().find(|t| t.id == previous_split.ids[0])
            {
                tab.dual_split = None;
            }
            self.split_view = Some(previous_split);
        }
        self.resources.closing.store(false, Ordering::SeqCst);
        let mut prompt = false;
        for tab in &self.tabs {
            if let Some(s) = &tab.session {
                s.update(cx, |s, cx| {
                    if s.transition.active() {
                        if s.transition.phase == transitions::Phase::Prompt {
                            prompt = true;
                            s.clear_modal();
                        }
                        s.cancel_transition(cx);
                    }
                    s.close_approved = false;
                    cx.notify();
                });
            }
        }
        if prompt {
            let handle = self.handle;
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, w, cx| w.close_dialog(cx));
            });
        }
        if let Some(id) = previous {
            self.activate(id, cx);
        }
        cx.notify();
    }
    pub(super) fn advance_close(&mut self, cx: &mut Context<Self>) {
        loop {
            let Some(batch) = &self.close else {
                return;
            };
            if batch.index == batch.ids.len() {
                if let Some(snapshot) = self.close.as_mut().and_then(|b| b.session_snapshot.take())
                {
                    self.persist_session(snapshot, cx);
                }
                if self.pending_preferences != 0 {
                    return;
                }
                if self.close.as_ref().is_some_and(|b| b.window) && self.images_pdf.job.is_some() {
                    self.notice = Some(
                        "Menunggu konversi Gambar ke PDF selesai sebelum menutup jendela. Gunakan Batal ekspor atau Tetap di aplikasi.".into(),
                    );
                    cx.notify();
                    return;
                }
                if self.close.as_ref().is_some_and(|b| b.window) && self.compress.job.is_some() {
                    self.notice = Some(
                        "Menunggu kompresi PDF selesai sebelum menutup jendela. Gunakan Batal atau Tetap di aplikasi.".into(),
                    );
                    cx.notify();
                    return;
                }
                if self.close.as_ref().is_some_and(|b| b.window) && self.redact.job.is_some() {
                    self.notice = Some(
                        "Menunggu sensor permanen PDF selesai sebelum menutup jendela. Gunakan Batal atau Tetap di aplikasi.".into(),
                    );
                    cx.notify();
                    return;
                }
                if self.close.as_ref().is_some_and(|b| b.window) && self.page_box.job.is_some() {
                    self.notice = Some(
                        "Menunggu crop / penyesuaian kertas selesai sebelum menutup jendela. Gunakan Batal atau Tetap di aplikasi.".into(),
                    );
                    cx.notify();
                    return;
                }
                if self.close.as_ref().is_some_and(|b| b.window) && self.meta_flatten.job.is_some()
                {
                    self.notice = Some(
                        "Menunggu proses Flatten / Metadata PDF selesai sebelum menutup jendela. Gunakan Batal atau Tetap di aplikasi.".into(),
                    );
                    cx.notify();
                    return;
                }
                if self.close.as_ref().is_some_and(|b| b.window) && self.quick_export.job.is_some()
                {
                    self.notice = Some(
                        "Menunggu ekspor teks / ekstraksi gambar selesai sebelum menutup jendela. Gunakan Batal atau Tetap di aplikasi.".into(),
                    );
                    cx.notify();
                    return;
                }
                if let Some(batch) = &self.close
                    && self.ocr.update(cx, |ocr, cx| ocr.stop_tabs(&batch.ids, cx))
                {
                    return;
                }
                let Some(batch) = self.close.take() else {
                    return;
                };
                if !batch.window {
                    self.remember_closed(&batch.ids, cx);
                }
                if self
                    .split_view
                    .as_ref()
                    .is_some_and(|s| s.ids.iter().any(|id| batch.ids.contains(id)))
                {
                    self.split_view = None;
                }
                for tab in &self.tabs {
                    if batch.ids.contains(&tab.id) {
                        self.renderer.clear_password(&tab.path);
                        for s in tab.views() {
                            s.update(cx, |s, cx| {
                                s.active = false;
                                s.visible_for_render = false;
                                s.annotation.draft = None;
                                s.close_annotation_popups(cx);
                                s.invalidate_work();
                                s.clear_bitmaps(cx);
                            });
                        }
                    }
                }
                self.tabs.retain(|t| !batch.ids.contains(&t.id));
                self.resources
                    .tab_count
                    .store(self.tabs.len(), Ordering::SeqCst);
                self.active = self
                    .active
                    .filter(|id| self.tabs.iter().any(|t| t.id == *id));
                self.resources.closing.store(false, Ordering::SeqCst);
                if !batch.window {
                    self.checkpoint_session(cx);
                }
                if batch.window {
                    self.close_quick_capture_window(cx);
                    let handle = self.handle;
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    });
                } else if let Some(id) = self
                    .active
                    .or(batch
                        .previous
                        .filter(|id| self.tabs.iter().any(|t| t.id == *id)))
                    .or_else(|| {
                        batch
                            .previous_split
                            .as_ref()
                            .and_then(|split| {
                                split
                                    .ids
                                    .iter()
                                    .find(|id| self.tabs.iter().any(|t| t.id == **id))
                            })
                            .copied()
                    })
                    .or_else(|| self.tabs.first().map(|t| t.id))
                {
                    self.activate(id, cx);
                }
                cx.notify();
                return;
            }
            let id = batch.ids[batch.index];
            let waiting = batch.waiting;
            if let Some((owner, completed)) = batch.external_export {
                if let Some(s) = self
                    .tabs
                    .iter()
                    .find(|t| t.id == owner)
                    .and_then(|t| t.session.as_ref())
                {
                    let s = s.read(cx);
                    if s.export.running {
                        return;
                    }
                    if s.export.completed <= completed || !s.export.success {
                        self.cancel_close(cx);
                        return;
                    }
                }
                if let Some(b) = &mut self.close {
                    b.external_export = None;
                }
            }
            let Some(session) = self
                .tabs
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.session.clone())
            else {
                self.cancel_close(cx);
                return;
            };
            if waiting {
                let s = session.read(cx);
                if s.close_approved {
                    if let Some(b) = &mut self.close {
                        b.index += 1;
                        b.waiting = false;
                    }
                    continue;
                }
                if !s.transition.active() {
                    self.cancel_close(cx);
                }
                return;
            }
            let s = session.read(cx);
            let owner = self.resources.export_owner.load(Ordering::SeqCst);
            if owner != 0 && owner != id.0 && s.workspace.as_ref().is_some_and(|w| w.is_dirty()) {
                let completed = self
                    .tabs
                    .iter()
                    .find(|t| t.id.0 == owner)
                    .and_then(|t| t.session.as_ref())
                    .map(|s| s.read(cx).export.completed)
                    .unwrap_or(0);
                if let Some(b) = &mut self.close {
                    b.external_export = Some((TabId(owner), completed));
                }
                self.notice = Some("Menunggu slot ekspor sebelum menyimpan tab. Gunakan Tetap di aplikasi untuk membatalkan penutupan.".into());
                cx.notify();
                return;
            }
            if self.resources.modal_owner.load(Ordering::SeqCst) != 0 {
                return;
            }
            if s.export.running || s.workspace.as_ref().is_some_and(|w| w.is_dirty()) {
                self.activate(id, cx);
            }
            let ready = session.update(cx, |s, cx| {
                s.close_approved = false;
                s.request_close(cx)
            });
            if let Some(b) = &mut self.close {
                if ready {
                    b.index += 1;
                } else {
                    b.waiting = true;
                }
            }
        }
    }
}

pub(super) struct ShellOptions {
    pub sidecars: PathBuf,
    pub page_budget: usize,
    pub thumbnail_budget: usize,
    pub version: String,
    pub metrics: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    pub initial: ipc::LaunchIntent,
    pub ipc_guard: Option<ipc::IpcGuard>,
    pub ipc_rx: Option<std::sync::mpsc::Receiver<ipc::LaunchIntent>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuAction {
    Open,
    Reopen,
    ClearSession,
    ClearOcr,
    OcrBatch,
    OcrExport,
    #[cfg(windows)]
    HideOcrTray,
    Compare,
    ExitCompare,
    DuplicateView,
    Save,
    Print,
    Close,
    Quit,
    Undo,
    Redo,
    Copy,
    Find,
    Select,
    Clear,
    Sidebar,
    Panel,
    First,
    Previous,
    Next,
    Last,
    FitPage,
    FitWidth,
    Light,
    Dark,
    Organize,
    Import,
    Extract,
    Split,
    Png,
    ExportTxt,
    ExtractImages,
    ImagesToPdf,
    QuickCapture,
    Optimize,
    CompressPdf,
    RedactPdf,
    CropPaper,
    FlattenPdf,
    EditMetadata,
    JournalReview,
    PageNumbers,
    Watermark,
    EncryptPdf,
    DecryptPdf,
    #[cfg(windows)]
    ShellIntegration,
    Help,
    #[cfg(windows)]
    CheckUpdates,
    About,
}
impl WindowShell {
    #[cfg(windows)]
    pub(super) fn attach_updater(
        &mut self,
        updater: Entity<updates::Updater>,
        cx: &mut Context<Self>,
    ) {
        self.updater = Some(updater);
        cx.notify();
    }

    fn action(&mut self, action: MenuAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(action, cx) {
            return;
        }
        use MenuAction::*;
        match action {
            Reopen => self.reopen_tab(cx),
            ClearSession => self.clear_session_history(cx),
            #[cfg(windows)]
            HideOcrTray => self.hide_to_ocr_tray(window, cx),
            #[cfg(windows)]
            CheckUpdates => {
                if let Some(updater) = &self.updater {
                    updater.update(cx, |updater, cx| updater.check_manually(cx));
                }
            }
            #[cfg(windows)]
            ShellIntegration => self.show_shell_integration_dialog(window, cx),
            ClearOcr => {
                let reply = window.prompt(
                    gpui::PromptLevel::Warning,
                    "Hapus hasil OCR lokal?",
                    Some("Teks OCR yang tersimpan akan dihapus dari komputer ini."),
                    &["Hapus", "Batal"],
                    cx,
                );
                let ocr = self.ocr.downgrade();
                cx.spawn(async move |_, cx| {
                    if reply.await == Ok(0) {
                        let _ = ocr.update(cx, |ocr, cx| ocr.clear(cx));
                    }
                })
                .detach();
            }
            Compare => self.choose_comparison(window, cx),
            ExitCompare => self.exit_comparison(cx),
            DuplicateView => self.duplicate_view(window, cx),
            Open => self.choose_open(cx),
            ImagesToPdf => self.show_images_to_pdf(window, cx),
            QuickCapture => self.open_quick_capture(window, cx),
            CompressPdf => self.show_compress_pdf(window, cx),
            RedactPdf => self.show_redact_pdf(window, cx),
            CropPaper => self.show_crop_paper_dialog(window, cx),
            FlattenPdf => self.show_flatten_pdf(window, cx),
            EditMetadata => self.show_metadata_editor(window, cx),
            JournalReview => self.show_journal_review(Vec::new(), window, cx),
            ExportTxt => self.show_txt_export_dialog(window, cx),
            ExtractImages => self.show_extract_images_dialog(window, cx),
            EncryptPdf => self.show_encrypt_pdf(window, cx),
            DecryptPdf => self.show_decrypt_pdf(window, cx),
            Close => {
                self.begin_close(false, cx);
            }
            Quit => {
                if self.begin_close(true, cx) {
                    window.remove_window();
                }
            }
            Light | Dark => Theme::change(
                if matches!(action, Light) {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                },
                Some(window),
                cx,
            ),
            Help | About => {
                let message = if matches!(action, Help) {
                    "Ctrl+O Buka PDF · Ctrl+W Tutup tab · Ctrl+Tab / Ctrl+Shift+Tab Pindah tab\nCtrl+Shift+S Simpan sebagai · Ctrl+Shift+O Impor PDF\nCtrl+Z / Ctrl+Y Undo / Redo · Ctrl+C Salin\nCtrl+F Cari teks · F3 / Shift+F3 Hasil berikutnya / sebelumnya\nCtrl+G Halaman · Ctrl+0 Fit halaman · Ctrl+1 Fit lebar".to_owned()
                } else {
                    format!(
                        "Origo {}\nPengatur PDF lokal untuk Windows. Ekspor disimpan ke file baru.",
                        self.version
                    )
                };
                let message: gpui::SharedString = message.into();
                window.open_alert_dialog(cx, move |d, _, _| {
                    d.title(if matches!(action, Help) {
                        "Shortcut"
                    } else {
                        "Tentang Origo"
                    })
                    .description(message.clone())
                    .centered()
                });
            }
            _ => {
                if let Some(s) = self.session() {
                    s.update(cx, |s, cx| match action {
                        Print => s.show_print(window, cx),
                        Save => s.start_export(pdf_application::export::ExportScope::All, cx),
                        Undo | Redo => s.history(matches!(action, Redo), cx),
                        Copy => s.copy_text(cx),
                        Find => s.show_search(window, cx),
                        OcrBatch => s.start_ocr_batch(cx),
                        OcrExport => {
                            s.start_export(pdf_application::export::ExportScope::Searchable, cx)
                        }
                        Select | Clear => {
                            if s.mode == ViewerMode::Organize {
                                s.select_all_pages(matches!(action, Select), cx);
                            } else if matches!(action, Clear) {
                                s.clear_selection(cx);
                            }
                        }
                        Sidebar => {
                            s.toggle_sidebar(cx);
                        }
                        Panel => s.set_mode(
                            if s.mode == ViewerMode::Organize {
                                ViewerMode::Read
                            } else {
                                ViewerMode::Organize
                            },
                            window,
                            cx,
                        ),
                        Organize => s.set_mode(ViewerMode::Organize, window, cx),
                        Import => s.import_pdf(cx),
                        Extract => {
                            s.start_export(pdf_application::export::ExportScope::Selected, cx)
                        }
                        Split => s.show_split(window, cx),
                        Png => s.show_png(window, cx),
                        Optimize => {
                            s.start_export(pdf_application::export::ExportScope::Optimized, cx)
                        }
                        PageNumbers => s.show_page_numbers(window, cx),
                        Watermark => s.show_watermark(window, cx),
                        FitPage | FitWidth => s.set_zoom(
                            if matches!(action, FitPage) {
                                Zoom::FitPage
                            } else {
                                Zoom::FitWidth
                            },
                            cx,
                        ),
                        First => s.navigate(Direction::First, cx),
                        Previous => s.navigate(Direction::Previous, cx),
                        Next => s.navigate(Direction::Next, cx),
                        Last => s.navigate(Direction::Last, cx),
                        _ => {}
                    });
                }
            }
        }
    }
    fn enabled(&self, action: MenuAction, cx: &App) -> bool {
        use MenuAction::*;
        if self.close.is_some() || self.modal(cx) {
            return false;
        }
        if matches!(action, Open) {
            return !self.opening;
        }
        if matches!(action, ImagesToPdf) {
            return self.can_start_images_to_pdf(cx);
        }
        if matches!(action, QuickCapture | JournalReview) {
            return !self.opening;
        }
        if matches!(action, EncryptPdf | DecryptPdf) {
            return !self.opening
                && self.security.job.is_none()
                && self.resources.export_owner.load(Ordering::SeqCst) == 0;
        }
        #[cfg(windows)]
        if matches!(action, ShellIntegration) {
            return !self.opening;
        }
        if matches!(action, Reopen) {
            return !self.opening && !self.closed_tabs.is_empty() && self.tabs.len() < MAX_TABS;
        }
        if matches!(action, ClearOcr) {
            return self.ocr.read(cx).can_clear();
        }
        #[cfg(windows)]
        if matches!(action, HideOcrTray) {
            return self.ocr.read(cx).has_batch() && self.ocr_tray.is_none();
        }
        #[cfg(windows)]
        if matches!(action, CheckUpdates) {
            return self.updater.is_some();
        }
        if matches!(action, ExitCompare) {
            return self.split_view.is_some();
        }
        if matches!(action, DuplicateView) {
            return !self.opening
                && self
                    .session()
                    .is_some_and(|s| s.read(cx).workspace.is_some());
        }
        if matches!(action, Compare) {
            return !self.opening
                && self
                    .session()
                    .is_some_and(|s| s.read(cx).workspace.is_some())
                && self.tabs.iter().any(|t| {
                    Some(t.id) != self.active
                        && t.session
                            .as_ref()
                            .is_some_and(|s| s.read(cx).workspace.is_some())
                });
        }
        if matches!(action, Quit | Light | Dark | Help | About | ClearSession) {
            return true;
        }
        let Some(s) = self.session() else {
            return false;
        };
        let s = s.read(cx);
        let content = s.workspace.is_some() && !s.opening && !s.workspace.importing();
        match action {
            Close => !self.opening,
            Undo => content && s.workspace.as_ref().is_some_and(|w| w.can_undo()),
            Redo => content && s.workspace.as_ref().is_some_and(|w| w.can_redo()),
            Copy => s.text.selection.is_some(),
            OcrBatch => content && s.navigation.count > 0 && !self.ocr.read(cx).has_batch(),
            Select | Clear => content && s.mode == ViewerMode::Organize,
            Save | OcrExport | Optimize | CompressPdf | RedactPdf | CropPaper | FlattenPdf
            | EditMetadata | Split | Png | ExportTxt | ExtractImages => {
                content
                    && s.navigation.count > 0
                    && self.compress.job.is_none()
                    && self.redact.job.is_none()
                    && self.page_box.job.is_none()
                    && self.meta_flatten.job.is_none()
                    && self.quick_export.job.is_none()
                    && self.resources.export_owner.load(Ordering::SeqCst) == 0
            }
            Extract => {
                content
                    && !s.selected_ids().is_empty()
                    && self.resources.export_owner.load(Ordering::SeqCst) == 0
            }
            PageNumbers | Watermark => content && s.navigation.count > 0 && !s.edits_locked(),
            _ => content,
        }
    }
    fn checked(&self, action: MenuAction, cx: &App) -> bool {
        use MenuAction::*;
        match action {
            Sidebar => self.session().is_some_and(|s| s.read(cx).sidebar),
            Panel => self
                .session()
                .is_some_and(|s| s.read(cx).mode == ViewerMode::Organize),
            FitPage => self
                .session()
                .is_some_and(|s| s.read(cx).zoom == Zoom::FitPage),
            FitWidth => self
                .session()
                .is_some_and(|s| s.read(cx).zoom == Zoom::FitWidth),
            Light => !cx.theme().is_dark(),
            Dark => cx.theme().is_dark(),
            _ => false,
        }
    }
}
#[path = "app_menu.rs"]
mod app_menu;
#[path = "recent_files.rs"]
mod recent_files;
#[path = "tab_management.rs"]
mod tab_management;
use tab_management::{TabDrag, TabDragLabel, tab_context_menu};
#[path = "tab_recovery.rs"]
mod tab_recovery;
use tab_recovery::ClosedTab;
#[cfg(windows)]
#[path = "ocr_tray.rs"]
mod ocr_tray;
#[path = "session_restore.rs"]
mod session_restore;
#[path = "shared_views.rs"]
mod shared_views;
#[path = "split_view.rs"]
mod split_view;

impl Render for WindowShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use MenuAction::*;
        let colors = cx.theme().colors;
        self.resources
            .organizer_drawer
            .store(false, Ordering::SeqCst);
        if self.close.is_some() || self.modal(cx) {
            self.tab_picker_open = false;
        }
        self.resources
            .tab_picker_open
            .store(self.tab_picker_open, Ordering::SeqCst);
        let mut strip = div()
            .id("document-tabs")
            .role(gpui::Role::TabList)
            .flex()
            .items_center()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll)
            .min_w_0()
            .flex_shrink(1.)
            .on_drag_move(
                cx.listener(|this, event: &gpui::DragMoveEvent<TabDrag>, _, cx| {
                    if this.close.is_some() || this.modal(cx) {
                        return;
                    }
                    let x = event.event.position.x;
                    let delta = if x < event.bounds.left() + px(32.) {
                        24.
                    } else if x > event.bounds.right() - px(32.) {
                        -24.
                    } else {
                        0.
                    };
                    if delta != 0. {
                        let mut offset = this.tab_scroll.offset();
                        offset.x += px(delta);
                        this.tab_scroll.set_offset(offset);
                        cx.notify();
                    }
                }),
            );
        for tab in &self.tabs {
            let id = tab.id;
            let name = tab.path.file_name().unwrap_or_default().to_string_lossy();
            let duplicate = self
                .tabs
                .iter()
                .filter(|t| t.path.file_name() == tab.path.file_name())
                .count()
                > 1;
            let dirty = tab
                .session
                .as_ref()
                .is_some_and(|s| s.read(cx).workspace.as_ref().is_some_and(|w| w.is_dirty()));
            let label = format!(
                "{}{}{}",
                name,
                if duplicate {
                    format!(
                        " ({})",
                        tab.path
                            .parent()
                            .unwrap_or(std::path::Path::new(""))
                            .display()
                    )
                } else {
                    String::new()
                },
                if dirty {
                    " •"
                } else if tab.session.is_none() {
                    " …"
                } else {
                    ""
                }
            );
            let weak = cx.weak_entity();
            let active = self.active == Some(id);
            let starred = self.favorites.contains(&path_key(&tab.path));
            let blocked = self.close.is_some() || self.modal(cx);
            strip = strip.child(
                div()
                    .id(("document-tab", id.0))
                    .flex_shrink_0()
                    .child(
                        DocumentTab::new()
                            .folder()
                            .selected(active)
                            .max_w(px(260.))
                            .flex_shrink_0()
                            .aria_label(label.clone())
                            .child(div().max_w(px(160.)).truncate().child(label))
                            .when(active, |tab| {
                                tab.prefix(
                                    Button::new(("star-tab", id.0))
                                        .ghost()
                                        .icon(if starred {
                                            IconName::StarFill
                                        } else {
                                            IconName::Star
                                        })
                                        .when(starred, |button| {
                                            button.custom(
                                                ButtonCustomVariant::new(cx)
                                                    .foreground(gpui::rgb(0xeab308).into()),
                                            )
                                        })
                                        .w(px(24.))
                                        .h(px(24.))
                                        .accessibility_label(format!(
                                            "{}: {name}",
                                            if starred { "Hapus bintang" } else { "Bintangi" }
                                        ))
                                        .disabled(blocked || !self.favorites_ready)
                                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_favorite(id, cx);
                                        })),
                                )
                            })
                            .when(!blocked, |tab| {
                                tab.on_drag(TabDrag(id), move |_, _, _, cx| {
                                    cx.new(|_| TabDragLabel)
                                })
                                .drag_over::<TabDrag>(
                                    move |style, _, _, _| {
                                        style.border_l_2().border_color(colors.primary)
                                    },
                                )
                            })
                            .on_drop(cx.listener(move |this, drag: &TabDrag, _, cx| {
                                this.move_tab(drag.0, Some(id), cx)
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| this.switch(id, cx)))
                            .suffix(
                                Button::new(("close-tab", id.0))
                                    .ghost()
                                    .icon(IconName::X)
                                    .w(px(24.))
                                    .h(px(24.))
                                    .accessibility_label(format!("Tutup tab: {name}"))
                                    .tooltip(format!("Tutup {}", tab.path.display()))
                                    .disabled(
                                        self.opening || self.close.is_some() || self.modal(cx),
                                    )
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.begin_close_target(false, Some(id), cx);
                                    })),
                            ),
                    )
                    .context_menu(move |menu, _, cx| tab_context_menu(menu, weak.clone(), id, cx)),
            );
        }
        strip = strip.child(
            div()
                .id("tab-drop-end")
                .w(px(12.))
                .h(px(32.))
                .flex_shrink_0()
                .drag_over::<TabDrag>(move |style, _, _, _| {
                    style.border_l_2().border_color(colors.primary)
                })
                .on_drop(
                    cx.listener(|this, drag: &TabDrag, _, cx| this.move_tab(drag.0, None, cx)),
                ),
        );
        let tab_list = Button::new("tab-list")
            .ghost()
            .icon(if self.tab_picker_open {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            })
            .selected(self.tab_picker_open)
            .accessibility_label("Daftar tab")
            .tooltip(if self.tab_picker_open {
                "Tutup daftar tab"
            } else {
                "Buka daftar tab"
            })
            .w(px(32.))
            .h(px(32.))
            .flex_shrink_0()
            .disabled(self.close.is_some() || self.modal(cx))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_tab_picker(window, cx)));
        let groups = app_menu::resolve_groups(self, cx);
        let weak = cx.weak_entity();
        let menus = Button::new("application-menu")
            .ghost()
            .icon(IconName::Menu)
            .accessibility_label("Menu aplikasi")
            .tooltip("Menu aplikasi")
            .w(px(34.))
            .h(px(34.))
            .dropdown_menu(move |menu, window, cx| {
                app_menu::populate_application_menu(menu, &groups, weak.clone(), window, cx)
            });
        let export_owner = self.resources.export_owner.load(Ordering::SeqCst);
        let job = self
            .tabs
            .iter()
            .find(|t| t.id.0 == export_owner)
            .and_then(|t| t.session.clone());
        let session = self.session();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &crate::Open, _, cx| this.choose_open(cx)))
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| {
                this.begin_close(false, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| this.cycle(false, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, _, cx| this.cycle(true, cx)))
            .on_action(cx.listener(|this, _: &ReopenTab, _, cx| this.reopen_tab(cx)))
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.tab_picker_key(event, window, cx)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(34.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(menus)
                    .child(
                        div()
                            .id("caption-drag")
                            .h_full()
                            .flex_1()
                            .min_w(px(48.))
                            .window_control_area(gpui::WindowControlArea::Drag),
                    )
                    .children(
                        [
                            (
                                "Minimize",
                                IconName::WindowMinimize,
                                gpui::WindowControlArea::Min,
                            ),
                            (
                                if window.is_maximized() {
                                    "Restore"
                                } else {
                                    "Maximize"
                                },
                                if window.is_maximized() {
                                    IconName::WindowRestore
                                } else {
                                    IconName::WindowMaximize
                                },
                                gpui::WindowControlArea::Max,
                            ),
                            (
                                "Close",
                                IconName::WindowClose,
                                gpui::WindowControlArea::Close,
                            ),
                        ]
                        .into_iter()
                        .map(|(label, icon, area)| {
                            div()
                                .id(label)
                                .role(gpui::Role::Button)
                                .aria_label(label)
                                .w(px(34.))
                                .h_full()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .window_control_area(area)
                                .hover(move |style| {
                                    if area == gpui::WindowControlArea::Close {
                                        style.bg(gpui::rgb(0xe81123)).text_color(gpui::white())
                                    } else {
                                        style.bg(colors.secondary)
                                    }
                                })
                                .child(gpui::component::Icon::new(icon).size(px(14.)))
                        }),
                    ),
            )
            .when(!self.tabs.is_empty(), |el| {
                el.child(
                    div()
                        .h(px(34.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .border_b_1()
                        .border_color(colors.border)
                        .bg(cx.theme().tokens.tab_bar)
                        .child(tab_list)
                        .child(strip)
                        .child(
                            Button::new("new-tab")
                                .ghost()
                                .icon(IconName::Plus)
                                .accessibility_label("Buka PDF di tab baru")
                                .disabled(!self.enabled(Open, cx) || self.tabs.len() >= MAX_TABS)
                                .on_click(cx.listener(|s, _, _, cx| s.choose_open(cx))),
                        )
                        .child(div().flex_1()),
                )
            })
            .when(self.tab_picker_open, |el| {
                el.child(gpui::deferred(self.render_tab_picker(cx)).with_priority(2))
            })
            .when(self.session_offer.is_some(), |el| {
                el.child(self.render_session_offer(cx))
            })
            .when_some(self.notice.clone(), |el, notice| {
                el.child(
                    div()
                        .id("shell-notice")
                        .flex()
                        .items_center()
                        .px_3()
                        .py_2()
                        .child(
                            div()
                                .id("shell-notice-message")
                                .flex_1()
                                .text_sm()
                                .role(gpui::Role::Group)
                                .aria_label(notice.clone())
                                .child(notice),
                        )
                        .child(
                            Button::new("dismiss-shell-notice")
                                .ghost()
                                .label("Tutup")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notice = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(self.close.is_some(), |el| {
                el.child(
                    Button::new("cancel-close-batch")
                        .ghost()
                        .label("Tetap di aplikasi")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_close(cx))),
                )
            })
            .when_some(job, |el, job| {
                let name = self
                    .tabs
                    .iter()
                    .find(|t| t.id.0 == export_owner)
                    .map(|t| {
                        t.path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    })
                    .unwrap_or_default();
                let s = job.read(cx);
                let phase = s.export.phase_label();
                let text = format!("{name} — {phase}");
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-window-export")
                                .ghost()
                                .label("Batal ekspor")
                                .on_click(move |_, _, cx| {
                                    job.update(cx, |s, cx| s.cancel_export(cx))
                                }),
                        ),
                )
            })
            .when(self.images_pdf.job.is_some(), |el| {
                let text = format!("Gambar ke PDF — {}", self.images_pdf.phase_label());
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-images-pdf-export")
                                .ghost()
                                .label("Batal ekspor")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_images_to_pdf(cx);
                                })),
                        ),
                )
            })
            .when(self.pdf_merge.job.is_some(), |el| {
                let text = format!("Gabungkan PDF — {}", self.pdf_merge.phase_label());
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-pdf-merge-export")
                                .ghost()
                                .label("Batal ekspor")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_quick_combine_pdfs(cx);
                                })),
                        ),
                )
            })
            .when(self.security.job.is_some(), |el| {
                let text = self.security.status_label();
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-security-job")
                                .ghost()
                                .label("Batal")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_security_job(cx);
                                })),
                        ),
                )
            })
            .when(self.compress.job.is_some(), |el| {
                let text = self.compress.status_label();
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-compress-job")
                                .ghost()
                                .label("Batal")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_compress_job(cx);
                                })),
                        ),
                )
            })
            .when(self.redact.job.is_some(), |el| {
                let text = self.redact.status_label();
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-redact-job")
                                .ghost()
                                .label("Batal")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_redact_job(cx);
                                })),
                        ),
                )
            })
            .when(self.page_box.job.is_some(), |el| {
                let text = self.page_box.status_label();
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-pagebox-job")
                                .ghost()
                                .label("Batal")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_page_box_job(cx);
                                })),
                        ),
                )
            })
            .when(self.meta_flatten.job.is_some(), |el| {
                let text = self.meta_flatten.status_label();
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-meta-flatten-job")
                                .ghost()
                                .label("Batal")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_meta_flatten_job(cx);
                                })),
                        ),
                )
            })
            .when(self.quick_export.job.is_some(), |el| {
                let text = self.quick_export.status_label();
                el.child(
                    div()
                        .flex()
                        .px_3()
                        .items_center()
                        .child(div().flex_1().text_sm().child(text))
                        .child(
                            Button::new("cancel-quick-export-job")
                                .ghost()
                                .label("Batal")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_quick_export_job(cx);
                                })),
                        ),
                )
            })
            .when(self.journal.open, |el| {
                el.child(self.render_journal_review(window, cx))
            })
            .when(!self.journal.open && self.split_view.is_some(), |el| {
                el.child(self.render_comparison(window, cx))
            })
            .when_some(
                session
                    .clone()
                    .filter(|_| !self.journal.open && self.split_view.is_none()),
                |el, s| el.child(div().flex_1().min_h_0().child(s)),
            )
            .when(!self.journal.open && session.is_none(), |el| {
                let can_img_pdf = self.can_start_images_to_pdf(cx);
                el.child(
                    div()
                        .id("welcome-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(
                            Empty::new()
                                .min_h_full()
                                .header(
                                    EmptyHeader::new()
                                        .max_w(gpui::rems(40.))
                                        .media(
                                            EmptyMedia::new()
                                                .with_variant(EmptyMediaVariant::Icon)
                                                .child(gpui::component::Icon::new(IconName::File)),
                                        )
                                        .title(EmptyTitle::new().child("Belum ada PDF terbuka"))
                                        .description(EmptyDescription::new().child(
                                            if self.opening {
                                                "Memeriksa dokumen..."
                                            } else {
                                                "Buka PDF untuk mulai membaca dan mengedit dokumen."
                                            },
                                        )),
                                )
                                .content(
                                    EmptyContent::new()
                                        .max_w(gpui::rems(40.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap_2()
                                                .child(
                                                    Button::new("open-empty")
                                                        .primary()
                                                        .label("Buka PDF")
                                                        .disabled(self.opening)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.choose_open(cx)
                                                        })),
                                                )
                                                .child(
                                                    Button::new("images-to-pdf-empty")
                                                        .label("Gambar ke PDF")
                                                        .disabled(!can_img_pdf)
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.show_images_to_pdf(window, cx);
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("quick-capture-empty")
                                                        .label("Capture Soal Cepat")
                                                        .disabled(self.opening)
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.open_quick_capture(window, cx);
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("journal-review-empty")
                                                        .icon(IconName::GraduationCap)
                                                        .label("Tinjau Jurnal")
                                                        .disabled(self.opening)
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.show_journal_review(
                                                                    Vec::new(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(self.recent_list(cx)),
                                ),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loading_slots_count_and_duplicate_windows_paths_match() {
        assert!(capacity(6, 2));
        assert!(!capacity(6, 3));
        assert!(capacity(8, 0));
        assert_eq!(
            path_key(std::path::Path::new("D:/Books/A.pdf")),
            path_key(std::path::Path::new("d:\\books\\a.PDF"))
        );
    }
}
