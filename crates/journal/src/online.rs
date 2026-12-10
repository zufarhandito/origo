//! Opt-in public academic metadata lookup (OpenAlex / Crossref) and SCImago CSV download.
//! Never uploads PDF file bytes; only queries allowlisted HTTPS metadata endpoints on explicit action.
use crate::{extract::normalize_and_validate_issn, model::percent_encode_query};
use std::io::Read as _;
use std::time::Duration;

const USER_AGENT: &str = "OrigoPDF/0.1 (mailto:origo-desktop@users.noreply.github.com)";
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CSV_BYTES: u64 = 48 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
const CSV_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OnlineMetadata {
    pub title: Option<String>,
    pub journal_name: Option<String>,
    pub doi: Option<String>,
    pub issns: Vec<String>,
    pub year: Option<u16>,
    pub citations: Option<u32>,
    pub publisher: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum OnlineError {
    #[error("Permintaan jaringan gagal: {0}")]
    Http(String),
    #[error("Respons server melebihi batas ukuran aman.")]
    TooLarge,
    #[error("Format respons JSON tidak valid.")]
    InvalidJson,
}

fn build_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

fn fetch_limited_string(
    url: &str,
    timeout: Duration,
    max_bytes: u64,
) -> Result<String, OnlineError> {
    if !(url.starts_with("https://api.openalex.org/")
        || url.starts_with("https://api.crossref.org/")
        || url.starts_with("https://www.scimagojr.com/"))
    {
        return Err(OnlineError::Http("Host tidak diizinkan.".into()));
    }
    let agent = build_agent(timeout);
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| OnlineError::Http(e.to_string()))?;
    let mut reader = response.body_mut().as_reader().take(max_bytes + 1);
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|e| OnlineError::Http(e.to_string()))?;
    if bytes.len() as u64 > max_bytes {
        return Err(OnlineError::TooLarge);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn parse_openalex_work(value: &serde_json::Value) -> OnlineMetadata {
    let mut meta = OnlineMetadata {
        title: value
            .get("display_name")
            .or_else(|| value.get("title"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        year: value
            .get("publication_year")
            .and_then(|v| v.as_u64())
            .and_then(|y| u16::try_from(y).ok()),
        citations: value
            .get("cited_by_count")
            .and_then(|v| v.as_u64())
            .and_then(|c| u32::try_from(c).ok()),
        doi: value
            .get("doi")
            .and_then(|v| v.as_str())
            .map(|s| {
                s.trim()
                    .trim_start_matches("https://doi.org/")
                    .trim_start_matches("http://doi.org/")
                    .to_ascii_lowercase()
            })
            .filter(|s| !s.is_empty()),
        ..Default::default()
    };

    if let Some(source) = value.get("primary_location").and_then(|l| l.get("source")) {
        meta.journal_name = source
            .get("display_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        meta.publisher = source
            .get("host_organization_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        if let Some(issn_l) = source.get("issn_l").and_then(|v| v.as_str())
            && let Some(valid) = normalize_and_validate_issn(issn_l)
        {
            meta.issns.push(valid);
        }
        if let Some(arr) = source.get("issn").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(raw) = item.as_str()
                    && let Some(valid) = normalize_and_validate_issn(raw)
                    && !meta.issns.contains(&valid)
                {
                    meta.issns.push(valid);
                }
            }
        }
    }
    meta
}

fn parse_crossref_work(value: &serde_json::Value) -> OnlineMetadata {
    let Some(msg) = value.get("message") else {
        return OnlineMetadata::default();
    };
    let mut meta = OnlineMetadata {
        title: msg
            .get("title")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        journal_name: msg
            .get("container-title")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        publisher: msg
            .get("publisher")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        doi: msg
            .get("DOI")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty()),
        citations: msg
            .get("is-referenced-by-count")
            .and_then(|v| v.as_u64())
            .and_then(|c| u32::try_from(c).ok()),
        year: msg
            .get("published-print")
            .or_else(|| msg.get("published-online"))
            .or_else(|| msg.get("issued"))
            .and_then(|d| d.get("date-parts"))
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_u64())
            .and_then(|y| u16::try_from(y).ok()),
        issns: Vec::new(),
    };
    if let Some(arr) = msg.get("ISSN").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(raw) = item.as_str()
                && let Some(valid) = normalize_and_validate_issn(raw)
                && !meta.issns.contains(&valid)
            {
                meta.issns.push(valid);
            }
        }
    }
    meta
}

