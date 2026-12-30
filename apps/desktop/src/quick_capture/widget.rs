//! Always-on-top floating Quick Capture pill & expandable drawer window.
//!
//! Redesigned around four clean functional categories using GPUI-Kit components:
//! 1. Floating Pill Bar — core capture trigger, area status, drawer shortcuts, window controls.
//! 2. Feedback Strip — live export progress bar (`Progress` + `Spinner`) or semantic banner with 1-click Undo / Duplicate action.
//! 3. Expandable Drawer (`TabBar::segmented`):
//!    - Tangkapan (List, inline preview with Prev/Next/Retake/Delete, safe clear confirmation)
//!    - Ekspor (single segmented format picker: PDF / Gambar / OCR Teks + OCR-to-Clipboard)
//!    - Pengaturan (Area & Monitor, Global Hotkey presets, Anti-duplicate `Switch`, Session storage info)
use super::{
    overlay::RegionPickerOverlay,
    store::{
        AddItemOutcome, CaptureSessionData, CaptureSessionStore, ImageFolderFormat,
        MAX_CAPTURE_ITEMS, OcrTxtOptions, PdfExportPreset, export_session_ocr_txt,
        export_session_to_images, export_session_to_pdf, ocr_session_to_text,
    },
    win_capture::{
        CaptureRegion, CapturedFrame, GlobalHotkeyListener, HotkeyAction, HotkeyPreset, WindowDrag,
        capture_monitor_rgba, configure_floating_hwnd, crop_rgba, monitor_count,
        restore_window_from_minimized, rgba_to_render_image,
    },
};
use crate::shell::WindowShell;
use gpui::{
    AnyWindowHandle, App, Bounds, ClipboardItem, Context, FocusHandle, Hsla, MouseButton,
    MouseMoveEvent, PathPromptOptions, Render, RenderImage, WeakEntity, Window, WindowBounds,
    WindowDecorations, WindowKind, WindowOptions,
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt,
        alert::Alert,
        button::{Button, ButtonGroup, ButtonVariants},
        empty::{
            Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant,
            EmptyTitle,
        },
        group_box::{GroupBox, GroupBoxVariants},
        h_flex,
        progress::Progress,
        separator::Separator,
        spinner::Spinner,
        switch::Switch,
        tab::{Tab, TabBar},
        tag::Tag,
        v_flex,
    },
    div,
    prelude::*,
    px, size,
};
use pdf_application::export::ExportControl;
use pdf_engine::PdfiumRenderer;
use pdf_ocr::{Language, Tesseract};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

const WIDGET_WIDTH: f32 = 456.0;
const PILL_HEIGHT_COMPACT: f32 = 50.0;
const PILL_HEIGHT_BANNER: f32 = 96.0;
const PILL_HEIGHT_PROGRESS: f32 = 104.0;
const DRAWER_HEIGHT: f32 = 608.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DrawerTab {
    List,
    Export,
    Settings,
}

impl DrawerTab {
    fn index(self) -> usize {
        match self {
            Self::List => 0,
            Self::Export => 1,
            Self::Settings => 2,
        }
    }

