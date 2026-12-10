//! SCImagoJR & SINTA CSV importers, CSV/Markdown report exporters, and safe filtered copy.
use crate::{
    extract::normalize_and_validate_issn,
    model::{JournalRecord, PaperReview, Quartile, SintaTier, format_issn_hyphen},
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("Berkas CSV kosong atau tidak memiliki header.")]
    Empty,
    #[error("Kolom wajib tidak ditemukan pada berkas CSV ({0}).")]
    MissingColumns(&'static str),
    #[error("Gagal membaca berkas: {0}")]
    Io(#[from] std::io::Error),
}

/// Parse one RFC-4180 style CSV line with configurable delimiter (`;` or `,`).
fn parse_csv_row(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    let _ = chars.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                current.push(ch);
            }
        } else if ch == '"' && current.is_empty() {
            in_quotes = true;
        } else if ch == delimiter {
            fields.push(current.trim().to_owned());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    fields.push(current.trim().to_owned());
    fields
}

fn detect_delimiter(header_line: &str) -> char {
    let semi = header_line.matches(';').count();
    let comma = header_line.matches(',').count();
    let tab = header_line.matches('\t').count();
    if semi >= comma && semi >= tab && semi > 0 {
        ';'
    } else if tab > comma && tab > 0 {
        '\t'
    } else {
        ','
    }
}

fn parse_sjr_float(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "-" {
        return None;
    }
    // Official SCImagoJR CSV uses European comma decimals (e.g., "2,451").
    let normalized = if trimmed.contains(',') && !trimmed.contains('.') {
        trimmed.replace(',', ".")
    } else {
        trimmed.replace(',', "")
    };
    normalized.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn parse_issns_cell(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', ';', '/', '|', ' ']) {
        if let Some(valid) = normalize_and_validate_issn(part)
            && !out.contains(&valid)
        {
            out.push(valid);
        }
    }
    out
}

pub fn infer_year_from_filename(path: &Path) -> Option<u16> {
    let name = path.file_name()?.to_str()?;
    for token in name.split(|c: char| !c.is_ascii_digit()) {
        if token.len() == 4
            && let Ok(y) = token.parse::<u16>()
            && (2015..=2035).contains(&y)
        {
            return Some(y);
        }
    }
    None
}

fn header_map(headers: &[String]) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (idx, h) in headers.iter().enumerate() {
        let key = h.trim().trim_start_matches('\u{FEFF}').to_ascii_lowercase();
        map.insert(key, idx);
    }
    map
}

fn find_col(map: &HashMap<String, usize>, aliases: &[&str]) -> Option<usize> {
    for &alias in aliases {
        if let Some(&idx) = map.get(alias) {
            return Some(idx);
        }
    }
    None
}

/// Parse an official SCImagoJR CSV (`;` or `,` delimited) into normalized `JournalRecord`s.
pub fn parse_scimago_csv(
    content: &str,
    default_year: Option<u16>,
) -> Result<Vec<JournalRecord>, ImportError> {
    let content = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut lines = content.lines().filter(|l| !l.trim().is_empty());
    let header_line = lines.next().ok_or(ImportError::Empty)?;
    let delimiter = detect_delimiter(header_line);
    let headers = parse_csv_row(header_line, delimiter);
    let cols = header_map(&headers);

    let title_col = find_col(&cols, &["title", "journal", "journal title"])
        .ok_or(ImportError::MissingColumns("Title"))?;
    let quartile_col = find_col(
        &cols,
        &["sjr best quartile", "best quartile", "quartile", "q"],
    )
    .ok_or(ImportError::MissingColumns("SJR Best Quartile"))?;
    let issn_col = find_col(&cols, &["issn", "issns"]);
    let sjr_col = find_col(&cols, &["sjr"]);
    let h_col = find_col(&cols, &["h index", "h-index", "h_index"]);
    let country_col = find_col(&cols, &["country"]);
    let publisher_col = find_col(&cols, &["publisher"]);
    let categories_col = find_col(&cols, &["categories", "areas"]);

    let mut records = Vec::new();
    for line in lines {
        let row = parse_csv_row(line, delimiter);
        let Some(title) = row
            .get(title_col)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let quartile = row.get(quartile_col).and_then(|s| Quartile::parse(s));
        let sjr = sjr_col
            .and_then(|c| row.get(c))
            .and_then(|s| parse_sjr_float(s));
        let h_index = h_col
            .and_then(|c| row.get(c))
            .and_then(|s| s.trim().parse::<u32>().ok());
        let issns = issn_col
            .and_then(|c| row.get(c))
            .map(|s| parse_issns_cell(s))
            .unwrap_or_default();
        if quartile.is_none() && sjr.is_none() && issns.is_empty() {
            continue;
        }
        let non_empty = |opt: Option<usize>| -> Option<String> {
            opt.and_then(|c| row.get(c))
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && s != "-")
        };
        records.push(JournalRecord {
            title: title.to_owned(),
            issns,
            quartile,
            sjr,
            h_index,
            sjr_year: default_year,
            sinta: None,
            sinta_year: None,
            publisher: non_empty(publisher_col),
            country: non_empty(country_col),
            categories: non_empty(categories_col),
        });
    }
    Ok(records)
}

