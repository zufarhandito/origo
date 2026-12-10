//! Bounded folder/PDF discovery, offline Page-1 scanning, and opt-in online enrichment.
use crate::{
    extract::{extract_signals, title_from_filename},
    model::{MatchSource, PaperReview},
    online::{lookup_by_doi, lookup_by_title},
    store::JournalStore,
};
use pdf_application::text::{TextExtractor, TextRequest};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub const MAX_DISCOVERED_PDFS: usize = 500;

fn path_dedup_key(path: &Path) -> String {
    let resolved = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        resolved
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        resolved.to_string_lossy().into_owned()
    }
}

fn is_pdf_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// Expand a list of files and/or folders into a deduplicated, sorted list of PDFs
/// (capped at `MAX_DISCOVERED_PDFS` so huge folders cannot exhaust memory).
pub fn discover_pdfs(inputs: &[PathBuf], recursive: bool) -> (Vec<PathBuf>, bool) {
    let mut seen = HashSet::new();
    let mut pdfs = Vec::new();
    let mut truncated = false;
    let mut stack: Vec<PathBuf> = inputs.to_vec();

    while let Some(path) = stack.pop() {
        if pdfs.len() >= MAX_DISCOVERED_PDFS {
            truncated = true;
            break;
        }
        if is_pdf_file(&path) {
            let key = path_dedup_key(&path);
            if seen.insert(key) {
                pdfs.push(path);
            }
        } else if path.is_dir() {
            let Ok(entries) = fs::read_dir(&path) else {
                continue;
            };
            let mut sub_dirs = Vec::new();
            let mut local_pdfs = Vec::new();
            for entry in entries.flatten() {
                let child = entry.path();
                if is_pdf_file(&child) {
                    local_pdfs.push(child);
                } else if recursive && child.is_dir() {
                    sub_dirs.push(child);
                }
            }
            for child in local_pdfs {
                if pdfs.len() >= MAX_DISCOVERED_PDFS {
                    truncated = true;
                    break;
                }
                let key = path_dedup_key(&child);
                if seen.insert(key) {
                    pdfs.push(child);
                }
            }
            if !truncated {
                for dir in sub_dirs {
                    stack.push(dir);
                }
            }
        }
    }

    pdfs.sort_by(|a, b| {
        a.file_name()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .cmp(&b.file_name().unwrap_or_default().to_ascii_lowercase())
    });
    (pdfs, truncated)
}

/// Scan a single PDF offline (checking SQLite cache first, then extracting Page 1 text via PDFium).
pub fn scan_single_pdf_offline<E: TextExtractor>(
    path: &Path,
    extractor: &E,
    store: &JournalStore,
) -> PaperReview {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dokumen.pdf")
        .to_owned();
    let fallback_title = title_from_filename(path);

    let fp = match pdf_platform::fingerprint(path) {
        Ok(fp) => fp,
        Err(_) => {
            return PaperReview {
                path: path.to_path_buf(),
                file_name,
                title: fallback_title,
                journal_name: None,
                doi: None,
                issns: vec![],
                year: None,
                citations: None,
                quartile: None,
                sjr: None,
                h_index: None,
                sjr_year: None,
                sinta: None,
                sinta_year: None,
                publisher: None,
                country: None,
                categories: None,
                match_source: MatchSource::Error("Berkas PDF tidak dapat diakses.".into()),
                from_cache: false,
                needs_online_lookup: false,
            };
        }
    };

    if let Ok(Some(cached)) = store.get_cached_review(path, fp.bytes, fp.modified_ns) {
        return cached;
    }

    let mut page_text = String::new();
    for page_index in 0..2u16 {
        let request = TextRequest {
            path: path.to_path_buf(),
            page_index,
            fingerprint: fp,
        };
        if let Ok(page) = extractor.extract_text(&request) {
            if !page_text.is_empty() {
                page_text.push('\n');
            }
            page_text.extend(page.chars.into_iter().map(|c| c.unicode));
        }
    }

    let signals = extract_signals(&page_text);
    let title = signals.title_guess.unwrap_or(fallback_title);

    let catalog_hit = store
        .lookup_merged(&signals.issns, signals.journal_guess.as_deref())
        .ok()
        .flatten();

    let review = if let Some((rec, by_issn)) = catalog_hit {
        let mut issns = signals.issns;
        for i in rec.issns {
            if !issns.contains(&i) {
                issns.push(i);
            }
        }
        PaperReview {
            path: path.to_path_buf(),
            file_name,
            title,
            journal_name: Some(rec.title),
            doi: signals.doi.clone(),
            issns,
            year: signals.year_guess,
            citations: None,
            quartile: rec.quartile,
            sjr: rec.sjr,
            h_index: rec.h_index,
            sjr_year: rec.sjr_year,
            sinta: rec.sinta,
            sinta_year: rec.sinta_year,
            publisher: rec.publisher,
            country: rec.country,
            categories: rec.categories,
            match_source: if by_issn {
                MatchSource::OfflineIssn
            } else {
                MatchSource::OfflineTitle
            },
            from_cache: false,
            // Allow optional online lookup if user wants citations or missing SJR/SINTA.
            needs_online_lookup: signals.doi.is_some()
                && rec.quartile.is_none()
                && rec.sinta.is_none(),
        }
    } else {
        let needs_online = signals.doi.is_some() || title.len() >= 18;
        PaperReview {
            path: path.to_path_buf(),
            file_name,
            title,
            journal_name: signals.journal_guess,
            doi: signals.doi,
            issns: signals.issns,
            year: signals.year_guess,
            citations: None,
            quartile: None,
            sjr: None,
            h_index: None,
            sjr_year: None,
            sinta: None,
            sinta_year: None,
            publisher: None,
            country: None,
            categories: None,
            match_source: MatchSource::Unmatched,
            from_cache: false,
            needs_online_lookup: needs_online,
        }
    };

    let _ = store.put_cached_review(path, fp.bytes, fp.modified_ns, &review);
    review
}

