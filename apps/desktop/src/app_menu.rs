//! Structured application menu taxonomy, icons, section labels, and separators.
use super::{MenuAction, WindowShell};
use gpui::assets::IconName;
use gpui::component::{
    Icon, Side,
    menu::{PopupMenu, PopupMenuItem},
};
use gpui::{Context, WeakEntity, Window, px};

#[derive(Clone, Copy)]
pub(super) enum MenuEntrySpec {
    Label(&'static str),
    Separator,
    Action {
        title: &'static str,
        icon: IconName,
        action: MenuAction,
    },
}

#[derive(Clone)]
pub(super) struct MenuGroupSpec {
    pub label: &'static str,
    pub icon: IconName,
    pub separator_before: bool,
    pub min_width: f32,
    pub scrollable: bool,
    pub check_side_right: bool,
    pub entries: Vec<MenuEntrySpec>,
}

#[derive(Clone)]
pub(super) enum ResolvedEntry {
    Label(&'static str),
    Separator,
    Action {
        title: &'static str,
        icon: IconName,
        action: MenuAction,
        enabled: bool,
        checked: bool,
    },
}

#[derive(Clone)]
pub(super) struct ResolvedGroup {
    pub label: &'static str,
    pub icon: IconName,
    pub separator_before: bool,
    pub min_width: f32,
    pub scrollable: bool,
    pub check_side_right: bool,
    pub entries: Vec<ResolvedEntry>,
}

pub(super) fn menu_groups() -> Vec<MenuGroupSpec> {
    use MenuAction::*;
    use MenuEntrySpec::{Action, Label, Separator};

    vec![
        MenuGroupSpec {
            label: "Berkas",
            icon: IconName::FileText,
            separator_before: false,
            min_width: 260.,
            scrollable: false,
            check_side_right: false,
            entries: vec![
                Label("Dokumen"),
                Action {
                    title: "Buka PDF…  Ctrl+O",
                    icon: IconName::FolderOpen,
                    action: Open,
                },
                Action {
                    title: "Buka ulang tab tertutup  Ctrl+Shift+T",
                    icon: IconName::RotateCcw,
                    action: Reopen,
                },
                Action {
                    title: "Hapus riwayat sesi",
                    icon: IconName::Trash,
                    action: ClearSession,
                },
                Separator,
                Label("OCR Lokal"),
                Action {
                    title: "OCR seluruh dokumen",
                    icon: IconName::ScanText,
                    action: OcrBatch,
                },
                Action {
                    title: "Simpan PDF yang bisa dicari…",
                    icon: IconName::FileSearch,
                    action: OcrExport,
                },
                #[cfg(windows)]
                Action {
                    title: "Sembunyikan ke tray",
                    icon: IconName::Minimize2,
                    action: HideOcrTray,
                },
                Action {
                    title: "Hapus hasil OCR lokal",
                    icon: IconName::Eraser,
                    action: ClearOcr,
                },
                Separator,
                Label("Simpan & Cetak"),
                Action {
                    title: "Simpan sebagai…  Ctrl+Shift+S",
                    icon: IconName::Save,
                    action: Save,
                },
                Action {
                    title: "Cetak PDF  Ctrl+P",
                    icon: IconName::Printer,
                    action: Print,
                },
                Separator,
                Action {
                    title: "Tutup tab  Ctrl+W",
                    icon: IconName::X,
                    action: Close,
                },
                Action {
                    title: "Keluar",
                    icon: IconName::LogOut,
                    action: Quit,
                },
            ],
        },
        MenuGroupSpec {
            label: "Edit",
            icon: IconName::Pencil,
            separator_before: false,
            min_width: 220.,
            scrollable: false,
            check_side_right: false,
            entries: vec![
                Action {
                    title: "Undo  Ctrl+Z",
                    icon: IconName::Undo2,
                    action: Undo,
                },
                Action {
                    title: "Redo  Ctrl+Y",
                    icon: IconName::Redo2,
                    action: Redo,
                },
                Separator,
                Action {
                    title: "Salin  Ctrl+C",
                    icon: IconName::Copy,
                    action: Copy,
                },
                Action {
                    title: "Cari teks…  Ctrl+F",
                    icon: IconName::Search,
                    action: Find,
                },
                Separator,
                Action {
                    title: "Pilih semua halaman",
                    icon: IconName::SquareCheck,
                    action: Select,
                },
                Action {
                    title: "Bersihkan pilihan",
                    icon: IconName::SquareDashed,
                    action: Clear,
                },
            ],
        },
        MenuGroupSpec {
            label: "Tampilan",
            icon: IconName::Eye,
            separator_before: false,
            min_width: 240.,
            scrollable: false,
            check_side_right: true,
            entries: vec![
                Label("Panel & Tata Letak"),
                Action {
                    title: "Thumbnail",
                    icon: IconName::PanelLeft,
                    action: Sidebar,
                },
                Action {
                    title: "Panel alat",
                    icon: IconName::PanelRight,
                    action: Panel,
                },
                Action {
                    title: "Bandingkan dua PDF…",
                    icon: IconName::Columns2,
                    action: Compare,
                },
                Action {
                    title: "Tampilan kedua PDF ini",
                    icon: IconName::CopyPlus,
                    action: DuplicateView,
                },
                Action {
                    title: "Keluar tampilan berdampingan",
                    icon: IconName::PanelTopClose,
                    action: ExitCompare,
                },
                Separator,
                Label("Navigasi"),
                Action {
                    title: "Halaman pertama",
                    icon: IconName::ChevronsLeft,
                    action: First,
                },
                Action {
                    title: "Halaman sebelumnya",
                    icon: IconName::ChevronLeft,
                    action: Previous,
                },
                Action {
                    title: "Halaman berikutnya",
                    icon: IconName::ChevronRight,
                    action: Next,
                },
                Action {
                    title: "Halaman terakhir",
                    icon: IconName::ChevronsRight,
                    action: Last,
                },
                Separator,
                Label("Pembesaran"),
                Action {
                    title: "Sesuaikan halaman",
                    icon: IconName::Maximize2,
                    action: FitPage,
                },
                Action {
                    title: "Sesuaikan lebar",
                    icon: IconName::MoveHorizontal,
                    action: FitWidth,
                },
                Separator,
                Label("Tema"),
                Action {
                    title: "Terang",
                    icon: IconName::Sun,
                    action: Light,
                },
                Action {
                    title: "Gelap",
                    icon: IconName::Moon,
                    action: Dark,
                },
            ],
        },
        MenuGroupSpec {
            label: "Alat",
            icon: IconName::Wrench,
            separator_before: false,
            min_width: 280.,
            scrollable: true,
            check_side_right: false,
            entries: vec![
                Label("Pengaturan Halaman"),
                Action {
                    title: "Atur halaman",
                    icon: IconName::LayoutGrid,
                    action: Organize,
                },
                Action {
                    title: "Impor PDF…",
                    icon: IconName::FilePlus,
                    action: Import,
                },
                Action {
                    title: "Ekstrak…",
                    icon: IconName::FileOutput,
                    action: Extract,
                },
                Action {
                    title: "Split PDF…",
                    icon: IconName::Scissors,
                    action: Split,
                },
                Action {
                    title: "Crop & Ukuran Kertas…",
                    icon: IconName::Crop,
                    action: CropPaper,
                },
                Separator,
                Label("Konversi & Ekspor"),
                Action {
                    title: "Ekspor Gambar (PNG / JPEG)…",
                    icon: IconName::Images,
                    action: Png,
                },
                Action {
                    title: "Ekspor Teks (TXT)…",
                    icon: IconName::FileText,
                    action: ExportTxt,
                },
                Action {
                    title: "Ekstrak Gambar Asli…",
                    icon: IconName::ImageDown,
                    action: ExtractImages,
                },
                Action {
                    title: "Gambar ke PDF…",
                    icon: IconName::ImagePlus,
                    action: ImagesToPdf,
                },
                Action {
                    title: "Capture Soal Cepat (Floating Widget)…",
                    icon: IconName::Camera,
                    action: QuickCapture,
                },
                Separator,
                Label("Tanda & Properti"),
                Action {
                    title: "Nomor Halaman…",
                    icon: IconName::Hash,
                    action: PageNumbers,
                },
                Action {
                    title: "Watermark…",
                    icon: IconName::Stamp,
                    action: Watermark,
                },
                Action {
                    title: "Flatten PDF…",
                    icon: IconName::Layers,
                    action: FlattenPdf,
                },
                Action {
                    title: "Properti & Metadata PDF…",
                    icon: IconName::FileCog,
                    action: EditMetadata,
                },
                Action {
                    title: "Tinjau Kualitas Jurnal…",
                    icon: IconName::GraduationCap,
                    action: JournalReview,
                },
                Separator,
                Label("Optimasi & Ukuran"),
                Action {
                    title: "Optimize PDF (lossless)…",
                    icon: IconName::Sparkles,
                    action: Optimize,
                },
                Action {
                    title: "Kompres PDF (Ukuran)…",
                    icon: IconName::Shrink,
                    action: CompressPdf,
                },
                Separator,
                Label("Keamanan & Privasi"),
                Action {
                    title: "Sensor Permanen (Redaction)…",
                    icon: IconName::EyeOff,
                    action: RedactPdf,
                },
                Action {
                    title: "Lindungi PDF (Password)…",
                    icon: IconName::Lock,
                    action: EncryptPdf,
                },
                Action {
                    title: "Buka Kunci PDF…",
                    icon: IconName::LockOpen,
                    action: DecryptPdf,
                },
                #[cfg(windows)]
                Separator,
                #[cfg(windows)]
                Label("Integrasi Windows"),
                #[cfg(windows)]
                Action {
                    title: "Integrasi Menu Explorer…",
                    icon: IconName::FolderCog,
                    action: ShellIntegration,
                },
            ],
        },
        MenuGroupSpec {
            label: "Bantuan",
            icon: IconName::CircleQuestionMark,
            separator_before: true,
            min_width: 200.,
            scrollable: false,
            check_side_right: false,
            entries: vec![
                Action {
                    title: "Daftar shortcut",
                    icon: IconName::Keyboard,
                    action: Help,
                },
                Separator,
                #[cfg(windows)]
                Action {
                    title: "Periksa pembaruan",
                    icon: IconName::RefreshCw,
                    action: CheckUpdates,
                },
                Action {
                    title: "Tentang Origo",
                    icon: IconName::Info,
                    action: About,
                },
            ],
        },
    ]
}

pub(super) fn resolve_groups(shell: &WindowShell, cx: &gpui::App) -> Vec<ResolvedGroup> {
    menu_groups()
        .into_iter()
        .map(|group| ResolvedGroup {
            label: group.label,
            icon: group.icon,
            separator_before: group.separator_before,
            min_width: group.min_width,
            scrollable: group.scrollable,
            check_side_right: group.check_side_right,
            entries: group
                .entries
                .into_iter()
                .map(|entry| match entry {
                    MenuEntrySpec::Label(text) => ResolvedEntry::Label(text),
                    MenuEntrySpec::Separator => ResolvedEntry::Separator,
                    MenuEntrySpec::Action {
                        title,
                        icon,
                        action,
                    } => ResolvedEntry::Action {
                        title,
                        icon,
                        action,
                        enabled: shell.enabled(action, cx),
                        checked: shell.checked(action, cx),
                    },
                })
                .collect(),
        })
        .collect()
}

pub(super) fn populate_application_menu(
    mut menu: PopupMenu,
    groups: &[ResolvedGroup],
    weak: WeakEntity<WindowShell>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    menu = menu.min_w(px(180.));
    let submenu_max_height = (window.viewport_size().height - px(24.)).max(px(240.));
    for group in groups {
        if group.separator_before {
            menu = menu.separator();
        }
        let entries = group.entries.clone();
        let min_width = group.min_width;
        let scrollable = group.scrollable;
        let check_side_right = group.check_side_right;
        let weak = weak.clone();
        menu = menu.submenu_with_icon(
            Some(Icon::new(group.icon)),
            group.label,
            window,
            cx,
            move |mut submenu, _, _| {
                submenu = submenu.min_w(px(min_width));
                if check_side_right {
                    submenu = submenu.check_side(Side::Right);
                }
                if scrollable {
                    submenu = submenu.scrollable(true).max_h(submenu_max_height);
                }
                for entry in &entries {
                    match entry {
                        ResolvedEntry::Label(text) => {
                            submenu = submenu.label(*text);
                        }
                        ResolvedEntry::Separator => {
                            submenu = submenu.separator();
                        }
                        ResolvedEntry::Action {
                            title,
                            icon,
                            action,
                            enabled,
                            checked,
                        } => {
                            let weak = weak.clone();
                            let action = *action;
                            submenu = submenu.item(
                                PopupMenuItem::new(*title)
                                    .icon(*icon)
                                    .checked(*checked)
                                    .disabled(!*enabled)
                                    .on_click(move |_, window, cx| {
                                        let _ =
                                            weak.update(cx, |s, cx| s.action(action, window, cx));
                                    }),
                            );
                        }
                    }
                }
                submenu
            },
        );
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action_is_known(action: MenuAction) -> bool {
        use MenuAction::*;
        match action {
            Open | Reopen | ClearSession | ClearOcr | OcrBatch | OcrExport | Compare
            | ExitCompare | DuplicateView | Save | Print | Close | Quit | Undo | Redo | Copy
            | Find | Select | Clear | Sidebar | Panel | First | Previous | Next | Last
            | FitPage | FitWidth | Light | Dark | Organize | Import | Extract | Split | Png
            | ExportTxt | ExtractImages | ImagesToPdf | QuickCapture | Optimize | CompressPdf
            | RedactPdf | CropPaper | FlattenPdf | EditMetadata | JournalReview | PageNumbers
            | Watermark | EncryptPdf | DecryptPdf | Help | About => true,
            #[cfg(windows)]
            HideOcrTray | ShellIntegration | CheckUpdates => true,
        }
    }

    #[test]
    fn menu_groups_cover_all_actions_without_duplicates_or_broken_separators() {
        let groups = menu_groups();
        let top_labels: Vec<&str> = groups.iter().map(|g| g.label).collect();
        assert_eq!(
            top_labels,
            vec!["Berkas", "Edit", "Tampilan", "Alat", "Bantuan"]
        );

        let mut seen = Vec::new();
        for group in &groups {
            assert!(!group.entries.is_empty(), "empty group {}", group.label);
            assert!(
                !matches!(group.entries.first(), Some(MenuEntrySpec::Separator)),
                "leading separator in {}",
                group.label
            );
            assert!(
                !matches!(group.entries.last(), Some(MenuEntrySpec::Separator)),
                "trailing separator in {}",
                group.label
            );
            let mut prev_separator = false;
            for entry in &group.entries {
                match entry {
                    MenuEntrySpec::Separator => {
                        assert!(!prev_separator, "consecutive separators in {}", group.label);
                        prev_separator = true;
                    }
                    MenuEntrySpec::Label(label) => {
                        assert!(!label.is_empty(), "empty section label in {}", group.label);
                        prev_separator = false;
                    }
                    MenuEntrySpec::Action { action, title, .. } => {
                        assert!(!title.is_empty(), "empty action title in {}", group.label);
                        assert!(action_is_known(*action));
                        assert!(
                            !seen.contains(action),
                            "duplicate action {:?} in {}",
                            action,
                            group.label
                        );
                        seen.push(*action);
                        prev_separator = false;
                    }
                }
            }
        }

        #[cfg(windows)]
        let expected_count = 54;
        #[cfg(not(windows))]
        let expected_count = 51;
        assert_eq!(seen.len(), expected_count);
    }

    #[test]
    fn alat_menu_is_categorized_with_labels_and_separators() {
        let groups = menu_groups();
        let alat = groups.iter().find(|g| g.label == "Alat");
        assert!(alat.is_some());
        let Some(alat) = alat else {
            return;
        };
        assert!(alat.scrollable);
        let section_labels: Vec<&str> = alat
            .entries
            .iter()
            .filter_map(|e| match e {
                MenuEntrySpec::Label(text) => Some(*text),
                _ => None,
            })
            .collect();
        #[cfg(windows)]
        assert_eq!(
            section_labels,
            vec![
                "Pengaturan Halaman",
                "Konversi & Ekspor",
                "Tanda & Properti",
                "Optimasi & Ukuran",
                "Keamanan & Privasi",
                "Integrasi Windows",
            ]
        );
        #[cfg(not(windows))]
        assert_eq!(
            section_labels,
            vec![
                "Pengaturan Halaman",
                "Konversi & Ekspor",
                "Tanda & Properti",
                "Optimasi & Ukuran",
                "Keamanan & Privasi",
            ]
        );
        let separator_count = alat
            .entries
            .iter()
            .filter(|e| matches!(e, MenuEntrySpec::Separator))
            .count();
        assert_eq!(separator_count + 1, section_labels.len());
    }
}