/// Parse an Indonesian SINTA journal list CSV (`S1`–`S6` / `SINTA 1`–`SINTA 6`).
pub fn parse_sinta_csv(
    content: &str,
    default_year: Option<u16>,
) -> Result<Vec<JournalRecord>, ImportError> {
    let content = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut lines = content.lines().filter(|l| !l.trim().is_empty());
    let header_line = lines.next().ok_or(ImportError::Empty)?;
    let delimiter = detect_delimiter(header_line);
    let headers = parse_csv_row(header_line, delimiter);
    let cols = header_map(&headers);

    let title_col = find_col(
        &cols,
        &[
            "title",
            "nama",
            "nama jurnal",
            "journal",
            "journal name",
            "journal_name",
            "name",
        ],
    )
    .ok_or(ImportError::MissingColumns("Nama Jurnal / Title"))?;
    let sinta_col = find_col(
        &cols,
        &[
            "sinta",
            "peringkat",
            "akreditasi",
            "rank",
            "tier",
            "sinta_rank",
            "accreditation",
        ],
    )
    .ok_or(ImportError::MissingColumns("SINTA / Peringkat"))?;
    let pissn_col = find_col(&cols, &["p-issn", "p_issn", "pissn", "issn", "print issn"]);
    let eissn_col = find_col(&cols, &["e-issn", "e_issn", "eissn", "online issn"]);
    let publisher_col = find_col(
        &cols,
        &[
            "publisher",
            "penerbit",
            "institusi",
            "afiliasi",
            "affiliation",
            "institution",
        ],
    );
    let year_col = find_col(&cols, &["year", "tahun"]);

    let mut records = Vec::new();
    for line in lines {
        let row = parse_csv_row(line, delimiter);
        let Some(title) = row
            .get(title_col)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(sinta) = row.get(sinta_col).and_then(|s| SintaTier::parse(s)) else {
            continue;
        };
        let mut issns = Vec::new();
        for col in [pissn_col, eissn_col].into_iter().flatten() {
            if let Some(cell) = row.get(col) {
                for valid in parse_issns_cell(cell) {
                    if !issns.contains(&valid) {
                        issns.push(valid);
                    }
                }
            }
        }
        let year = year_col
            .and_then(|c| row.get(c))
            .and_then(|s| s.trim().parse::<u16>().ok())
            .or(default_year);
        let publisher = publisher_col
            .and_then(|c| row.get(c))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && s != "-");
        records.push(JournalRecord {
            title: title.to_owned(),
            issns,
            quartile: None,
            sjr: None,
            h_index: None,
            sjr_year: None,
            sinta: Some(sinta),
            sinta_year: year,
            publisher,
            country: Some("Indonesia".to_owned()),
            categories: None,
        });
    }
    Ok(records)
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

/// Export reviewed papers to UTF-8 CSV (with BOM so Microsoft Excel displays Indonesian characters cleanly).
pub fn export_reviews_csv(reviews: &[PaperReview]) -> String {
    let mut out = String::from(
        "\u{FEFF}Nama File,Judul,Jurnal,Quartile,Tahun SJR,SJR,H-Index,SINTA,Tahun Terbit,Sitasi,DOI,ISSN,Sumber Deteksi\r\n",
    );
    for r in reviews {
        let issn_str = r
            .issns
            .iter()
            .map(|i| format_issn_hyphen(i))
            .collect::<Vec<_>>()
            .join("; ");
        let row = [
            csv_escape(&r.file_name),
            csv_escape(&r.title),
            csv_escape(r.journal_name.as_deref().unwrap_or("")),
            csv_escape(r.quartile.map(Quartile::label).unwrap_or("")),
            r.sjr_year.map(|y| y.to_string()).unwrap_or_default(),
            r.sjr.map(|v| format!("{v:.3}")).unwrap_or_default(),
            r.h_index.map(|v| v.to_string()).unwrap_or_default(),
            csv_escape(r.sinta.map(SintaTier::label).unwrap_or("")),
            r.year.map(|y| y.to_string()).unwrap_or_default(),
            r.citations.map(|c| c.to_string()).unwrap_or_default(),
            csv_escape(r.doi.as_deref().unwrap_or("")),
            csv_escape(&issn_str),
            csv_escape(r.match_source.label()),
        ];
        out.push_str(&row.join(","));
        out.push_str("\r\n");
    }
    out
}

fn md_escape(raw: &str) -> String {
    raw.replace('|', "\\|").replace(['\r', '\n'], " ")
}