/// Opt-in online enrichment for one reviewed paper via OpenAlex/Crossref,
/// re-matching the discovered ISSNs & journal name against the local SCImago/SINTA SQLite store.
pub fn enrich_review_online(review: &mut PaperReview, store: &JournalStore) -> bool {
    let mut meta = None;
    let mut via_doi = false;

    if let Some(doi) = review.doi.as_deref()
        && let Ok(Some(found)) = lookup_by_doi(doi)
    {
        meta = Some(found);
        via_doi = true;
    }
    if meta.is_none()
        && let Ok(Some(found)) = lookup_by_title(&review.title)
    {
        meta = Some(found);
    }

    let Some(meta) = meta else {
        review.needs_online_lookup = false;
        return false;
    };

    if let Some(t) = meta.title {
        review.title = t;
    }
    if let Some(j) = meta.journal_name {
        review.journal_name = Some(j);
    }
    if let Some(d) = meta.doi {
        review.doi = Some(d);
    }
    if let Some(y) = meta.year {
        review.year = Some(y);
    }
    if let Some(c) = meta.citations {
        review.citations = Some(c);
    }
    if let Some(p) = meta.publisher {
        review.publisher = Some(p);
    }
    for issn in meta.issns {
        if !review.issns.contains(&issn) {
            review.issns.push(issn);
        }
    }

    if let Ok(Some((rec, _))) = store.lookup_merged(&review.issns, review.journal_name.as_deref()) {
        review.quartile = rec.quartile.or(review.quartile);
        review.sjr = rec.sjr.or(review.sjr);
        review.h_index = rec.h_index.or(review.h_index);
        review.sjr_year = rec.sjr_year.or(review.sjr_year);
        review.sinta = rec.sinta.or(review.sinta);
        review.sinta_year = rec.sinta_year.or(review.sinta_year);
        if review.journal_name.is_none() {
            review.journal_name = Some(rec.title);
        }
        if review.publisher.is_none() {
            review.publisher = rec.publisher;
        }
        if review.country.is_none() {
            review.country = rec.country;
        }
        if review.categories.is_none() {
            review.categories = rec.categories;
        }
    }

    review.match_source = if via_doi {
        MatchSource::OnlineDoi
    } else {
        MatchSource::OnlineTitle
    };
    review.from_cache = false;
    review.needs_online_lookup = false;

    if let Ok(fp) = pdf_platform::fingerprint(&review.path) {
        let _ = store.put_cached_review(&review.path, fp.bytes, fp.modified_ns, review);
    }
    true
}

/// Scan a batch of PDFs offline with cancellation and progress callbacks.
pub fn scan_batch_offline<E: TextExtractor>(
    paths: &[PathBuf],
    extractor: &E,
    store: &JournalStore,
    cancel: &AtomicBool,
    mut on_item: impl FnMut(usize, usize, PaperReview),
) {
    let total = paths.len();
    for (idx, path) in paths.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let review = scan_single_pdf_offline(path, extractor, store);
        on_item(idx + 1, total, review);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_and_deduplicates_pdfs_in_folders() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let sub = dir.path().join("sub");
        fs::create_dir_all(&sub)?;
        let p1 = dir.path().join("alpha.pdf");
        let p2 = dir.path().join("notes.txt");
        let p3 = sub.join("beta.PDF");
        fs::write(&p1, b"%PDF")?;
        fs::write(&p2, b"txt")?;
        fs::write(&p3, b"%PDF")?;

        let (flat, trunc) = discover_pdfs(&[dir.path().to_path_buf(), p1.clone()], false);
        assert!(!trunc);
        assert_eq!(flat.len(), 1);

        let (deep, trunc) = discover_pdfs(&[dir.path().to_path_buf()], true);
        assert!(!trunc);
        assert_eq!(deep.len(), 2);
        Ok(())
    }
}
