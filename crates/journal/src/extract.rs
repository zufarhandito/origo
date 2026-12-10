//! Offline Page-1 academic signal extraction (DOI, ISO-3297 validated ISSN, year, title, journal).
use crate::model::ExtractedSignals;
use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// Validate an 8-character uppercase ISSN (without hyphen) using ISO 3297 check digit.
pub fn normalize_and_validate_issn(raw: &str) -> Option<String> {
    let digits: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if digits.len() != 8 {
        return None;
    }
    let bytes = digits.as_bytes();
    let mut sum: u32 = 0;
    for (idx, &b) in bytes.iter().enumerate() {
        let weight = 8u32.saturating_sub(idx as u32);
        let value = match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            b'X' if idx == 7 => 10,
            _ => return None,
        };
        sum += value * weight;
    }
    sum.is_multiple_of(11).then_some(digits)
}

fn doi_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\b(10\.\d{4,9}/[^\s\x00-\x1f<>\]\[{}]+)").ok())
        .as_ref()
}

fn labeled_issn_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:p-?issn|e-?issn|issn)\s*[:#]?\s*(\d{4})\s*[-–—]?\s*(\d{3}[\dxX])").ok()
    })
    .as_ref()
}

fn bare_issn_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(\d{4})-(\d{3}[\dxX])\b").ok())
        .as_ref()
}

fn year_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(19[89]\d|20[0-3]\d)\b").ok())
        .as_ref()
}

fn looks_like_year_range(issn8: &str) -> bool {
    if issn8.len() != 8 || !issn8.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Ok(first) = issn8[..4].parse::<u16>() else {
        return false;
    };
    let Ok(second) = issn8[4..].parse::<u16>() else {
        return false;
    };
    (1950..=2050).contains(&first)
        && (1950..=2050).contains(&second)
        && second >= first
        && second - first <= 30
}

