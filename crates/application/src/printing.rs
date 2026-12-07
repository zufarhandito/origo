//! Print ranges, duplex/booklet imposition, and immutable page snapshots.
//! Printing never marks a revision clean.
use crate::export::{ExportError, ExportPlan};

pub const MAX_GUTTER_MM: f32 = 25.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrintLayout {
    #[default]
    Standard,
    Booklet,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DuplexMode {
    #[default]
    OneSided,
    AutoLongEdge,
    AutoShortEdge,
    ManualGuided,
    FrontOnly,
    BackOnly,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BindingEdge {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignatureSize {
    #[default]
    WholeDocument,
    Sheets(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrintOptions {
    pub layout: PrintLayout,
    pub duplex: DuplexMode,
    pub binding: BindingEdge,
    pub signature: SignatureSize,
    pub gutter_mm: f32,
    pub reverse_back_pass: bool,
    pub fold_guide: bool,
}

impl Default for PrintOptions {
    fn default() -> Self {
        Self {
            layout: PrintLayout::Standard,
            duplex: DuplexMode::OneSided,
            binding: BindingEdge::Left,
            signature: SignatureSize::WholeDocument,
            gutter_mm: 0.0,
            reverse_back_pass: false,
            fold_guide: false,
        }
    }
}

impl PrintOptions {
    pub fn normalized(mut self) -> Result<Self, ExportError> {
        if !self.gutter_mm.is_finite() || self.gutter_mm < 0.0 || self.gutter_mm > MAX_GUTTER_MM {
            return Err(ExportError::InvalidPlan);
        }
        if let SignatureSize::Sheets(n) = self.signature
            && (n == 0 || n > 256)
        {
            return Err(ExportError::InvalidPlan);
        }
        if self.layout == PrintLayout::Booklet && self.duplex == DuplexMode::OneSided {
            // Booklet always requires front + back sides; default to short-edge auto duplex.
            self.duplex = DuplexMode::AutoShortEdge;
        }
        Ok(self)
    }

    pub fn is_landscape_preferred(&self) -> bool {
        self.layout == PrintLayout::Booklet
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetFace {
    Front,
    Back,
}

/// One physical side to be drawn onto a single sheet face.
/// Indices refer to positions within `PrintPlan::indices` (the rendered PNG sequence).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrintSide {
    pub sheet: usize,
    pub signature: usize,
    pub face: SheetFace,
    /// Left slot in Booklet mode, or the single page in Standard mode. `None` = blank.
    pub left: Option<usize>,
    /// Right slot in Booklet mode, always `None` in Standard mode.
    pub right: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrintSummary {
    pub source_pages: usize,
    pub physical_sheets: usize,
    pub signature_count: usize,
    pub blank_slots: usize,
    pub pass1_sides: usize,
    pub pass2_sides: usize,
}

#[derive(Clone)]
pub struct PrintPlan {
    pub snapshot: ExportPlan,
    pub indices: Vec<usize>,
    pub options: PrintOptions,
}

impl PrintPlan {
    pub fn new(snapshot: ExportPlan, range: &str) -> Result<Self, ExportError> {
        Self::with_options(snapshot, range, PrintOptions::default())
    }

    pub fn with_options(
        snapshot: ExportPlan,
        range: &str,
        options: PrintOptions,
    ) -> Result<Self, ExportError> {
        let options = options.normalized()?;
        let count = snapshot.pages().len();
        if count == 0 || range.len() > 4096 {
            return Err(ExportError::InvalidPlan);
        }
        let mut indices = Vec::new();
        if range.trim().is_empty() {
            indices.extend(0..count);
        } else {
            for part in range.split(',') {
                let mut numbers = part.trim().split('-');
                let first = numbers
                    .next()
                    .and_then(|n| n.trim().parse::<usize>().ok())
                    .filter(|n| *n > 0 && *n <= count)
                    .ok_or(ExportError::InvalidPlan)?;
                let last = match numbers.next() {
                    Some(n) => n
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .filter(|n| *n >= first && *n <= count)
                        .ok_or(ExportError::InvalidPlan)?,
                    None => first,
                };
                if numbers.next().is_some() {
                    return Err(ExportError::InvalidPlan);
                }
                for index in first - 1..last {
                    if !indices.contains(&index) {
                        indices.push(index);
                    }
                }
            }
        }
        if indices.is_empty() {
            return Err(ExportError::InvalidPlan);
        }
        // Print ranges select pages in workspace order, not comma-entry order.
        indices.sort_unstable();
        Ok(Self {
            snapshot,
            indices,
            options,
        })
    }

    /// Build all physical sheets (front + back pair per sheet) in binding order.
    pub fn sheets(&self) -> Vec<(PrintSide, Option<PrintSide>)> {
        let total = self.indices.len();
        match self.options.layout {
            PrintLayout::Standard => {
                if self.options.duplex == DuplexMode::OneSided {
                    return (0..total)
                        .map(|i| {
                            (
                                PrintSide {
                                    sheet: i + 1,
                                    signature: 1,
                                    face: SheetFace::Front,
                                    left: Some(i),
                                    right: None,
                                },
                                None,
                            )
                        })
                        .collect();
                }
                let sheet_count = total.div_ceil(2);
                (0..sheet_count)
                    .map(|s| {
                        let front = PrintSide {
                            sheet: s + 1,
                            signature: 1,
                            face: SheetFace::Front,
                            left: Some(s * 2),
                            right: None,
                        };
                        let back = PrintSide {
                            sheet: s + 1,
                            signature: 1,
                            face: SheetFace::Back,
                            left: (s * 2 + 1 < total).then_some(s * 2 + 1),
                            right: None,
                        };
                        (front, Some(back))
                    })
                    .collect()
            }
            PrintLayout::Booklet => {
                let chunk_pages = match self.options.signature {
                    SignatureSize::WholeDocument => total.max(1),
                    SignatureSize::Sheets(sheets) => sheets.saturating_mul(4).max(4),
                };
                let mut result = Vec::new();
                let mut global_sheet = 0usize;
                let mut offset = 0usize;
                let mut signature_idx = 0usize;
                while offset < total {
                    signature_idx += 1;
                    let end = (offset + chunk_pages).min(total);
                    let len = end - offset;
                    let padded = len.div_ceil(4) * 4;
                    let sig_sheets = padded / 4;
                    let slot =
                        |local: usize| -> Option<usize> { (local < len).then_some(offset + local) };
                    for s in 0..sig_sheets {
                        global_sheet += 1;
                        let high_front = padded - 1 - 2 * s;
                        let low_front = 2 * s;
                        let low_back = 2 * s + 1;
                        let high_back = padded - 2 - 2 * s;
                        let (front_left, front_right, back_left, back_right) =
                            match self.options.binding {
                                BindingEdge::Left => (
                                    slot(high_front),
                                    slot(low_front),
                                    slot(low_back),
                                    slot(high_back),
                                ),
                                BindingEdge::Right => (
                                    slot(low_front),
                                    slot(high_front),
                                    slot(high_back),
                                    slot(low_back),
                                ),
                            };
                        result.push((
                            PrintSide {
                                sheet: global_sheet,
                                signature: signature_idx,
                                face: SheetFace::Front,
                                left: front_left,
                                right: front_right,
                            },
                            Some(PrintSide {
                                sheet: global_sheet,
                                signature: signature_idx,
                                face: SheetFace::Back,
                                left: back_left,
                                right: back_right,
                            }),
                        ));
                    }
                    offset = end;
                }
                result
            }
        }
    }

    /// Split scheduled sides into Pass 1 (always printed) and optional Pass 2 (ManualGuided).
    pub fn passes(&self) -> (Vec<PrintSide>, Vec<PrintSide>) {
        let sheets = self.sheets();
        match self.options.duplex {
            DuplexMode::OneSided => (sheets.into_iter().map(|(f, _)| f).collect(), Vec::new()),
            DuplexMode::AutoLongEdge | DuplexMode::AutoShortEdge => {
                let mut sides = Vec::with_capacity(sheets.len() * 2);
                for (front, back) in sheets {
                    sides.push(front);
                    if let Some(back) = back {
                        // In Standard Auto-Duplex with odd page count, omit the trailing blank
                        // back side so virtual PDF and physical printers do not add a blank page.
                        let is_trailing_standard_blank = self.options.layout
                            == PrintLayout::Standard
                            && back.left.is_none()
                            && back.right.is_none();
                        if !is_trailing_standard_blank {
                            sides.push(back);
                        }
                    }
                }
                (sides, Vec::new())
            }
            DuplexMode::FrontOnly => (sheets.into_iter().map(|(f, _)| f).collect(), Vec::new()),
            DuplexMode::BackOnly => {
                let mut backs: Vec<PrintSide> = sheets.into_iter().filter_map(|(_, b)| b).collect();
                if self.options.reverse_back_pass {
                    backs.reverse();
                } else if self.options.layout == PrintLayout::Standard
                    && backs
                        .last()
                        .is_some_and(|b| b.left.is_none() && b.right.is_none())
                {
                    backs.pop();
                }
                (backs, Vec::new())
            }
            DuplexMode::ManualGuided => {
                let fronts: Vec<PrintSide> = sheets.iter().map(|(f, _)| *f).collect();
                let mut backs: Vec<PrintSide> = sheets.into_iter().filter_map(|(_, b)| b).collect();
                if self.options.reverse_back_pass {
                    // Keep any blank back side on the last sheet so reversed paper stacks stay
                    // aligned with every sheet printed during Pass 1.
                    backs.reverse();
                } else if self.options.layout == PrintLayout::Standard
                    && backs
                        .last()
                        .is_some_and(|b| b.left.is_none() && b.right.is_none())
                {
                    backs.pop();
                }
                (fronts, backs)
            }
        }
    }

    pub fn summary(&self) -> PrintSummary {
        let sheets = self.sheets();
        let (pass1, pass2) = self.passes();
        let signature_count = sheets.last().map_or(0, |(f, _)| f.signature);
        let blank_slots = if self.options.layout == PrintLayout::Booklet {
            sheets
                .iter()
                .map(|(f, b)| {
                    usize::from(f.left.is_none())
                        + usize::from(f.right.is_none())
                        + b.map_or(0, |b| {
                            usize::from(b.left.is_none()) + usize::from(b.right.is_none())
                        })
                })
                .sum()
        } else {
            sheets
                .iter()
                .filter(|(_, b)| b.is_some_and(|b| b.left.is_none()))
                .count()
        };
        PrintSummary {
            source_pages: self.indices.len(),
            physical_sheets: sheets.len(),
            signature_count,
            blank_slots,
            pass1_sides: pass1.len(),
            pass2_sides: pass2.len(),
        }
    }

    /// Expected page count when printing to Microsoft Print to PDF (single virtual output file).
    pub fn expected_virtual_pdf_pages(&self) -> usize {
        let (pass1, pass2) = self.passes();
        if pass2.is_empty() {
            pass1.len()
        } else {
            // Virtual PDF combines all sides sequentially without physical paper flip pauses.
            pass1.len() + pass2.len()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_snapshot(page_count: usize) -> Result<ExportPlan, Box<dyn std::error::Error>> {
        use crate::{
            ExportSupport, PageGeometry, SourceDocument, SourceFingerprint, SourceId, Workspace,
        };
        let w = Workspace::new(SourceDocument {
            id: SourceId(1),
            path: "fixture.pdf".into(),
            fingerprint: SourceFingerprint {
                bytes: 1,
                modified_ns: 0,
            },
            geometries: vec![
                PageGeometry {
                    width_points: 595.,
                    height_points: 842.,
                    quarter_turns: 0,
                };
                page_count
            ],
            annotations: vec![],
            export_support: ExportSupport::NotPreflighted,
        })?;
        Ok(ExportPlan::capture(&w, 1, crate::export::ExportScope::All)?)
    }

    #[test]
    fn ranges_reject_bad_input_and_keep_workspace_order() -> Result<(), Box<dyn std::error::Error>>
    {
        let capture = || synthetic_snapshot(5);
        assert_eq!(
            PrintPlan::new(capture()?, "5,1-3,2")?.indices,
            vec![0, 1, 2, 4]
        );
        for text in ["0", "6", "4-2", "1-2-3", "1,", "x"] {
            assert!(PrintPlan::new(capture()?, text).is_err());
        }
        assert_eq!(PrintPlan::new(capture()?, "")?.indices.len(), 5);
        Ok(())
    }

    #[test]
    fn booklet_eight_pages_left_binding_imposes_two_folded_sheets()
    -> Result<(), Box<dyn std::error::Error>> {
        let plan = PrintPlan::with_options(
            synthetic_snapshot(8)?,
            "",
            PrintOptions {
                layout: PrintLayout::Booklet,
                duplex: DuplexMode::AutoShortEdge,
                binding: BindingEdge::Left,
                ..Default::default()
            },
        )?;
        let (sides, pass2) = plan.passes();
        assert!(pass2.is_empty());
        // 1-based page numbers: [8|1], [2|7], [6|3], [4|5]
        let pairs: Vec<(Option<usize>, Option<usize>)> =
            sides.iter().map(|s| (s.left, s.right)).collect();
        assert_eq!(
            pairs,
            vec![
                (Some(7), Some(0)),
                (Some(1), Some(6)),
                (Some(5), Some(2)),
                (Some(3), Some(4)),
            ]
        );
        assert_eq!(plan.summary().physical_sheets, 2);
        assert_eq!(plan.summary().blank_slots, 0);
        assert_eq!(plan.expected_virtual_pdf_pages(), 4);
        Ok(())
    }

    #[test]
    fn booklet_five_pages_pads_trailing_blanks_and_right_binding_mirrors()
    -> Result<(), Box<dyn std::error::Error>> {
        let left_plan = PrintPlan::with_options(
            synthetic_snapshot(5)?,
            "",
            PrintOptions {
                layout: PrintLayout::Booklet,
                duplex: DuplexMode::AutoShortEdge,
                binding: BindingEdge::Left,
                ..Default::default()
            },
        )?;
        let (sides, _) = left_plan.passes();
        let pairs: Vec<(Option<usize>, Option<usize>)> =
            sides.iter().map(|s| (s.left, s.right)).collect();
        // Sheet 1: Front [Blank | 1], Back [2 | Blank]; Sheet 2: Front [Blank | 3], Back [4 | 5]
        assert_eq!(
            pairs,
            vec![
                (None, Some(0)),
                (Some(1), None),
                (None, Some(2)),
                (Some(3), Some(4)),
            ]
        );
        assert_eq!(left_plan.summary().blank_slots, 3);

        let right_plan = PrintPlan::with_options(
            synthetic_snapshot(4)?,
            "",
            PrintOptions {
                layout: PrintLayout::Booklet,
                duplex: DuplexMode::AutoShortEdge,
                binding: BindingEdge::Right,
                ..Default::default()
            },
        )?;
        let (right_sides, _) = right_plan.passes();
        let right_pairs: Vec<(Option<usize>, Option<usize>)> =
            right_sides.iter().map(|s| (s.left, s.right)).collect();
        assert_eq!(right_pairs, vec![(Some(0), Some(3)), (Some(2), Some(1))]);
        Ok(())
    }

    #[test]
    fn booklet_signatures_split_thick_books_into_independent_bundles()
    -> Result<(), Box<dyn std::error::Error>> {
        let plan = PrintPlan::with_options(
            synthetic_snapshot(20)?,
            "",
            PrintOptions {
                layout: PrintLayout::Booklet,
                duplex: DuplexMode::AutoShortEdge,
                binding: BindingEdge::Left,
                signature: SignatureSize::Sheets(4), // 16 pages per bundle
                ..Default::default()
            },
        )?;
        let sheets = plan.sheets();
        assert_eq!(sheets.len(), 5);
        assert_eq!(plan.summary().signature_count, 2);
        // Bundle 1 (pages 0..16), outer sheet front is [15 | 0]
        assert_eq!(sheets[0].0.signature, 1);
        assert_eq!((sheets[0].0.left, sheets[0].0.right), (Some(15), Some(0)));
        // Bundle 2 (pages 16..20), 1 sheet: front [19 | 16], back [17 | 18]
        assert_eq!(sheets[4].0.signature, 2);
        assert_eq!((sheets[4].0.left, sheets[4].0.right), (Some(19), Some(16)));
        assert_eq!(
            sheets[4].1.map(|b| (b.left, b.right)),
            Some((Some(17), Some(18)))
        );
        Ok(())
    }

    #[test]
    fn manual_duplex_reversed_keeps_odd_page_blank_for_stack_alignment()
    -> Result<(), Box<dyn std::error::Error>> {
        let plan = PrintPlan::with_options(
            synthetic_snapshot(5)?,
            "",
            PrintOptions {
                layout: PrintLayout::Standard,
                duplex: DuplexMode::ManualGuided,
                reverse_back_pass: true,
                ..Default::default()
            },
        )?;
        let (pass1, pass2) = plan.passes();
        assert_eq!(
            pass1.iter().map(|s| s.left).collect::<Vec<_>>(),
            vec![Some(0), Some(2), Some(4)]
        );
        // Reversed back pass starts with None (blank back for page 5) so page 4 lands behind page 3!
        assert_eq!(
            pass2.iter().map(|s| s.left).collect::<Vec<_>>(),
            vec![None, Some(3), Some(1)]
        );

        let forward_plan = PrintPlan::with_options(
            synthetic_snapshot(5)?,
            "",
            PrintOptions {
                layout: PrintLayout::Standard,
                duplex: DuplexMode::ManualGuided,
                ..Default::default()
            },
        )?;
        assert!(!forward_plan.options.reverse_back_pass);
        let (_, pass2_forward) = forward_plan.passes();
        // Default forward order omits the trailing blank sheet at the end and pairs 1/2, 3/4, 5/blank
        // when the user flips a face-up stack like a book (sheet 1 feeds first).
        assert_eq!(
            pass2_forward.iter().map(|s| s.left).collect::<Vec<_>>(),
            vec![Some(1), Some(3)]
        );

        let booklet_manual = PrintPlan::with_options(
            synthetic_snapshot(8)?,
            "",
            PrintOptions {
                layout: PrintLayout::Booklet,
                duplex: DuplexMode::ManualGuided,
                ..Default::default()
            },
        )?;
        let (b_pass1, b_pass2) = booklet_manual.passes();
        assert_eq!(
            b_pass1
                .iter()
                .map(|s| (s.left, s.right))
                .collect::<Vec<_>>(),
            vec![(Some(7), Some(0)), (Some(5), Some(2))]
        );
        assert_eq!(
            b_pass2
                .iter()
                .map(|s| (s.left, s.right))
                .collect::<Vec<_>>(),
            vec![(Some(1), Some(6)), (Some(3), Some(4))]
        );
        Ok(())
    }

    #[test]
    fn options_validation_rejects_out_of_range_gutter_and_zero_signature()
    -> Result<(), Box<dyn std::error::Error>> {
        assert!(
            PrintPlan::with_options(
                synthetic_snapshot(4)?,
                "",
                PrintOptions {
                    gutter_mm: 30.0,
                    ..Default::default()
                },
            )
            .is_err()
        );
        assert!(
            PrintPlan::with_options(
                synthetic_snapshot(4)?,
                "",
                PrintOptions {
                    signature: SignatureSize::Sheets(0),
                    ..Default::default()
                },
            )
            .is_err()
        );
        Ok(())
    }
}