    fn from_index(ix: usize) -> Self {
        match ix {
            1 => Self::Export,
            2 => Self::Settings,
            _ => Self::List,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BannerTone {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone)]
struct StatusBanner {
    tone: BannerTone,
    text: String,
    undoable: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportKind {
    Pdf,
    Images,
    OcrTxt,
    OcrClipboard,
}

impl ExportKind {
    fn tab_index(self) -> usize {
        match self {
            Self::Pdf => 0,
            Self::Images => 1,
            Self::OcrTxt | Self::OcrClipboard => 2,
        }
    }
}

struct ActiveExport {
    kind: ExportKind,
    total: usize,
    done: Arc<AtomicUsize>,
    control: ExportControl,
}

impl ActiveExport {
    fn progress_pct(&self) -> f32 {
        let total = self.total.max(1);
        let done = self.done.load(Ordering::SeqCst).min(total);
        (done as f32 / total as f32) * 100.0
    }

    fn label(&self) -> String {
        let done = self.done.load(Ordering::SeqCst);
        let total = self.total;
        match self.kind {
            ExportKind::Pdf => format!("Menyusun PDF ({done}/{total})…"),
            ExportKind::Images => format!("Menyimpan gambar ({done}/{total})…"),
            ExportKind::OcrTxt => format!("OCR soal ke TXT ({done}/{total})…"),
            ExportKind::OcrClipboard => format!("OCR soal ke Clipboard ({done}/{total})…"),
        }
    }
}

pub struct QuickCaptureContext {
    pub main_shell: WeakEntity<WindowShell>,
    pub main_window: AnyWindowHandle,
    pub state_dir: Option<PathBuf>,
    pub sidecars: PathBuf,
    pub renderer: PdfiumRenderer,
}

pub struct QuickCaptureWidget {
    main_shell: WeakEntity<WindowShell>,
    main_window: AnyWindowHandle,
    sidecars: PathBuf,
    renderer: PdfiumRenderer,
    store: CaptureSessionStore,
    data: CaptureSessionData,
    focus: FocusHandle,
    expanded: bool,
    tab: DrawerTab,
    export_mode: ExportKind,
    capturing: bool,
    picking_region: bool,
    retake_target: Option<usize>,
    pending_duplicate: Option<CapturedFrame>,
    confirm_clear: bool,
    banner: Option<StatusBanner>,
    hotkeys: GlobalHotkeyListener,
    thumbs: HashMap<u64, Arc<RenderImage>>,
    loading_thumbs: HashSet<u64>,
    preview: Option<(u64, Arc<RenderImage>)>,
    pdf_preset: PdfExportPreset,
    open_pdf_after: bool,
    image_format: ImageFolderFormat,
    ocr_language: Language,
    ocr_headers: bool,
    active_export: Option<ActiveExport>,
    last_window_height: f32,
    drag: Option<WindowDrag>,
}

impl QuickCaptureWidget {
    pub fn open(
        ctx: QuickCaptureContext,
        cx: &mut App,
    ) -> anyhow::Result<(AnyWindowHandle, gpui::Entity<Self>)> {
        let primary = cx.primary_display();
        let origin = if let Some(display) = primary {
            let b = display.bounds();
            gpui::point(
                b.origin.x + b.size.width - px(WIDGET_WIDTH + 24.0),
                b.origin.y + px(24.0),
            )
        } else {
            gpui::point(px(64.0), px(24.0))
        };
        let bounds = Bounds::new(origin, size(px(WIDGET_WIDTH), px(PILL_HEIGHT_COMPACT)));

        let (handle, view) = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                focus: true,
                show: true,
                kind: WindowKind::PopUp,
                is_movable: true,
                is_resizable: false,
                is_minimizable: false,
                window_decorations: Some(WindowDecorations::Client),
                ..Default::default()
            },
            cx,
            |window, cx| {
                configure_floating_hwnd(window);
                window.activate_window();
                let widget_window = window.window_handle();
                cx.new(|cx| {
                    let store = CaptureSessionStore::new(ctx.state_dir.as_deref());
                    let data = store.load();
                    let hotkeys = GlobalHotkeyListener::start(data.hotkey);
                    let status = hotkeys.status();
                    let banner = if !status.capture_ok {
                        Some(StatusBanner {
                            tone: BannerTone::Warning,
                            text: format!(
                                "Hotkey {} bentrok — ganti di tab Pengaturan.",
                                data.hotkey.label()
                            ),
                            undoable: false,
                        })
                    } else if data.region.is_none() {
                        Some(StatusBanner {
                            tone: BannerTone::Info,
                            text: format!(
                                "Klik Pilih Area sekali, lalu tekan {} untuk jepret cepat.",
                                data.hotkey.label()
                            ),
                            undoable: false,
                        })
                    } else {
                        None
                    };
                    let focus = cx.focus_handle();
                    let main_shell_close = ctx.main_shell.clone();
                    let main_window_close = ctx.main_window;
                    window.on_window_should_close(cx, move |_, cx| {
                        let _ = main_shell_close.update(cx, |shell, cx| {
                            shell.clear_quick_capture_window(cx);
                        });
                        let _ = main_window_close.update(cx, |_, main_win, _| {
                            restore_window_from_minimized(main_win);
                            main_win.activate_window();
                        });
                        true
                    });

                    let mut widget = Self {
                        main_shell: ctx.main_shell,
                        main_window: ctx.main_window,
                        sidecars: ctx.sidecars,
                        renderer: ctx.renderer,
                        store,
                        data,
                        focus,
                        expanded: false,
                        tab: DrawerTab::List,
                        export_mode: ExportKind::Pdf,
                        capturing: false,
                        picking_region: false,
                        retake_target: None,
                        pending_duplicate: None,
                        confirm_clear: false,
                        banner,
                        hotkeys,
                        thumbs: HashMap::new(),
                        loading_thumbs: HashSet::new(),
                        preview: None,
                        pdf_preset: PdfExportPreset::AiCompactJpeg85,
                        open_pdf_after: true,
                        image_format: ImageFolderFormat::Jpeg90,
                        ocr_language: Language::IndonesianEnglish,
                        ocr_headers: true,
                        active_export: None,
                        last_window_height: PILL_HEIGHT_COMPACT,
                        drag: None,
                    };
                    widget.sync_window_size(window);
                    widget.start_hotkey_poller(widget_window, cx);
                    widget
                })
            },
        )?;
        Ok((handle, view))
    }

    fn start_hotkey_poller(&self, widget_window: AnyWindowHandle, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(45))
                    .await;
                let keep_going = widget_window.update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.poll_hotkeys(window, cx);
                        if this.active_export.is_some() {
                            cx.notify();
                        }
                        true
                    })
                });
                if !matches!(keep_going, Ok(Ok(true))) {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_hotkeys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(action) = self.hotkeys.try_recv() {
            match action {
                HotkeyAction::Capture => {
                    self.trigger_quick_capture(window, cx);
                }
                HotkeyAction::PickRegion => {
                    self.start_region_picker(None, window, cx);
                }
            }
        }
    }

    fn desired_window_size(&self) -> (f32, f32) {
        if self.expanded {
            (WIDGET_WIDTH, DRAWER_HEIGHT)
        } else if self.active_export.is_some() {
            (WIDGET_WIDTH, PILL_HEIGHT_PROGRESS)
        } else if self.banner.is_some() || self.pending_duplicate.is_some() {
            (WIDGET_WIDTH, PILL_HEIGHT_BANNER)
        } else {
            (WIDGET_WIDTH, PILL_HEIGHT_COMPACT)
        }
    }

    fn sync_window_size(&mut self, window: &mut Window) {
        let (w, h) = self.desired_window_size();
        if (self.last_window_height - h).abs() > 0.5
            || (f32::from(window.viewport_size().width) - w).abs() > 2.0
        {
            self.last_window_height = h;
            window.resize(size(px(w), px(h)));
            configure_floating_hwnd(window);
        }
    }

    fn set_banner(&mut self, tone: BannerTone, text: impl Into<String>, window: &mut Window) {
        self.banner = Some(StatusBanner {
            tone,
            text: text.into(),
            undoable: false,
        });
        self.sync_window_size(window);
    }

    fn set_undoable_banner(&mut self, text: impl Into<String>, window: &mut Window) {
        self.banner = Some(StatusBanner {
            tone: BannerTone::Success,
            text: text.into(),
            undoable: true,
        });
        self.sync_window_size(window);
    }

    fn clear_banner(&mut self, window: &mut Window) {
        self.banner = None;
        self.pending_duplicate = None;
        self.sync_window_size(window);
    }

    fn toggle_drawer(
        &mut self,
        tab: Option<DrawerTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match tab {
            Some(target) => {
                if self.expanded && self.tab == target {
                    self.expanded = false;
                } else {
                    self.expanded = true;
                    self.tab = target;
                }
            }
            None => {
                self.expanded = !self.expanded;
            }
        }
        self.confirm_clear = false;
        self.sync_window_size(window);
        if self.expanded && self.tab == DrawerTab::List {
            self.ensure_thumbs_loaded(cx);
        }
        cx.notify();
    }

    fn switch_drawer_tab(&mut self, target: DrawerTab, cx: &mut Context<Self>) {
        self.tab = target;
        self.confirm_clear = false;
        if target == DrawerTab::List {
            self.ensure_thumbs_loaded(cx);
        }
        cx.notify();
    }

    fn restore_origo(&mut self, cx: &mut Context<Self>) {
        let main_window = self.main_window;
        cx.defer(move |cx| {
            let _ = main_window.update(cx, |_, window, _| {
                restore_window_from_minimized(window);
                window.activate_window();
            });
        });
    }

    fn close_widget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let main_shell = self.main_shell.clone();
        let main_window = self.main_window;
        cx.defer(move |cx| {
            let _ = main_shell.update(cx, |shell, cx| {
                shell.clear_quick_capture_window(cx);
            });
            let _ = main_window.update(cx, |_, main_win, _| {
                restore_window_from_minimized(main_win);
                main_win.activate_window();
            });
        });
        window.remove_window();
    }

    fn trigger_quick_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.capturing || self.picking_region || self.active_export.is_some() {
            return;
        }
        let Some(region) = self.data.region else {
            self.start_region_picker(None, window, cx);
            return;
        };
        self.capture_region_now(region, None, window, cx);
    }

    fn retake_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.capturing || self.picking_region || self.active_export.is_some() {
            return;
        }
        if let Some(region) = self.data.region {
            self.capture_region_now(region, Some(index), window, cx);
        } else {
            self.start_region_picker(Some(index), window, cx);
        }
    }

    fn capture_region_now(
        &mut self,
        region: CaptureRegion,
        retake_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.capturing = true;
        self.pending_duplicate = None;
        self.confirm_clear = false;
        let widget_window = window.window_handle();
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            let full = capture_monitor_rgba(region.monitor_index)?;
            crop_rgba(&full, region)
        });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = widget_window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.capturing = false;
                    match result {
                        Ok(cropped) => {
                            this.commit_captured_frame(cropped, retake_index, false, window, cx);
                        }
                        Err(err) => {
                            this.set_banner(BannerTone::Error, format!("{err}"), window);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn start_region_picker(
        &mut self,
        retake_index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.capturing || self.picking_region || self.active_export.is_some() {
            return;
        }
        self.picking_region = true;
        self.retake_target = retake_index;
        self.pending_duplicate = None;
        self.confirm_clear = false;
        let monitor_index = self.data.monitor_index;
        let previous_region = self.data.region;
        let widget_window = window.window_handle();
        self.set_banner(
            BannerTone::Info,
            "Membekukan layar untuk memilih area soal…",
            window,
        );
        cx.notify();

        let task = cx
            .background_executor()
            .spawn(async move { capture_monitor_rgba(monitor_index) });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = widget_window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    match result {
                        Ok(frame) => {
                            let weak = cx.weak_entity();
                            let win_for_cb = widget_window;
                            let opened = RegionPickerOverlay::open(
                                monitor_index,
                                frame,
                                previous_region,
                                Box::new(move |picked, cx| {
                                    let _ = win_for_cb.update(cx, |_, window, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            this.picking_region = false;
                                            let retake = this.retake_target.take();
                                            match picked {
                                                Some((region, cropped)) => {
                                                    this.data.region = Some(region);
                                                    this.data.monitor_index = region.monitor_index;
                                                    let _ = this.store.save(&this.data);
                                                    this.commit_captured_frame(
                                                        cropped, retake, false, window, cx,
                                                    );
                                                }
                                                None => {
                                                    this.set_banner(
                                                        BannerTone::Info,
                                                        "Pemilihan area dibatalkan.",
                                                        window,
                                                    );
                                                }
                                            }
                                            cx.notify();
                                        });
                                    });
                                }),
                                cx,
                            );
                            if let Err(err) = opened {
                                this.picking_region = false;
                                this.retake_target = None;
                                this.set_banner(
                                    BannerTone::Error,
                                    format!("Overlay gagal dibuka: {err}"),
                                    window,
                                );
                            }
                        }
                        Err(err) => {
                            this.picking_region = false;
                            this.retake_target = None;
                            this.set_banner(BannerTone::Error, format!("{err}"), window);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn reset_region(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.capturing || self.picking_region || self.active_export.is_some() {
            return;
        }
        self.data.region = None;
        let _ = self.store.save(&self.data);
        self.set_banner(
            BannerTone::Info,
            "Kunci area dilepas. Pilih area baru sebelum menjepret.",
            window,
        );
        cx.notify();
    }

    fn commit_captured_frame(
        &mut self,
        frame: CapturedFrame,
        retake_index: Option<usize>,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = retake_index {
            match self.store.replace_capture(&mut self.data, index, &frame) {
                Ok(meta) => {
                    self.thumbs.remove(&meta.id);
                    if self.preview.as_ref().is_some_and(|(id, _)| *id == meta.id) {
                        self.preview = rgba_to_render_image(frame.width, frame.height, &frame.rgba)
                            .map(|img| (meta.id, img));
                    }
                    self.ensure_thumb_loaded(meta.id, cx);
                    self.set_banner(
                        BannerTone::Success,
                        format!(
                            "Soal #{} diperbarui ({}×{} px).",
                            index + 1,
                            meta.width,
                            meta.height
                        ),
                        window,
                    );
                }
                Err(err) => {
                    self.set_banner(BannerTone::Error, format!("Gagal retake: {err}"), window);
                }
            }
            return;
        }

        match self.store.add_capture(&mut self.data, &frame, force) {
            Ok(AddItemOutcome::Added(meta)) => {
                self.pending_duplicate = None;
                self.ensure_thumb_loaded(meta.id, cx);
                let count = self.data.items.len();
                self.set_undoable_banner(
                    format!(
                        "Tersimpan Soal #{count} ({}×{} px) · tekan {}",
                        meta.width,
                        meta.height,
                        self.data.hotkey.label()
                    ),
                    window,
                );
            }
            Ok(AddItemOutcome::DuplicateDetected { last_index }) => {
                self.pending_duplicate = Some(frame);
                self.set_banner(
                    BannerTone::Warning,
                    format!("Identik dengan Soal #{last_index} (lupa klik Next?)"),
                    window,
                );
            }
            Ok(AddItemOutcome::LimitReached) => {
                self.set_banner(
                    BannerTone::Warning,
                    format!("Maksimal {MAX_CAPTURE_ITEMS} tangkapan per sesi. Ekspor dulu ya."),
                    window,
                );
            }
            Err(err) => {
                self.set_banner(BannerTone::Error, format!("Gagal menyimpan: {err}"), window);
            }
        }
    }

    fn force_save_duplicate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(frame) = self.pending_duplicate.take() {
            self.commit_captured_frame(frame, None, true, window, cx);
            cx.notify();
        }
    }

    fn undo_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_export.is_some() {
            return;
        }
        let removed_id = self.data.items.last().map(|i| i.id);
        match self.store.undo_last(&mut self.data) {
            Ok(true) => {
                if let Some(id) = removed_id {
                    self.thumbs.remove(&id);
                    if self.preview.as_ref().is_some_and(|(pid, _)| *pid == id) {
                        self.preview = None;
                    }
                }
                self.set_banner(
                    BannerTone::Info,
                    format!(
                        "Tangkapan terakhir dihapus (sisa {}).",
                        self.data.items.len()
                    ),
                    window,
                );
            }
            Ok(false) => {}
            Err(err) => self.set_banner(BannerTone::Error, format!("{err}"), window),
        }
        cx.notify();
    }

    fn delete_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_export.is_some() {
            return;
        }
        let removed_id = self.data.items.get(index).map(|i| i.id);
        if let Err(err) = self.store.delete_item(&mut self.data, index) {
            self.set_banner(BannerTone::Error, format!("{err}"), window);
        } else {
            if let Some(id) = removed_id {
                self.thumbs.remove(&id);
                if self.preview.as_ref().is_some_and(|(pid, _)| *pid == id) {
                    self.preview = None;
                }
            }
            self.set_banner(
                BannerTone::Info,
                format!(
                    "Soal #{} dihapus (sisa {}).",
                    index + 1,
                    self.data.items.len()
                ),
                window,
            );
        }
        cx.notify();
    }

    fn move_item(&mut self, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_export.is_some() {
            return;
        }
        if let Err(err) = self.store.move_item(&mut self.data, from, to) {
            self.set_banner(BannerTone::Error, format!("{err}"), window);
        }
        cx.notify();
    }

    fn clear_all_items(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_export.is_some() {
            return;
        }
        self.confirm_clear = false;
        self.preview = None;
        self.thumbs.clear();
        self.loading_thumbs.clear();
        if let Err(err) = self.store.clear_items(&mut self.data) {
            self.set_banner(BannerTone::Error, format!("{err}"), window);
        } else {
            self.set_banner(
                BannerTone::Info,
                "Semua tangkapan sesi dibersihkan.",
                window,
            );
        }
        cx.notify();
    }

    fn set_hotkey_preset(
        &mut self,
        preset: HotkeyPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.data.hotkey == preset && self.hotkeys.status().capture_ok {
            return;
        }
        self.data.hotkey = preset;
        let _ = self.store.save(&self.data);
        self.hotkeys = GlobalHotkeyListener::start(self.data.hotkey);
        let status = self.hotkeys.status();
        if status.capture_ok {
            self.set_banner(
                BannerTone::Success,
                format!(
                    "Hotkey jepret aktif: {} (Area: Alt+Shift+R)",
                    self.data.hotkey.label()
                ),
                window,
            );
        } else {
            self.set_banner(
                BannerTone::Warning,
                format!(
                    "Hotkey {} bentrok dengan aplikasi lain.",
                    self.data.hotkey.label()
                ),
                window,
            );
        }
        cx.notify();
    }

    fn set_duplicate_guard(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.data.duplicate_guard == enabled {
            return;
        }
        self.data.duplicate_guard = enabled;
        let _ = self.store.save(&self.data);
        cx.notify();
    }

    fn select_monitor(
        &mut self,
        monitor_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let total = monitor_count();
        let target = monitor_index.clamp(1, total.max(1));
        if self.data.monitor_index == target {
            return;
        }
        self.data.monitor_index = target;
        self.data.region = None;
        let _ = self.store.save(&self.data);
        self.set_banner(
            BannerTone::Info,
            format!(
                "Target berpindah ke Layar {}. Klik Pilih Area untuk mengunci area soal.",
                self.data.monitor_index
            ),
            window,
        );
        cx.notify();
    }

    fn open_preview(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.preview.as_ref().is_some_and(|(pid, _)| *pid == id) {
            self.preview = None;
            cx.notify();
            return;
        }
        self.load_preview_id(id, cx);
    }

    fn step_preview(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some((current_id, _)) = self.preview.as_ref() else {
            return;
        };
        let Some(pos) = self.data.items.iter().position(|i| i.id == *current_id) else {
            return;
        };
        let next = pos as isize + delta;
        if next < 0 || (next as usize) >= self.data.items.len() {
            return;
        }
        let target_id = self.data.items[next as usize].id;
        self.load_preview_id(target_id, cx);
    }

    fn load_preview_id(&mut self, id: u64, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            let frame = store.load_item_rgba(id).ok()?;
            rgba_to_render_image(frame.width, frame.height, &frame.rgba)
        });
        cx.spawn(async move |this, cx| {
            if let Some(image) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if this.data.items.iter().any(|item| item.id == id) {
                        this.preview = Some((id, image));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn ensure_thumbs_loaded(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self
            .data
            .items
            .iter()
            .map(|i| i.id)
            .filter(|id| !self.thumbs.contains_key(id) && !self.loading_thumbs.contains(id))
            .collect();
        for id in ids {
            self.ensure_thumb_loaded(id, cx);
        }
    }

    fn ensure_thumb_loaded(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.thumbs.contains_key(&id) || !self.loading_thumbs.insert(id) {
            return;
        }
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            let frame = store.load_thumb_rgba(id)?;
            rgba_to_render_image(frame.width, frame.height, &frame.rgba)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading_thumbs.remove(&id);
                if let Some(image) = result
                    && this.data.items.iter().any(|item| item.id == id)
                {
                    this.thumbs.insert(id, image);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn default_export_dir(&self) -> PathBuf {
        std::env::var_os("USERPROFILE")
            .map(|home| PathBuf::from(home).join("Documents"))
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.store.root().to_path_buf())
    }

    fn start_export_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_export.is_some() || self.data.items.is_empty() {
            return;
        }
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M").to_string();
        let suggested = format!("soal-capture-{stamp}.pdf");
        let dir = self.default_export_dir();
        let picker = cx.prompt_for_new_path(&dir, Some(&suggested));
        let widget_window = window.window_handle();

        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let destination = match picked {
                Ok(Ok(Some(mut path))) => {
                    if !path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
                    {
                        path.set_extension("pdf");
                    }
                    path
                }
                _ => return,
            };

            let started = widget_window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    if this.active_export.is_some() || this.data.items.is_empty() {
                        return None;
                    }
                    let items = this.data.items.clone();
                    let total = items.len();
                    let done = Arc::new(AtomicUsize::new(0));
                    let control = ExportControl::with_budget(Duration::from_secs(600));
                    this.active_export = Some(ActiveExport {
                        kind: ExportKind::Pdf,
                        total,
                        done: done.clone(),
                        control: control.clone(),
                    });
                    this.sync_window_size(window);
                    cx.notify();
                    Some((
                        this.store.clone(),
                        items,
                        this.pdf_preset,
                        this.open_pdf_after,
                        this.renderer.clone(),
                        done,
                        control,
                    ))
                })
            });

            let Ok(Ok(Some((store, items, preset, open_after, renderer, done, control)))) = started
            else {
                return;
            };

            let task = cx.background_executor().spawn(async move {
                export_session_to_pdf(
                    &store,
                    &items,
                    preset,
                    &destination,
                    &renderer,
                    &control,
                    |n, _| {
                        done.store(n, Ordering::SeqCst);
                    },
                )
            });

            let result = task.await;
            let _ = widget_window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.active_export = None;
                    match result {
                        Ok(receipt) => {
                            let mb = receipt.bytes as f64 / (1024.0 * 1024.0);
                            let name = receipt
                                .destination
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string();
                            this.set_banner(
                                BannerTone::Success,
                                format!(
                                    "PDF tersimpan: {name} ({} hal · {mb:.1} MB)",
                                    receipt.pages
                                ),
                                window,
                            );
                            if open_after {
                                let main_shell = this.main_shell.clone();
                                let main_window = this.main_window;
                                let path = receipt.destination;
                                cx.defer(move |cx| {
                                    let _ = main_window.update(cx, |_, win, _| {
                                        restore_window_from_minimized(win);
                                        win.activate_window();
                                    });
                                    let _ = main_shell.update(cx, |shell, cx| {
                                        shell.open_paths(vec![path], cx);
                                    });
                                });
                            }
                        }
                        Err(err) => {
                            this.set_banner(BannerTone::Error, format!("{err}"), window);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn start_export_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_export.is_some() || self.data.items.is_empty() {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Pilih folder tujuan untuk menyimpan gambar soal".into()),
        });
        let widget_window = window.window_handle();

        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let parent_dir = match picked {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(dir) => dir,
                    None => return,
                },
                _ => return,
            };

            let started = widget_window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    if this.active_export.is_some() || this.data.items.is_empty() {
                        return None;
                    }
                    let items = this.data.items.clone();
                    let total = items.len();
                    let done = Arc::new(AtomicUsize::new(0));
                    let control = ExportControl::with_budget(Duration::from_secs(300));
                    this.active_export = Some(ActiveExport {
                        kind: ExportKind::Images,
                        total,
                        done: done.clone(),
                        control: control.clone(),
                    });
                    this.sync_window_size(window);
                    cx.notify();
                    Some((this.store.clone(), items, this.image_format, done, control))
                })
            });

            let Ok(Ok(Some((store, items, format, done, control)))) = started else {
                return;
            };
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M").to_string();
            let folder_name = format!("capture-soal-{stamp}");

            let task = cx.background_executor().spawn(async move {
                export_session_to_images(
                    &store,
                    &items,
                    format,
                    &parent_dir,
                    &folder_name,
                    &control,
                    |n, _| {
                        done.store(n, Ordering::SeqCst);
                    },
                )
            });

            let result = task.await;
            let _ = widget_window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.active_export = None;
                    match result {
                        Ok(dest) => {
                            let name = dest
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string();
                            this.set_banner(
                                BannerTone::Success,
                                format!(
                                    "Folder gambar tersimpan: {name} ({} file)",
                                    this.data.items.len()
                                ),
                                window,
                            );
                        }
                        Err(err) => {
                            this.set_banner(BannerTone::Error, format!("{err}"), window);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn start_export_ocr_txt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_export.is_some() || self.data.items.is_empty() {
            return;
        }
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M").to_string();
        let suggested = format!("soal-ocr-{stamp}.txt");
        let dir = self.default_export_dir();
        let picker = cx.prompt_for_new_path(&dir, Some(&suggested));
        let widget_window = window.window_handle();

        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let destination = match picked {
                Ok(Ok(Some(mut path))) => {
                    if !path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("txt"))
                    {
                        path.set_extension("txt");
                    }
                    path
                }
                _ => return,
            };

            let started = widget_window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    if this.active_export.is_some() || this.data.items.is_empty() {
                        return None;
                    }
                    let items = this.data.items.clone();
                    let total = items.len();
                    let done = Arc::new(AtomicUsize::new(0));
                    let control = ExportControl::with_budget(Duration::from_secs(1800));
                    this.active_export = Some(ActiveExport {
                        kind: ExportKind::OcrTxt,
                        total,
                        done: done.clone(),
                        control: control.clone(),
                    });
                    this.sync_window_size(window);
                    cx.notify();
                    Some((
                        this.store.clone(),
                        items,
                        this.sidecars.clone(),
                        this.ocr_language,
                        this.ocr_headers,
                        done,
                        control,
                    ))
                })
            });

            let Ok(Ok(Some((store, items, sidecars, language, headers, done, control)))) = started
            else {
                return;
            };

            let task = cx.background_executor().spawn(async move {
                let tesseract = Tesseract::new(&sidecars);
                export_session_ocr_txt(
                    &store,
                    &items,
                    &tesseract,
                    OcrTxtOptions {
                        language,
                        include_headers: headers,
                    },
                    &destination,
                    &control,
                    |n, _| {
                        done.store(n, Ordering::SeqCst);
                    },
                )
            });

            let result = task.await;
            let _ = widget_window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.active_export = None;
                    match result {
                        Ok(report) => {
                            let name = report
                                .destination
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string();
                            this.set_banner(
                                BannerTone::Success,
                                format!(
                                    "TXT OCR tersimpan: {name} ({}/{} soal · {} kar)",
                                    report.non_empty_items, report.total_items, report.chars
                                ),
                                window,
                            );
                        }
                        Err(err) => {
                            this.set_banner(BannerTone::Error, format!("{err}"), window);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn start_copy_ocr_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_export.is_some() || self.data.items.is_empty() {
            return;
        }
        let items = self.data.items.clone();
        let total = items.len();
        let done = Arc::new(AtomicUsize::new(0));
        let control = ExportControl::with_budget(Duration::from_secs(1800));
        self.active_export = Some(ActiveExport {
            kind: ExportKind::OcrClipboard,
            total,
            done: done.clone(),
            control: control.clone(),
        });
        self.sync_window_size(window);
        cx.notify();

        let store = self.store.clone();
        let sidecars = self.sidecars.clone();
        let language = self.ocr_language;
        let headers = self.ocr_headers;
        let widget_window = window.window_handle();

        let task = cx.background_executor().spawn(async move {
            let tesseract = Tesseract::new(&sidecars);
            ocr_session_to_text(
                &store,
                &items,
                &tesseract,
                OcrTxtOptions {
                    language,
                    include_headers: headers,
                },
                &control,
                |n, _| {
                    done.store(n, Ordering::SeqCst);
                },
            )
        });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = widget_window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.active_export = None;
                    match result {
                        Ok(res) => {
                            if res.text.trim().is_empty() {
                                this.set_banner(
                                    BannerTone::Warning,
                                    "Tidak ada teks terdeteksi untuk disalin.",
                                    window,
                                );
                            } else {
                                cx.write_to_clipboard(ClipboardItem::new_string(res.text));
                                this.set_banner(
                                    BannerTone::Success,
                                    format!(
                                        "Teks OCR disalin ke clipboard ({}/{} soal · {} kar)",
                                        res.non_empty_items, res.total_items, res.chars
                                    ),
                                    window,
                                );
                            }
                        }
                        Err(err) => {
                            this.set_banner(BannerTone::Error, format!("{err}"), window);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn cancel_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(active) = &self.active_export {
            active.control.cancel();
            self.set_banner(BannerTone::Info, "Membatalkan proses ekspor…", window);
            cx.notify();
        }
    }

    fn render_pill_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let colors = theme.colors;
        let count = self.data.items.len();
        let region_locked = self.data.region.is_some();
        let busy = self.capturing || self.picking_region || self.active_export.is_some();
        let hotkey_label = self.data.hotkey.label();
        let dragging = self.drag.is_some();
        let has_below = self.expanded
            || self.banner.is_some()
            || self.pending_duplicate.is_some()
            || self.active_export.is_some();

        let primary_label = if self.capturing {
            "Tangkap…".to_string()
        } else if region_locked {
            if self.data.hotkey == HotkeyPreset::F9 {
                "Jepret · F9".to_string()
            } else {
                "Jepret".to_string()
            }
        } else {
            "Pilih Area".to_string()
        };

        let area_tooltip = match self.data.region {
            Some(r) => format!(
                "Area terkunci: {}×{} px · Layar {} (klik untuk ubah · Alt+Shift+R)",
                r.width, r.height, r.monitor_index
            ),
            None => "Pilih & kunci area soal (Alt+Shift+R)".to_string(),
        };

        let count_active = self.expanded && self.tab == DrawerTab::List;
        let export_active = self.expanded && self.tab == DrawerTab::Export;
        let settings_active = self.expanded && self.tab == DrawerTab::Settings;

        h_flex()
            .h(px(PILL_HEIGHT_COMPACT))
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(if has_below {
                colors.border
            } else {
                gpui::transparent_black()
            })
            // 1. Drag handle
            .child(
                div()
                    .id("qc-drag-handle")
                    .w(px(22.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .when(dragging, |el| el.cursor_grabbing().bg(colors.secondary))
                    .when(!dragging, |el| el.cursor_grab())
                    .hover(|el| el.bg(colors.secondary))
                    .child(
                        Icon::new(IconName::GripVertical)
                            .xsmall()
                            .text_color(colors.muted_foreground),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.drag = WindowDrag::begin(window);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            // 2. Primary Capture CTA
            .child(
                Button::new("qc-capture-btn")
                    .primary()
                    .small()
                    .when(self.capturing, |btn| btn.loading(true))
                    .when(!self.capturing, |btn| {
                        btn.icon(if region_locked {
                            IconName::Camera
                        } else {
                            IconName::Crop
                        })
                    })
                    .label(primary_label)
                    .tooltip(if region_locked {
                        format!("Jepret area terkunci sekarang ({hotkey_label})")
                    } else {
                        "Drag area soal pertama kali untuk mengunci kotak jepret".into()
                    })
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.trigger_quick_capture(window, cx);
                    })),
            )
            // 3. Area Lock Status / Re-pick trigger
            .child(
                Button::new("qc-area-btn")
                    .small()
                    .outline()
                    .selected(region_locked)
                    .icon(if region_locked {
                        IconName::Focus
                    } else {
                        IconName::Crosshair
                    })
                    .tooltip(area_tooltip)
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.start_region_picker(None, window, cx);
                    })),
            )
            .child(Separator::vertical().h(px(20.)).mx_0p5())
            // 4. Drawer Navigation Shortcuts
            .child(
                Button::new("qc-count-btn")
                    .small()
                    .when(count_active, |b| b.outline().selected(true))
                    .when(!count_active, |b| b.ghost())
                    .icon(IconName::Images)
                    .label(format!("{count}"))
                    .tooltip(format!("Daftar tangkapan ({count} soal)"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_drawer(Some(DrawerTab::List), window, cx);
                    })),
            )
            .child(
                Button::new("qc-export-tab-btn")
                    .small()
                    .when(export_active, |b| b.outline().selected(true))
                    .when(!export_active, |b| b.ghost())
                    .icon(IconName::FileOutput)
                    .label("Ekspor")
                    .tooltip("Ekspor ke PDF, Folder Gambar, atau OCR Teks")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_drawer(Some(DrawerTab::Export), window, cx);
                    })),
            )
            .child(
                Button::new("qc-settings-tab-btn")
                    .small()
                    .when(settings_active, |b| b.outline().selected(true))
                    .when(!settings_active, |b| b.ghost())
                    .icon(IconName::Settings2)
                    .tooltip("Pengaturan hotkey, layar, dan anti-duplikat")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_drawer(Some(DrawerTab::Settings), window, cx);
                    })),
            )
            // Draggable spacer
            .child(
                div()
                    .id("qc-drag-spacer")
                    .flex_1()
                    .min_w(px(6.))
                    .h_full()
                    .when(dragging, |el| el.cursor_grabbing())
                    .when(!dragging, |el| el.cursor_grab())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.drag = WindowDrag::begin(window);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .child(Separator::vertical().h(px(20.)).mx_0p5())
            // 5. Window controls
            .child(
                Button::new("qc-restore-origo")
                    .ghost()
                    .xsmall()
                    .icon(IconName::AppWindow)
                    .tooltip("Tampilkan kembali jendela utama Origo")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.restore_origo(cx);
                    })),
            )
            .child(
                Button::new("qc-toggle-drawer")
                    .ghost()
                    .xsmall()
                    .icon(if self.expanded {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .tooltip(if self.expanded {
                        "Lipat panel ke pill ringkas"
                    } else {
                        "Buka panel detail"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_drawer(None, window, cx);
                    })),
            )
            .child(
                Button::new("qc-close-btn")
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .tooltip("Tutup widget Capture & kembali ke Origo")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_widget(window, cx);
                    })),
            )
    }

    fn render_feedback_strip(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let theme = cx.theme();
        let colors = theme.colors;

        if let Some(active) = &self.active_export {
            let label = active.label();
            let pct = active.progress_pct();
            let pct_text = format!("{:.0}%", pct);

            return Some(
                v_flex()
                    .px_3()
                    .py_2()
                    .gap_1p5()
                    .bg(colors.secondary)
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Spinner::new().xsmall().color(colors.primary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(colors.foreground)
                                    .truncate()
                                    .child(label),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.muted_foreground)
                                    .child(pct_text),
                            )
                            .child(
                                Button::new("qc-cancel-export")
                                    .ghost()
                                    .xsmall()
                                    .label("Batal")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_export(window, cx);
                                    })),
                            ),
                    )
                    .child(Progress::new("qc-export-progress").xsmall().value(pct))
                    .into_any_element(),
            );
        }

        let banner = self.banner.clone()?;
        let has_dup = self.pending_duplicate.is_some();
        let can_undo = banner.undoable && !self.data.items.is_empty() && !self.capturing;
        let (icon, accent): (IconName, Hsla) = match banner.tone {
            BannerTone::Error => (IconName::CircleX, theme.danger),
            BannerTone::Warning => (IconName::TriangleAlert, theme.warning),
            BannerTone::Success => (IconName::CircleCheck, theme.success),
            BannerTone::Info => (IconName::Info, theme.info),
        };
        let bg = accent.opacity(if theme.is_dark() { 0.14 } else { 0.08 });

        Some(
            h_flex()
                .px_3()
                .py_1p5()
                .gap_2()
                .bg(bg)
                .border_b_1()
                .border_color(colors.border)
                .child(Icon::new(icon).xsmall().text_color(accent).flex_shrink_0())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(colors.foreground)
                        .truncate()
                        .child(banner.text),
                )
                .when(can_undo, |row| {
                    row.child(
                        Button::new("qc-banner-undo")
                            .outline()
                            .xsmall()
                            .icon(IconName::Undo2)
                            .label("Undo")
                            .tooltip("Batalkan jepretan terakhir")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.undo_last(window, cx);
                            })),
                    )
                })
                .when(has_dup, |row| {
                    row.child(
                        Button::new("qc-force-dup")
                            .outline()
                            .xsmall()
                            .label("Tetap Simpan")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.force_save_duplicate(window, cx);
                            })),
                    )
                })
                .child(
                    Button::new("qc-dismiss-banner")
                        .ghost()
                        .xsmall()
                        .icon(IconName::X)
                        .tooltip("Tutup notifikasi")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_banner(window);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    fn render_list_tab(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let busy = self.capturing || self.picking_region || self.active_export.is_some();
        let count = self.data.items.len();

        let preview_meta = self.preview.as_ref().and_then(|(pid, img)| {
            self.data
                .items
                .iter()
                .enumerate()
                .find(|(_, item)| item.id == *pid)
                .map(|(idx, item)| (idx, item.width, item.height, img.clone()))
        });

        let area_tag = match self.data.region {
            Some(r) => Tag::success().outline().small().child(
                h_flex()
                    .gap_1()
                    .child(Icon::new(IconName::Focus).xsmall())
                    .child(format!(
                        "{}×{} · Layar {}",
                        r.width, r.height, r.monitor_index
                    )),
            ),
            None => Tag::warning().outline().small().child(
                h_flex()
                    .gap_1()
                    .child(Icon::new(IconName::Crosshair).xsmall())
                    .child("Area belum dikunci"),
            ),
        };

        let list_toolbar = h_flex()
            .gap_1p5()
            .justify_between()
            .child(
                h_flex().gap_1().min_w_0().child(area_tag).child(
                    Button::new("qc-list-repick")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Crop)
                        .tooltip("Pilih ulang area soal (Alt+Shift+R)")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_region_picker(None, window, cx);
                        })),
                ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .when(!self.confirm_clear, |row| {
                        row.child(
                            Button::new("qc-undo-btn")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Undo2)
                                .label("Undo")
                                .tooltip("Hapus tangkapan terakhir")
                                .disabled(count == 0 || busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.undo_last(window, cx);
                                })),
                        )
                        .child(
                            Button::new("qc-clear-ask")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Trash)
                                .tooltip("Kosongkan semua tangkapan sesi ini")
                                .disabled(count == 0 || busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_clear = true;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(self.confirm_clear, |row| {
                        row.child(
                            Button::new("qc-clear-cancel")
                                .ghost()
                                .xsmall()
                                .label("Batal")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_clear = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("qc-clear-yes")
                                .danger()
                                .xsmall()
                                .icon(IconName::Trash)
                                .label("Hapus Semua")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_all_items(window, cx);
                                })),
                        )
                    }),
            );

        let mut list = v_flex()
            .id("qc-items-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_1p5()
            .pr_1();

        if count == 0 {
            let hotkey = self.data.hotkey.label();
            let region_locked = self.data.region.is_some();
            list = list.child(
                Empty::new()
                    .p_4()
                    .border_1()
                    .bg(colors.secondary)
                    .header(
                        EmptyHeader::new()
                            .media(
                                EmptyMedia::new()
                                    .with_variant(EmptyMediaVariant::Icon)
                                    .child(Icon::new(IconName::Camera)),
                            )
                            .title(EmptyTitle::new().child("Belum ada tangkapan soal"))
                            .description(EmptyDescription::new().text_xs().child(format!(
                                "1) Kunci area soal sekali dengan Pilih Area.\n2) Tekan {hotkey} atau tombol Jepret untuk tiap soal.\n3) Buka tab Ekspor untuk PDF, Gambar, atau OCR."
                            ))),
                    )
                    .content(
                        EmptyContent::new().child(
                            Button::new("qc-empty-cta")
                                .primary()
                                .small()
                                .icon(if region_locked {
                                    IconName::Camera
                                } else {
                                    IconName::Crop
                                })
                                .label(if region_locked {
                                    "Jepret Soal Pertama"
                                } else {
                                    "Pilih Area Soal"
                                })
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.trigger_quick_capture(window, cx);
                                })),
                        ),
                    ),
            );
        } else {
            for (index, item) in self.data.items.iter().enumerate() {
                let id = item.id;
                let thumb = self.thumbs.get(&id).cloned();
                let is_previewed = self.preview.as_ref().is_some_and(|(pid, _)| *pid == id);
                let is_first = index == 0;
                let is_last = index + 1 == count;
                let dims = format!("{} × {} px", item.width, item.height);

                list = list.child(
                    h_flex()
                        .id(("qc-item-row", id))
                        .gap_2p5()
                        .p_1p5()
                        .rounded_md()
                        .border_1()
                        .border_color(if is_previewed {
                            colors.primary
                        } else {
                            colors.border
                        })
                        .bg(if is_previewed {
                            colors.accent
                        } else {
                            colors.background
                        })
                        // Thumbnail (click to toggle preview)
                        .child(
                            div()
                                .id(("qc-thumb", id))
                                .w(px(72.))
                                .h(px(46.))
                                .flex_shrink_0()
                                .rounded_sm()
                                .overflow_hidden()
                                .border_1()
                                .border_color(colors.border)
                                .bg(colors.secondary)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_preview(id, cx);
                                }))
                                .when_some(thumb, |el, image| {
                                    el.child(
                                        gpui::img(image)
                                            .size_full()
                                            .object_fit(gpui::ObjectFit::Contain),
                                    )
                                }),
                        )
                        // Metadata column (clickable for preview)
                        .child(
                            v_flex()
                                .id(("qc-item-meta", id))
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_preview(id, cx);
                                }))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(colors.foreground)
                                                .child(format!("Soal #{:02}", index + 1)),
                                        )
                                        .when(is_previewed, |row| {
                                            row.child(
                                                Icon::new(IconName::Eye)
                                                    .xsmall()
                                                    .text_color(colors.primary),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.muted_foreground)
                                        .child(dims),
                                ),
                        )
                        // Row icon actions
                        .child(
                            h_flex()
                                .gap_0p5()
                                .child(
                                    Button::new(("qc-retake", id))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::RefreshCw)
                                        .tooltip("Jepret ulang soal ini dari area terkunci")
                                        .disabled(busy)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.retake_item(index, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new(("qc-up", id))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::ArrowUp)
                                        .tooltip("Naikkan urutan")
                                        .disabled(busy || is_first)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.move_item(
                                                index,
                                                index.saturating_sub(1),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(("qc-down", id))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::ArrowDown)
                                        .tooltip("Turunkan urutan")
                                        .disabled(busy || is_last)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.move_item(index, index + 1, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new(("qc-del", id))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Trash)
                                        .tooltip("Hapus soal ini")
                                        .disabled(busy)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.delete_item(index, window, cx);
                                        })),
                                ),
                        ),
                );
            }
        }

        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(list_toolbar)
            .when_some(preview_meta, |el, (idx, w, h, img)| {
                let is_first = idx == 0;
                let is_last = idx + 1 >= count;
                el.child(
                    v_flex()
                        .p_2()
                        .gap_1p5()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.primary)
                        .bg(colors.secondary)
                        .child(
                            h_flex()
                                .justify_between()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .min_w_0()
                                        .child(
                                            Icon::new(IconName::Eye)
                                                .xsmall()
                                                .text_color(colors.primary),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(colors.foreground)
                                                .truncate()
                                                .child(format!("Soal #{:02}", idx + 1)),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(colors.muted_foreground)
                                                .child(format!("{w}×{h} px")),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_0p5()
                                        .child(
                                            Button::new("qc-preview-prev")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::ChevronUp)
                                                .tooltip("Pratinjau soal sebelumnya")
                                                .disabled(is_first)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.step_preview(-1, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("qc-preview-next")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::ChevronDown)
                                                .tooltip("Pratinjau soal berikutnya")
                                                .disabled(is_last)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.step_preview(1, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("qc-preview-retake")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::RefreshCw)
                                                .tooltip("Jepret ulang soal ini")
                                                .disabled(busy)
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.retake_item(idx, window, cx);
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new("qc-preview-delete")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Trash)
                                                .tooltip("Hapus soal ini")
                                                .disabled(busy)
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.delete_item(idx, window, cx);
                                                    },
                                                )),
                                        )
                                        .child(
                                            Button::new("qc-close-preview")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::X)
                                                .tooltip("Tutup pratinjau")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.preview = None;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(148.))
                                .rounded_sm()
                                .overflow_hidden()
                                .border_1()
                                .border_color(colors.border)
                                .bg(colors.background)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    gpui::img(img)
                                        .size_full()
                                        .object_fit(gpui::ObjectFit::Contain),
                                ),
                        ),
                )
            })
            .child(list)
            .when(count > 0, |col| {
                col.child(Separator::horizontal()).child(
                    h_flex()
                        .justify_between()
                        .pt_0p5()
                        .child(
                            div()
                                .text_xs()
                                .text_color(colors.muted_foreground)
                                .child(format!("{count} soal siap diekspor")),
                        )
                        .child(
                            Button::new("qc-go-export")
                                .primary()
                                .small()
                                .icon(IconName::FileOutput)
                                .label("Lanjut Ekspor")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.switch_drawer_tab(DrawerTab::Export, cx);
                                })),
                        ),
                )
            })
    }

    fn render_export_tab(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let count = self.data.items.len();
        let disabled = count == 0 || self.active_export.is_some() || self.capturing;
        let mode_ix = self.export_mode.tab_index();

        let format_selector = TabBar::new("qc-export-mode-tabs")
            .segmented()
            .small()
            .w_full()
            .selected_index(mode_ix)
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.export_mode = match *ix {
                    1 => ExportKind::Images,
                    2 => ExportKind::OcrTxt,
                    _ => ExportKind::Pdf,
                };
                cx.notify();
            }))
            .child(Tab::new().icon(IconName::FileText).label("1 PDF"))
            .child(Tab::new().icon(IconName::FileImage).label("Gambar"))
            .child(Tab::new().icon(IconName::ScanText).label("OCR Teks"));

        let detail_card = match self.export_mode {
            ExportKind::Pdf => GroupBox::new()
                .outline()
                .p_3()
                .child(
                    v_flex()
                        .gap_3()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(colors.foreground)
                                                .child("Gabung menjadi 1 File PDF"),
                                        )
                                        .child(
                                            Tag::secondary()
                                                .small()
                                                .child(format!("{count} halaman")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.muted_foreground)
                                        .child(
                                            "Setiap tangkapan menjadi satu halaman berurutan. Ideal untuk baca di Origo atau diunggah ke ChatGPT / NotebookLM.",
                                        ),
                                ),
                        )
                        .child(Separator::horizontal())
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(colors.foreground)
                                        .child("Kompresi Gambar"),
                                )
                                .child(
                                    ButtonGroup::new("qc-pdf-preset-group")
                                        .outline()
                                        .small()
                                        .disabled(self.active_export.is_some())
                                        .child(
                                            Button::new("qc-pdf-jpeg")
                                                .label(PdfExportPreset::AiCompactJpeg85.label())
                                                .selected(
                                                    self.pdf_preset
                                                        == PdfExportPreset::AiCompactJpeg85,
                                                ),
                                        )
                                        .child(
                                            Button::new("qc-pdf-png")
                                                .label(PdfExportPreset::LosslessPng.label())
                                                .selected(
                                                    self.pdf_preset == PdfExportPreset::LosslessPng,
                                                ),
                                        )
                                        .on_click(cx.listener(|this, clicks: &Vec<usize>, _, cx| {
                                            if clicks.contains(&0) {
                                                this.pdf_preset = PdfExportPreset::AiCompactJpeg85;
                                            } else if clicks.contains(&1) {
                                                this.pdf_preset = PdfExportPreset::LosslessPng;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.muted_foreground)
                                        .child(match self.pdf_preset {
                                            PdfExportPreset::AiCompactJpeg85 => {
                                                "Ukuran file jauh lebih hemat, tetap tajam untuk teks soal."
                                            }
                                            PdfExportPreset::LosslessPng => {
                                                "Kualitas piksel asli tanpa kompresi; ukuran file lebih besar."
                                            }
                                        }),
                                ),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.foreground)
                                        .child("Buka otomatis di Origo setelah tersimpan"),
                                )
                                .child(
                                    Switch::new("qc-open-after-switch")
                                        .small()
                                        .checked(self.open_pdf_after)
                                        .disabled(self.active_export.is_some())
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.open_pdf_after = *checked;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(Separator::horizontal())
                        .child(
                            Button::new("qc-export-pdf")
                                .primary()
                                .w_full()
                                .icon(IconName::Save)
                                .label("Simpan sebagai 1 PDF…")
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_export_pdf(window, cx);
                                })),
                        ),
                ),
            ExportKind::Images => GroupBox::new()
                .outline()
                .p_3()
                .child(
                    v_flex()
                        .gap_3()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(colors.foreground)
                                                .child("Simpan sebagai Folder Gambar"),
                                        )
                                        .child(
                                            Tag::secondary()
                                                .small()
                                                .child(format!("{count} file")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.muted_foreground)
                                        .child(
                                            "Membuat folder baru berisi soal-0001, soal-0002, dst. Aman dan tidak menimpa folder lama.",
                                        ),
                                ),
                        )
                        .child(Separator::horizontal())
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(colors.foreground)
                                        .child("Format Berkas"),
                                )
                                .child(
                                    ButtonGroup::new("qc-img-format-group")
                                        .outline()
                                        .small()
                                        .disabled(self.active_export.is_some())
                                        .child(
                                            Button::new("qc-img-jpg")
                                                .label(ImageFolderFormat::Jpeg90.label())
                                                .selected(
                                                    self.image_format == ImageFolderFormat::Jpeg90,
                                                ),
                                        )
                                        .child(
                                            Button::new("qc-img-png")
                                                .label(ImageFolderFormat::Png.label())
                                                .selected(
                                                    self.image_format == ImageFolderFormat::Png,
                                                ),
                                        )
                                        .on_click(cx.listener(|this, clicks: &Vec<usize>, _, cx| {
                                            if clicks.contains(&0) {
                                                this.image_format = ImageFolderFormat::Jpeg90;
                                            } else if clicks.contains(&1) {
                                                this.image_format = ImageFolderFormat::Png;
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(Separator::horizontal())
                        .child(
                            Button::new("qc-export-imgs")
                                .primary()
                                .w_full()
                                .icon(IconName::FolderOpen)
                                .label("Pilih Folder & Simpan…")
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_export_images(window, cx);
                                })),
                        ),
                ),
            ExportKind::OcrTxt | ExportKind::OcrClipboard => GroupBox::new()
                .outline()
                .p_3()
                .child(
                    v_flex()
                        .gap_3()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(colors.foreground)
                                                .child("Ekstrak Teks OCR (Offline)"),
                                        )
                                        .child(Tag::info().outline().small().child("Tesseract")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.muted_foreground)
                                        .child(
                                            "Konversi semua tangkapan menjadi teks bersih secara offline untuk ditempel ke ChatGPT, Gemini, atau NotebookLM.",
                                        ),
                                ),
                        )
                        .child(Separator::horizontal())
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(colors.foreground)
                                        .child("Bahasa OCR"),
                                )
                                .child(
                                    ButtonGroup::new("qc-ocr-lang-group")
                                        .outline()
                                        .small()
                                        .disabled(self.active_export.is_some())
                                        .child(
                                            Button::new("qc-ocr-iden")
                                                .label("ID + EN")
                                                .selected(
                                                    self.ocr_language
                                                        == Language::IndonesianEnglish,
                                                ),
                                        )
                                        .child(
                                            Button::new("qc-ocr-id")
                                                .label("Indonesia")
                                                .selected(
                                                    self.ocr_language == Language::Indonesian,
                                                ),
                                        )
                                        .child(
                                            Button::new("qc-ocr-en")
                                                .label("English")
                                                .selected(self.ocr_language == Language::English),
                                        )
                                        .on_click(cx.listener(|this, clicks: &Vec<usize>, _, cx| {
                                            if clicks.contains(&0) {
                                                this.ocr_language = Language::IndonesianEnglish;
                                            } else if clicks.contains(&1) {
                                                this.ocr_language = Language::Indonesian;
                                            } else if clicks.contains(&2) {
                                                this.ocr_language = Language::English;
                                            }
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(colors.foreground)
                                        .child("Sertakan pemisah === Soal N ==="),
                                )
                                .child(
                                    Switch::new("qc-ocr-headers-switch")
                                        .small()
                                        .checked(self.ocr_headers)
                                        .disabled(self.active_export.is_some())
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.ocr_headers = *checked;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(Separator::horizontal())
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("qc-export-ocr-copy")
                                        .outline()
                                        .flex_1()
                                        .icon(IconName::ClipboardCopy)
                                        .label("OCR & Salin")
                                        .tooltip("Jalankan OCR lalu salin teks langsung ke clipboard")
                                        .disabled(disabled)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_copy_ocr_clipboard(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("qc-export-ocr")
                                        .primary()
                                        .flex_1()
                                        .icon(IconName::Save)
                                        .label("Simpan .TXT…")
                                        .disabled(disabled)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_export_ocr_txt(window, cx);
                                        })),
                                ),
                        ),
                ),
        };

        v_flex()
            .id("qc-export-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            .when(count == 0, |col| {
                col.child(
                    Alert::info(
                        "qc-export-empty-alert",
                        "Belum ada soal yang ditangkap. Jepret minimal 1 soal dulu untuk mengaktifkan ekspor.",
                    )
                    .xsmall(),
                )
            })
            .child(format_selector)
            .child(detail_card)
    }

    fn render_settings_tab(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let busy = self.capturing || self.picking_region || self.active_export.is_some();
        let monitors = monitor_count();
        let status = self.hotkeys.status();
        let count = self.data.items.len();

        let area_detail = match self.data.region {
            Some(r) => format!(
                "{} × {} px di posisi ({}, {}) · Layar {}",
                r.width, r.height, r.x, r.y, r.monitor_index
            ),
            None => "Belum ada area terkunci.".to_string(),
        };

        v_flex()
            .id("qc-settings-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            // Section 1: Area & Monitor
            .child(
                GroupBox::new()
                    .outline()
                    .p_3()
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(
                                        Icon::new(IconName::Monitor)
                                            .small()
                                            .text_color(colors.muted_foreground),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(colors.foreground)
                                            .child("Area & Layar Target"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.muted_foreground)
                                    .child(area_detail),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .child(
                                        Button::new("qc-settings-pick-area")
                                            .outline()
                                            .small()
                                            .icon(IconName::Crop)
                                            .label(if self.data.region.is_some() {
                                                "Ubah Area"
                                            } else {
                                                "Pilih Area"
                                            })
                                            .disabled(busy)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.start_region_picker(None, window, cx);
                                            })),
                                    )
                                    .when(self.data.region.is_some(), |row| {
                                        row.child(
                                            Button::new("qc-settings-reset-area")
                                                .ghost()
                                                .small()
                                                .icon(IconName::RotateCcw)
                                                .label("Lepas Kunci")
                                                .disabled(busy)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.reset_region(window, cx);
                                                })),
                                        )
                                    }),
                            )
                            .when(monitors > 1, |col| {
                                let mut group = ButtonGroup::new("qc-monitor-group")
                                    .outline()
                                    .xsmall()
                                    .disabled(busy);
                                for m in 1..=monitors {
                                    group = group.child(
                                        Button::new(("qc-mon", m))
                                            .label(format!("Layar {m}"))
                                            .selected(self.data.monitor_index == m),
                                    );
                                }
                                col.child(Separator::horizontal()).child(
                                    h_flex()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(colors.foreground)
                                                .child("Monitor Target"),
                                        )
                                        .child(group.on_click(cx.listener(
                                            |this, clicks: &Vec<usize>, window, cx| {
                                                if let Some(&ix) = clicks.first() {
                                                    this.select_monitor(ix + 1, window, cx);
                                                }
                                            },
                                        ))),
                                )
                            }),
                    ),
            )
            // Section 2: Global Hotkeys
            .child(
                GroupBox::new()
                    .outline()
                    .p_3()
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .child(
                                                Icon::new(IconName::Keyboard)
                                                    .small()
                                                    .text_color(colors.muted_foreground),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(colors.foreground)
                                                    .child("Pintasan Global"),
                                            ),
                                    )
                                    .child(if status.capture_ok {
                                        Tag::success().outline().small().child("Aktif")
                                    } else {
                                        Tag::warning().outline().small().child("Bentrok")
                                    }),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(colors.foreground)
                                            .child("Tombol Jepret"),
                                    )
                                    .child(
                                        ButtonGroup::new("qc-hotkey-group")
                                            .outline()
                                            .xsmall()
                                            .child(
                                                Button::new("qc-hk-f9")
                                                    .label("F9")
                                                    .selected(self.data.hotkey == HotkeyPreset::F9),
                                            )
                                            .child(
                                                Button::new("qc-hk-altshiftc")
                                                    .label("Alt+Shift+C")
                                                    .selected(
                                                        self.data.hotkey == HotkeyPreset::AltShiftC,
                                                    ),
                                            )
                                            .on_click(cx.listener(
                                                |this, clicks: &Vec<usize>, window, cx| {
                                                    if clicks.contains(&0) {
                                                        this.set_hotkey_preset(
                                                            HotkeyPreset::F9,
                                                            window,
                                                            cx,
                                                        );
                                                    } else if clicks.contains(&1) {
                                                        this.set_hotkey_preset(
                                                            HotkeyPreset::AltShiftC,
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(colors.muted_foreground)
                                            .child("Pilih Ulang Area"),
                                    )
                                    .child(Tag::secondary().small().child("Alt+Shift+R")),
                            ),
                    ),
            )
            // Section 3: Capture Protection & Session Info
            .child(
                GroupBox::new()
                    .outline()
                    .p_3()
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_0p5()
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .child(
                                                        Icon::new(IconName::ShieldCheck)
                                                            .small()
                                                            .text_color(colors.muted_foreground),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_semibold()
                                                            .text_color(colors.foreground)
                                                            .child("Cegah Duplikat Otomatis"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(colors.muted_foreground)
                                                    .child(
                                                        "Peringatkan jika tangkapan identik dengan soal sebelumnya.",
                                                    ),
                                            ),
                                    )
                                    .child(
                                        Switch::new("qc-dup-guard-switch")
                                            .small()
                                            .checked(self.data.duplicate_guard)
                                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                                this.set_duplicate_guard(*checked, cx);
                                            })),
                                    ),
                            )
                            .child(Separator::horizontal())
                            .child(
                                h_flex()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(colors.muted_foreground)
                                            .child("Sesi tersimpan otomatis di disk"),
                                    )
                                    .child(
                                        Tag::secondary()
                                            .small()
                                            .child(format!("{count} / {MAX_CAPTURE_ITEMS}")),
                                    ),
                            ),
                    ),
            )
    }
}