fn clean_doi(raw: &str) -> Option<String> {
    let mut trimmed = raw.trim().trim_end_matches(|c: char| {
        matches!(
            c,
            '.' | ',' | ';' | ':' | ')' | ']' | '}' | '"' | '\'' | '>'
        )
    });
    // Handle unbalanced trailing closing paren when DOI itself contains '(' (rare IEEE/Wiley DOIs).
    while trimmed.ends_with(')')
        && trimmed.chars().filter(|&c| c == ')').count()
            > trimmed.chars().filter(|&c| c == '(').count()
    {
        trimmed = &trimmed[..trimmed.len() - 1];
    }
    if trimmed.len() < 8 || trimmed.len() > 200 || !trimmed.contains('/') {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

fn looks_like_journal_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if lower.len() < 8 || lower.len() > 160 {
        return false;
    }
    if lower.contains("http://")
        || lower.contains("https://")
        || lower.contains('@')
        || lower.contains('©')
        || lower.contains("copyright")
        || lower.contains("the author(s)")
        || lower.contains("under exclusive licence")
        || lower.contains("under exclusive license")
        || lower.contains("school of ")
        || lower.contains("department of ")
        || lower.contains("faculty of ")
        || lower.contains("university")
        || lower.contains("institute of technology")
    {
        return false;
    }
    [
        "journal of",
        "international journal",
        "jurnal ",
        "transactions on",
        "ieee ",
        "acm ",
        "proceedings of",
        "letters",
        "review of",
        "annals of",
        "bulletin of",
        "applied ",
        "expert systems",
        "empirical software",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn strip_journal_decorations(line: &str) -> String {
    let mut s = line.trim().to_owned();
    // Strip leading page/article numbers (e.g. "4624 IEEE TRANSACTIONS ON SOFTWARE ENGINEERING").
    if let Some(first_space) = s.find(' ') {
        let head = s[..first_space].trim();
        if !head.is_empty()
            && head.len() <= 6
            && head.bytes().all(|b| b.is_ascii_digit())
            && s[first_space + 1..].trim().len() >= 8
        {
            s = s[first_space + 1..].trim().to_owned();
        }
    }
    let lower = s.to_ascii_lowercase();
    for sep in [
        " | ", " · ", " — ", " - vol", ", vol.", ", vol ", " vol.", " volume ", ", no.", ", issue ",
    ] {
        if let Some(pos) = lower.find(sep)
            && pos >= 8
        {
            s.truncate(pos);
            break;
        }
    }
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '|' | '-' | ',' | ':' | '.'))
        .to_owned()
}

fn guess_title_from_lines(lines: &[&str]) -> Option<String> {
    for &line in lines.iter().take(18) {
        let trimmed = line.trim();
        let len = trimmed.chars().count();
        if !(18..=220).contains(&len) {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("issn")
            || lower.contains("doi:")
            || lower.contains("10.")
            || lower.contains("http://")
            || lower.contains("https://")
            || lower.contains("vol.")
            || lower.contains("volume ")
            || lower.starts_with("available online")
            || lower.starts_with("journal homepage")
            || lower.starts_with("contents lists")
            || lower.starts_with("research article")
            || lower.starts_with("original article")
            || lower.starts_with("review article")
            || lower.starts_with("received ")
            || lower.starts_with("copyright")
            || lower.contains('@')
        {
            continue;
        }
        let alpha_count = trimmed.chars().filter(|c| c.is_alphabetic()).count();
        if alpha_count * 2 < len {
            continue;
        }
        return Some(trimmed.to_owned());
    }
    None
}

pub fn title_from_filename(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Dokumen PDF");
    let cleaned = stem.replace(['_', '+'], " ");
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "Dokumen PDF".to_owned()
    } else {
        collapsed
    }
}

/// Extract academic metadata signals (DOI, ISSNs, publication year, title/journal guesses)
/// from the text of Page 1 (and optionally Page 2) of a PDF.
pub fn extract_signals(page_text: &str) -> ExtractedSignals {
    let mut signals = ExtractedSignals::default();

    if let Some(re) = doi_regex()
        && let Some(caps) = re.captures(page_text)
        && let Some(m) = caps.get(1)
    {
        signals.doi = clean_doi(m.as_str());
    }

    if let Some(re) = labeled_issn_regex() {
        for caps in re.captures_iter(page_text) {
            if let (Some(a), Some(b)) = (caps.get(1), caps.get(2)) {
                let combined = format!("{}{}", a.as_str(), b.as_str());
                if let Some(valid) = normalize_and_validate_issn(&combined)
                    && !signals.issns.contains(&valid)
                {
                    signals.issns.push(valid);
                }
            }
        }
    }

    // Fallback: look for bare `NNNN-NNNX` ONLY on lines mentioning ISSN or in header/footer area
    // when no labeled ISSN was found.
    if signals.issns.is_empty()
        && let Some(re) = bare_issn_regex()
    {
        for line in page_text.lines() {
            let lower = line.to_ascii_lowercase();
            if !(lower.contains("issn") || lower.contains("vol") || lower.contains("no.")) {
                continue;
            }
            for caps in re.captures_iter(line) {
                if let (Some(a), Some(b)) = (caps.get(1), caps.get(2)) {
                    let combined = format!("{}{}", a.as_str(), b.as_str());
                    if let Some(valid) = normalize_and_validate_issn(&combined)
                        && !looks_like_year_range(&valid)
                        && !signals.issns.contains(&valid)
                    {
                        signals.issns.push(valid);
                    }
                }
            }
        }
    }

    let lines: Vec<&str> = page_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();

    if let Some(re) = year_regex() {
        let header_slice: String = lines.iter().take(20).copied().collect::<Vec<_>>().join(" ");
        let mut best_year: Option<u16> = None;
        for caps in re.captures_iter(&header_slice) {
            if let Some(m) = caps.get(1)
                && let Ok(y) = m.as_str().parse::<u16>()
                && (1980..=2030).contains(&y)
            {
                best_year = Some(best_year.map_or(y, |prev| prev.max(y)));
            }
        }
        signals.year_guess = best_year;
    }

    for &line in lines.iter().take(28) {
        if looks_like_journal_line(line) {
            let cleaned = strip_journal_decorations(line);
            if cleaned.len() >= 8 {
                signals.journal_guess = Some(cleaned);
                break;
            }
        }
    }

    signals.title_guess = guess_title_from_lines(&lines);
    signals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_iso_3297_issn_and_rejects_date_ranges() {
        assert_eq!(
            normalize_and_validate_issn("0378-5955"),
            Some("03785955".into())
        );
        assert_eq!(
            normalize_and_validate_issn("2049-3630"),
            Some("20493630".into())
        );
        assert_eq!(
            normalize_and_validate_issn("0028-0836"),
            Some("00280836".into())
        );
        // Check digit X
        assert_eq!(
            normalize_and_validate_issn("1549-167X"),
            None // invalid checksum
        );
        assert_eq!(
            normalize_and_validate_issn("2434-561X"),
            Some("2434561X".into())
        );
        // Invalid checksum rejected; bare year-range passing mod-11 (2020-2024) ignored in free text.
        assert_eq!(normalize_and_validate_issn("2020-2025"), None);
        let sig = extract_signals("Proceedings Vol. 5 (2020-2024) No. 1");
        assert!(sig.issns.is_empty());
    }

    #[test]
    fn extracts_doi_issns_year_journal_and_title_from_page_one() {
        let sample = "\
Jurnal RESTI (Rekayasa Sistem dan Teknologi Informasi) Vol. 8 No. 2 (2024) 112-120
P-ISSN: 0028-0836 | E-ISSN: 2049-3630
DOI: https://doi.org/10.29207/resti.v8i2.5432.
Graph Neural Networks for Indonesian Document Classification
Ahmad Budi, Siti Rahma
Abstract — This paper presents a graph neural architecture...";

        let sig = extract_signals(sample);
        assert_eq!(sig.doi.as_deref(), Some("10.29207/resti.v8i2.5432"));
        assert_eq!(sig.issns, vec!["00280836", "20493630"]);
        assert_eq!(sig.year_guess, Some(2024));
        assert_eq!(
            sig.journal_guess.as_deref(),
            Some("Jurnal RESTI (Rekayasa Sistem dan Teknologi Informasi)")
        );
        assert_eq!(
            sig.title_guess.as_deref(),
            Some("Graph Neural Networks for Indonesian Document Classification")
        );
    }

    #[test]
    fn strips_leading_ieee_page_number_and_ignores_affiliation_or_copyright_lines() {
        let ieee = "\
4624 IEEE TRANSACTIONS ON SOFTWARE ENGINEERING, VOL. 49, NO. 10, OCTOBER 2023
Multi-Misconfiguration Diagnosis via Identifying Correlated Configuration Parameters
1School of Computer Science and Engineering, Example University
© The Author(s), under exclusive licence to Springer Nature 2023";
        let sig = extract_signals(ieee);
        assert_eq!(
            sig.journal_guess.as_deref(),
            Some("IEEE TRANSACTIONS ON SOFTWARE ENGINEERING")
        );
        assert_eq!(sig.year_guess, Some(2023));

        let non_journal = "\
1School of Computer Science and Engineering
© The Author(s), under exclusive licence to Springer Nature 2022
Upstream bug management in Linux distributions";
        let sig2 = extract_signals(non_journal);
        assert_eq!(sig2.journal_guess, None);
    }
}