/// Look up a paper by DOI using OpenAlex first, falling back to Crossref.
pub fn lookup_by_doi(doi: &str) -> Result<Option<OnlineMetadata>, OnlineError> {
    let encoded = percent_encode_query(doi.trim());
    let openalex_url = format!("https://api.openalex.org/works/https://doi.org/{encoded}");
    if let Ok(body) = fetch_limited_string(&openalex_url, REQUEST_TIMEOUT, MAX_JSON_BYTES)
        && let Ok(json) = serde_json::from_str::<serde_json::Value>(&body)
    {
        let meta = parse_openalex_work(&json);
        if meta.journal_name.is_some() || !meta.issns.is_empty() {
            return Ok(Some(meta));
        }
    }

    let crossref_url = format!("https://api.crossref.org/works/{encoded}");
    let body = fetch_limited_string(&crossref_url, REQUEST_TIMEOUT, MAX_JSON_BYTES)?;
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|_| OnlineError::InvalidJson)?;
    let meta = parse_crossref_work(&json);
    if meta.journal_name.is_some() || !meta.issns.is_empty() || meta.title.is_some() {
        Ok(Some(meta))
    } else {
        Ok(None)
    }
}

/// Look up a paper by title on OpenAlex (only accepted when normalized title overlaps strongly).
pub fn lookup_by_title(title: &str) -> Result<Option<OnlineMetadata>, OnlineError> {
    let trimmed = title.trim();
    if trimmed.len() < 12 {
        return Ok(None);
    }
    let query: String = trimmed.chars().take(180).collect();
    let url = format!(
        "https://api.openalex.org/works?search={}&per-page=1",
        percent_encode_query(&query)
    );
    let body = fetch_limited_string(&url, REQUEST_TIMEOUT, MAX_JSON_BYTES)?;
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|_| OnlineError::InvalidJson)?;
    let Some(first) = json
        .get("results")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
    else {
        return Ok(None);
    };
    let meta = parse_openalex_work(first);
    let Some(found_title) = meta.title.as_deref() else {
        return Ok(None);
    };
    if titles_match_closely(trimmed, found_title) {
        Ok(Some(meta))
    } else {
        Ok(None)
    }
}

fn titles_match_closely(a: &str, b: &str) -> bool {
    let na = crate::model::normalize_title(a);
    let nb = crate::model::normalize_title(b);
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    let words_a: Vec<&str> = na.split_whitespace().filter(|w| w.len() >= 3).collect();
    let words_b: Vec<&str> = nb.split_whitespace().filter(|w| w.len() >= 3).collect();
    if words_a.len() < 3 || words_b.is_empty() {
        return false;
    }
    let overlap = words_a.iter().filter(|w| words_b.contains(w)).count();
    overlap * 100 >= words_a.len() * 75 && overlap * 100 >= words_b.len() * 65
}

/// Download the latest official SCImagoJR journal ranking CSV directly from scimagojr.com.
pub fn download_scimago_csv() -> Result<String, OnlineError> {
    fetch_limited_string(
        "https://www.scimagojr.com/journalrank.php?out=xls",
        CSV_TIMEOUT,
        MAX_CSV_BYTES,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openalex_and_crossref_payloads_and_title_similarity() {
        let oa: serde_json::Value = serde_json::json!({
            "display_name": "Deep Graph Attention Networks",
            "publication_year": 2024,
            "cited_by_count": 42,
            "doi": "https://doi.org/10.1038/s41586-024-00001-1",
            "primary_location": {
                "source": {
                    "display_name": "Nature",
                    "issn_l": "0028-0836",
                    "issn": ["0028-0836", "1476-4687"],
                    "host_organization_name": "Nature Portfolio"
                }
            }
        });
        let meta = parse_openalex_work(&oa);
        assert_eq!(meta.title.as_deref(), Some("Deep Graph Attention Networks"));
        assert_eq!(meta.journal_name.as_deref(), Some("Nature"));
        assert_eq!(meta.issns, vec!["00280836", "14764687"]);
        assert_eq!(meta.year, Some(2024));
        assert_eq!(meta.citations, Some(42));

        let cr: serde_json::Value = serde_json::json!({
            "message": {
                "title": ["Sample Crossref Article"],
                "container-title": ["IEEE Access"],
                "publisher": "IEEE",
                "DOI": "10.1109/ACCESS.2024.12345",
                "ISSN": ["2169-3536"],
                "is-referenced-by-count": 7,
                "published-online": { "date-parts": [[2024, 5, 1]] }
            }
        });
        let crm = parse_crossref_work(&cr);
        assert_eq!(crm.journal_name.as_deref(), Some("IEEE Access"));
        assert_eq!(crm.issns, vec!["21693536"]);
        assert_eq!(crm.citations, Some(7));

        assert!(titles_match_closely(
            "Graph Neural Networks for Indonesian Document Classification",
            "Graph Neural Networks for Indonesian Document Classification"
        ));
        assert!(!titles_match_closely(
            "Graph Neural Networks for Indonesian Document Classification",
            "Completely Unrelated Chemistry Study on Polymer Synthesis"
        ));
    }
}