/// Export reviewed papers as a GitHub-Flavored Markdown table ready for thesis/notes.
pub fn export_reviews_markdown(reviews: &[PaperReview]) -> String {
    let mut out = String::from(
        "| No | Peringkat | Tahun | Sitasi | Jurnal | Judul / File | DOI |\n|---:|---|---:|---:|---|---|---|\n",
    );
    for (idx, r) in reviews.iter().enumerate() {
        let mut badges = Vec::new();
        if let Some(q) = r.quartile {
            if let Some(y) = r.sjr_year {
                badges.push(format!("{} ({y})", q.label()));
            } else {
                badges.push(q.label().to_owned());
            }
        }
        if let Some(s) = r.sinta {
            badges.push(s.label().to_owned());
        }
        let badge_str = if badges.is_empty() {
            "-".to_owned()
        } else {
            badges.join(" / ")
        };
        let year = r.year.map_or_else(|| "-".to_owned(), |y| y.to_string());
        let cites = r
            .citations
            .map_or_else(|| "-".to_owned(), |c| c.to_string());
        let journal = r.journal_name.as_deref().unwrap_or("-");
        let doi = r.doi.as_deref().unwrap_or("-");
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} (`{}`) | {} |\n",
            idx + 1,
            md_escape(&badge_str),
            year,
            cites,
            md_escape(journal),
            md_escape(&r.title),
            md_escape(&r.file_name),
            md_escape(doi),
        ));
    }
    out
}

/// Safely copy filtered PDFs into a new destination directory without overwriting existing files
/// and without modifying any source PDF.
pub fn copy_filtered_pdfs_no_overwrite(
    sources: &[PathBuf],
    destination_dir: &Path,
) -> std::io::Result<usize> {
    if destination_dir.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Folder tujuan sudah ada. Pilih nama folder baru agar tidak menimpa berkas.",
        ));
    }
    fs::create_dir_all(destination_dir)?;
    let mut copied = 0usize;
    for src in sources {
        if !src.is_file() {
            continue;
        }
        let base_name = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("dokumen.pdf");
        let stem = Path::new(base_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("dokumen");
        let ext = Path::new(base_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("pdf");
        let mut target = destination_dir.join(base_name);
        let mut suffix = 2usize;
        while target.exists() {
            target = destination_dir.join(format!("{stem}-{suffix}.{ext}"));
            suffix += 1;
        }
        fs::copy(src, &target)?;
        copied += 1;
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_official_scimago_semicolon_csv_with_comma_decimals() -> Result<(), ImportError> {
        let sample = "Rank;Sourceid;Title;Type;Issn;SJR;SJR Best Quartile;H index;Country;Publisher;Categories\n\
1;28773;Nature;journal;\"14764687, 00280836\";18,509;Q1;1391;United Kingdom;Nature Research;Multidisciplinary (Q1)\n\
2;99999;Jurnal Contoh;journal;20493630;0,412;Q3;18;Indonesia;Universitas Contoh;Computer Science (Q3)\n";
        let records = parse_scimago_csv(sample, Some(2024))?;
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].title, "Nature");
        assert_eq!(records[0].quartile, Some(Quartile::Q1));
        assert_eq!(records[0].h_index, Some(1391));
        assert_eq!(records[0].issns, vec!["14764687", "00280836"]);
        assert!(records[0].sjr.is_some_and(|v| (v - 18.509).abs() < 0.001));
        assert_eq!(records[1].quartile, Some(Quartile::Q3));
        assert_eq!(records[1].sjr_year, Some(2024));
        Ok(())
    }

    #[test]
    fn parses_flexible_sinta_csv_headers() -> Result<(), ImportError> {
        let sample = "Nama Jurnal,P-ISSN,E-ISSN,Peringkat,Penerbit,Tahun\n\
Jurnal RESTI,0028-0836,2049-3630,SINTA 2,IAII,2024\n\
Jurnal Ilmiah Komputer,,1476-4687,S1,Universitas X,2025\n";
        let records = parse_sinta_csv(sample, None)?;
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].sinta, Some(SintaTier::S2));
        assert_eq!(records[0].issns, vec!["00280836", "20493630"]);
        assert_eq!(records[1].sinta, Some(SintaTier::S1));
        assert_eq!(records[1].sinta_year, Some(2025));
        Ok(())
    }

    #[test]
    fn copy_filtered_refuses_existing_folder_and_handles_name_collisions() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir_a = tmp.path().join("a");
        let dir_b = tmp.path().join("b");
        fs::create_dir_all(&dir_a)?;
        fs::create_dir_all(&dir_b)?;
        let f1 = dir_a.join("paper.pdf");
        let f2 = dir_b.join("paper.pdf");
        fs::write(&f1, b"pdf1")?;
        fs::write(&f2, b"pdf2")?;

        let out = tmp.path().join("Q1-copy");
        let count = copy_filtered_pdfs_no_overwrite(&[f1.clone(), f2.clone()], &out)?;
        assert_eq!(count, 2);
        assert_eq!(fs::read(out.join("paper.pdf"))?, b"pdf1");
        assert_eq!(fs::read(out.join("paper-2.pdf"))?, b"pdf2");
        // Second call to existing folder must fail (no-overwrite).
        assert!(copy_filtered_pdfs_no_overwrite(&[f1], &out).is_err());
        Ok(())
    }
}