impl Render for QuickCaptureWidget {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let count = self.data.items.len();
        let feedback = self.render_feedback_strip(cx);

        v_flex()
            .id("quick-capture-floating")
            .track_focus(&self.focus)
            .size_full()
            .rounded_lg()
            .border_1()
            .border_color(colors.border)
            .bg(colors.background)
            .overflow_hidden()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(drag) = &this.drag {
                    if event.pressed_button != Some(MouseButton::Left) {
                        this.drag = None;
                        cx.notify();
                    } else {
                        drag.update();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            // 1. Always-visible Floating Pill Bar
            .child(self.render_pill_bar(cx))
            // 2. Live Progress Bar or Semantic Feedback Banner
            .when_some(feedback, |el, strip| el.child(strip))
            // 3. Expandable Drawer with GPUI-Kit Segmented TabBar
            .when(self.expanded, |el| {
                el.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .p_3()
                        .gap_2p5()
                        .child(
                            TabBar::new("qc-drawer-tabs")
                                .segmented()
                                .small()
                                .w_full()
                                .selected_index(self.tab.index())
                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                    this.switch_drawer_tab(DrawerTab::from_index(*ix), cx);
                                }))
                                .child(
                                    Tab::new()
                                        .icon(IconName::Images)
                                        .label(format!("Tangkapan ({count})")),
                                )
                                .child(Tab::new().icon(IconName::FileOutput).label("Ekspor"))
                                .child(Tab::new().icon(IconName::Settings2).label("Pengaturan")),
                        )
                        .when(self.tab == DrawerTab::List, |body| {
                            body.child(self.render_list_tab(cx))
                        })
                        .when(self.tab == DrawerTab::Export, |body| {
                            body.child(self.render_export_tab(cx))
                        })
                        .when(self.tab == DrawerTab::Settings, |body| {
                            body.child(self.render_settings_tab(cx))
                        }),
                )
            })
    }
}
