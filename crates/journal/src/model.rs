//! Domain models, filters, and sorting for local academic journal quality review.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Quartile {
    Q1,
    Q2,
    Q3,
    Q4,
}

impl Quartile {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "Q1" => Some(Self::Q1),
            "Q2" => Some(Self::Q2),
            "Q3" => Some(Self::Q3),
            "Q4" => Some(Self::Q4),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Q1 => "Q1",
            Self::Q2 => "Q2",
            Self::Q3 => "Q3",
            Self::Q4 => "Q4",
        }
    }

    pub fn rank_score(self) -> u8 {
        match self {
            Self::Q1 => 1,
            Self::Q2 => 2,
            Self::Q3 => 3,
            Self::Q4 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SintaTier {
    S1,
    S2,
    S3,
    S4,
    S5,
    S6,
}

impl SintaTier {
    pub fn parse(raw: &str) -> Option<Self> {
        let upper = raw.trim().to_ascii_uppercase();
        let cleaned = upper
            .strip_prefix("SINTA")
            .map(str::trim)
            .unwrap_or(upper.as_str())
            .trim_start_matches(['-', ':', ' ']);
        match cleaned {
            "S1" | "1" => Some(Self::S1),
            "S2" | "2" => Some(Self::S2),
            "S3" | "3" => Some(Self::S3),
            "S4" | "4" => Some(Self::S4),
            "S5" | "5" => Some(Self::S5),
            "S6" | "6" => Some(Self::S6),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::S1 => "SINTA 1",
            Self::S2 => "SINTA 2",
            Self::S3 => "SINTA 3",
            Self::S4 => "SINTA 4",
            Self::S5 => "SINTA 5",
            Self::S6 => "SINTA 6",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::S1 => "S1",
            Self::S2 => "S2",
            Self::S3 => "S3",
            Self::S4 => "S4",
            Self::S5 => "S5",
            Self::S6 => "S6",
        }
    }

    pub fn rank_score(self) -> u8 {
        match self {
            Self::S1 => 1,
            Self::S2 => 2,
            Self::S3 => 3,
            Self::S4 => 4,
            Self::S5 => 5,
            Self::S6 => 6,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedSignals {
    pub doi: Option<String>,
    pub issns: Vec<String>,
    pub title_guess: Option<String>,
    pub journal_guess: Option<String>,
    pub year_guess: Option<u16>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct JournalRecord {
    pub title: String,
    pub issns: Vec<String>,
    pub quartile: Option<Quartile>,
    pub sjr: Option<f32>,
    pub h_index: Option<u32>,
    pub sjr_year: Option<u16>,
    pub sinta: Option<SintaTier>,
    pub sinta_year: Option<u16>,
    pub publisher: Option<String>,
    pub country: Option<String>,
    pub categories: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchSource {
    OfflineIssn,
    OfflineTitle,
    OnlineDoi,
    OnlineTitle,
    Unmatched,
    Error(String),
}

impl MatchSource {
    pub fn label(&self) -> &'static str {
        match self {
            Self::OfflineIssn => "Offline (ISSN)",
            Self::OfflineTitle => "Offline (Judul Jurnal)",
            Self::OnlineDoi => "Online (DOI → OpenAlex/Crossref)",
            Self::OnlineTitle => "Online (Judul → OpenAlex)",
            Self::Unmatched => "Belum terdeteksi",
            Self::Error(_) => "Gagal dibaca",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaperReview {
    pub path: PathBuf,
    pub file_name: String,
    pub title: String,
    pub journal_name: Option<String>,
    pub doi: Option<String>,
    pub issns: Vec<String>,
    pub year: Option<u16>,
    pub citations: Option<u32>,
    pub quartile: Option<Quartile>,
    pub sjr: Option<f32>,
    pub h_index: Option<u32>,
    pub sjr_year: Option<u16>,
    pub sinta: Option<SintaTier>,
    pub sinta_year: Option<u16>,
    pub publisher: Option<String>,
    pub country: Option<String>,
    pub categories: Option<String>,
    pub match_source: MatchSource,
    pub from_cache: bool,
    pub needs_online_lookup: bool,
}

impl PaperReview {
    pub fn has_ranking(&self) -> bool {
        self.quartile.is_some() || self.sinta.is_some()
    }

    /// Lower is better for sorting by highest academic rank (Q1 < Q2 < Q3 < Q4 < S1..S6 < Unmatched).
    pub fn composite_rank_key(&self) -> (u8, u8, u32) {
        let q = self.quartile.map_or(99, Quartile::rank_score);
        let s = self.sinta.map_or(99, SintaTier::rank_score);
        let primary = match (self.quartile, self.sinta) {
            (Some(_), _) => q,
            (None, Some(_)) => 10 + s,
            (None, None) => 99,
        };
        let secondary = s;
        let inv_sjr = self
            .sjr
            .map(|v| u32::MAX.saturating_sub((v.max(0.0) * 1000.0) as u32))
            .unwrap_or(u32::MAX);
        (primary, secondary, inv_sjr)
    }

    pub fn scimago_search_url(&self) -> Option<String> {
        let query = self
            .issns
            .first()
            .cloned()
            .or_else(|| self.journal_name.clone())?;
        Some(format!(
            "https://www.scimagojr.com/journalsearch.php?q={}",
            percent_encode_query(&query)
        ))
    }

    pub fn sinta_search_url(&self) -> Option<String> {
        let query = self
            .issns
            .first()
            .map(|i| format_issn_hyphen(i))
            .or_else(|| self.journal_name.clone())?;
        Some(format!(
            "https://sinta.kemdiktisaintek.go.id/journals?q={}",
            percent_encode_query(&query)
        ))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReviewFilter {
    #[default]
    All,
    Q1,
    Q2,
    Q3Q4,
    Sinta12,
    Sinta36,
    Unmatched,
}

impl ReviewFilter {
    pub fn matches(self, item: &PaperReview) -> bool {
        match self {
            Self::All => true,
            Self::Q1 => item.quartile == Some(Quartile::Q1),
            Self::Q2 => item.quartile == Some(Quartile::Q2),
            Self::Q3Q4 => matches!(item.quartile, Some(Quartile::Q3 | Quartile::Q4)),
            Self::Sinta12 => matches!(item.sinta, Some(SintaTier::S1 | SintaTier::S2)),
            Self::Sinta36 => matches!(
                item.sinta,
                Some(SintaTier::S3 | SintaTier::S4 | SintaTier::S5 | SintaTier::S6)
            ),
            Self::Unmatched => !item.has_ranking(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReviewSort {
    #[default]
    Rank,
    Citations,
    Year,
    FileName,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReviewSummary {
    pub total: usize,
    pub q1: usize,
    pub q2: usize,
    pub q3_q4: usize,
    pub sinta_1_2: usize,
    pub sinta_3_6: usize,
    pub unmatched: usize,
    pub pending_online: usize,
}

impl ReviewSummary {
    pub fn from_reviews(reviews: &[PaperReview]) -> Self {
        let mut s = Self {
            total: reviews.len(),
            ..Default::default()
        };
        for r in reviews {
            match r.quartile {
                Some(Quartile::Q1) => s.q1 += 1,
                Some(Quartile::Q2) => s.q2 += 1,
                Some(Quartile::Q3 | Quartile::Q4) => s.q3_q4 += 1,
                None => {}
            }
            match r.sinta {
                Some(SintaTier::S1 | SintaTier::S2) => s.sinta_1_2 += 1,
                Some(SintaTier::S3 | SintaTier::S4 | SintaTier::S5 | SintaTier::S6) => {
                    s.sinta_3_6 += 1
                }
                None => {}
            }
            if !r.has_ranking() {
                s.unmatched += 1;
            }
            if r.needs_online_lookup {
                s.pending_online += 1;
            }
        }
        s
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DatabaseStats {
    pub scimago_count: usize,
    pub scimago_year: Option<u16>,
    pub sinta_count: usize,
    pub sinta_year: Option<u16>,
    pub cached_papers: usize,
}

pub fn filter_and_sort(
    reviews: &[PaperReview],
    filter: ReviewFilter,
    sort: ReviewSort,
    query: &str,
) -> Vec<usize> {
    let q = query.trim().to_ascii_lowercase();
    let mut indices: Vec<usize> = reviews
        .iter()
        .enumerate()
        .filter(|(_, r)| filter.matches(r))
        .filter(|(_, r)| {
            if q.is_empty() {
                return true;
            }
            r.file_name.to_ascii_lowercase().contains(&q)
                || r.title.to_ascii_lowercase().contains(&q)
                || r.journal_name
                    .as_deref()
                    .is_some_and(|j| j.to_ascii_lowercase().contains(&q))
                || r.doi
                    .as_deref()
                    .is_some_and(|d| d.to_ascii_lowercase().contains(&q))
                || r.issns.iter().any(|i| {
                    i.to_ascii_lowercase().contains(&q)
                        || format_issn_hyphen(i).to_ascii_lowercase().contains(&q)
                })
        })
        .map(|(i, _)| i)
        .collect();

    indices.sort_by(|&a, &b| {
        let ra = &reviews[a];
        let rb = &reviews[b];
        match sort {
            ReviewSort::Rank => ra
                .composite_rank_key()
                .cmp(&rb.composite_rank_key())
                .then_with(|| rb.citations.unwrap_or(0).cmp(&ra.citations.unwrap_or(0)))
                .then_with(|| {
                    ra.file_name
                        .to_ascii_lowercase()
                        .cmp(&rb.file_name.to_ascii_lowercase())
                }),
            ReviewSort::Citations => rb
                .citations
                .unwrap_or(0)
                .cmp(&ra.citations.unwrap_or(0))
                .then_with(|| ra.composite_rank_key().cmp(&rb.composite_rank_key())),
            ReviewSort::Year => rb
                .year
                .unwrap_or(0)
                .cmp(&ra.year.unwrap_or(0))
                .then_with(|| ra.composite_rank_key().cmp(&rb.composite_rank_key())),
            ReviewSort::FileName => ra
                .file_name
                .to_ascii_lowercase()
                .cmp(&rb.file_name.to_ascii_lowercase()),
        }
    });
    indices
}

pub fn normalize_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

pub fn format_issn_hyphen(issn8: &str) -> String {
    if issn8.len() == 8 {
        format!("{}-{}", &issn8[..4], &issn8[4..])
    } else {
        issn8.to_owned()
    }
}

pub fn percent_encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "%{other:02X}");
            }
        }
    }
    out
}
