//! Local SQLite catalog for SCImago (Q1-Q4), SINTA (S1-S6), and per-PDF fingerprint cache.
use crate::{
    importers::parse_scimago_csv,
    model::{DatabaseStats, JournalRecord, PaperReview, Quartile, SintaTier, normalize_title},
};
use flate2::read::GzDecoder;
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    io::Read as _,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const DB_FILENAME: &str = "journal-quality.sqlite";
pub const BUNDLED_SCIMAGO_YEAR: u16 = 2025;
const BUNDLED_SCIMAGO_CSV_GZ: &[u8] = include_bytes!("../data/scimagojr-2025.csv.gz");

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("Kesalahan database jurnal lokal: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("Kesalahan I/O penyimpanan jurnal: {0}")]
    Io(#[from] std::io::Error),
    #[error("Kesalahan format cache jurnal: {0}")]
    Json(#[from] serde_json::Error),
}

pub struct JournalStore {
    conn: Connection,
    path: PathBuf,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn canonical_path_key(path: &Path) -> String {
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

impl JournalStore {
    pub fn open(state_dir: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(state_dir)?;
        let path = state_dir.join(DB_FILENAME);
        let conn = Connection::open(&path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS scimago_journals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                norm_title TEXT NOT NULL,
                quartile TEXT,
                sjr REAL,
                h_index INTEGER,
                sjr_year INTEGER,
                publisher TEXT,
                country TEXT,
                categories TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_scimago_norm_title ON scimago_journals(norm_title);

            CREATE TABLE IF NOT EXISTS scimago_issns (
                issn TEXT NOT NULL,
                journal_id INTEGER NOT NULL,
                PRIMARY KEY (issn, journal_id)
            );
            CREATE INDEX IF NOT EXISTS idx_scimago_issn ON scimago_issns(issn);

            CREATE TABLE IF NOT EXISTS sinta_journals (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                norm_title TEXT NOT NULL,
                sinta TEXT NOT NULL,
                sinta_year INTEGER,
                publisher TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_sinta_norm_title ON sinta_journals(norm_title);

            CREATE TABLE IF NOT EXISTS sinta_issns (
                issn TEXT NOT NULL,
                journal_id INTEGER NOT NULL,
                PRIMARY KEY (issn, journal_id)
            );
            CREATE INDEX IF NOT EXISTS idx_sinta_issn ON sinta_issns(issn);

            CREATE TABLE IF NOT EXISTS paper_cache (
                path_key TEXT PRIMARY KEY,
                bytes INTEGER NOT NULL,
                mtime_ns TEXT NOT NULL,
                review_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )?;
        Ok(Self { conn, path })
    }

    pub fn db_path(&self) -> &Path {
        &self.path
    }

    pub fn replace_scimago(
        &mut self,
        records: &[JournalRecord],
        year: Option<u16>,
    ) -> Result<usize, StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM scimago_issns", [])?;
        tx.execute("DELETE FROM scimago_journals", [])?;
        {
            let mut insert_journal = tx.prepare(
                "INSERT INTO scimago_journals
                 (title, norm_title, quartile, sjr, h_index, sjr_year, publisher, country, categories)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            let mut insert_issn = tx.prepare(
                "INSERT OR IGNORE INTO scimago_issns (issn, journal_id) VALUES (?1, ?2)",
            )?;
            for rec in records {
                let norm = normalize_title(&rec.title);
                if norm.is_empty() {
                    continue;
                }
                insert_journal.execute(params![
                    rec.title,
                    norm,
                    rec.quartile.map(Quartile::label),
                    rec.sjr.map(f64::from),
                    rec.h_index.map(i64::from),
                    rec.sjr_year.or(year).map(i64::from),
                    rec.publisher,
                    rec.country,
                    rec.categories,
                ])?;
                let id = tx.last_insert_rowid();
                for issn in &rec.issns {
                    insert_issn.execute(params![issn, id])?;
                }
            }
        }
        if let Some(y) = year {
            tx.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('scimago_year', ?1)",
                params![y.to_string()],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('scimago_updated', ?1)",
            params![now_secs().to_string()],
        )?;
        // Invalidate paper cache so previously unmatched papers get re-evaluated against new catalog.
        tx.execute("DELETE FROM paper_cache", [])?;
        tx.commit()?;
        Ok(records.len())
    }

    pub fn replace_sinta(
        &mut self,
        records: &[JournalRecord],
        year: Option<u16>,
    ) -> Result<usize, StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM sinta_issns", [])?;
        tx.execute("DELETE FROM sinta_journals", [])?;
        {
            let mut insert_journal = tx.prepare(
                "INSERT INTO sinta_journals (title, norm_title, sinta, sinta_year, publisher)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            let mut insert_issn =
                tx.prepare("INSERT OR IGNORE INTO sinta_issns (issn, journal_id) VALUES (?1, ?2)")?;
            for rec in records {
                let Some(sinta) = rec.sinta else {
                    continue;
                };
                let norm = normalize_title(&rec.title);
                if norm.is_empty() {
                    continue;
                }
                insert_journal.execute(params![
                    rec.title,
                    norm,
                    sinta.short_label(),
                    rec.sinta_year.or(year).map(i64::from),
                    rec.publisher,
                ])?;
                let id = tx.last_insert_rowid();
                for issn in &rec.issns {
                    insert_issn.execute(params![issn, id])?;
                }
            }
        }
        if let Some(y) = year {
            tx.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('sinta_year', ?1)",
                params![y.to_string()],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('sinta_updated', ?1)",
            params![now_secs().to_string()],
        )?;
        tx.execute("DELETE FROM paper_cache", [])?;
        tx.commit()?;
        Ok(records.len())
    }

    pub fn stats(&self) -> Result<DatabaseStats, StoreError> {
        let scimago_count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM scimago_journals", [], |r| r.get(0))?;
        let sinta_count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM sinta_journals", [], |r| r.get(0))?;
        let cached_papers: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM paper_cache", [], |r| r.get(0))?;
        let scimago_year = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'scimago_year'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|v| v.parse::<u16>().ok());
        let sinta_year = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'sinta_year'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .and_then(|v| v.parse::<u16>().ok());
        Ok(DatabaseStats {
            scimago_count: usize::try_from(scimago_count.max(0)).unwrap_or(0),
            scimago_year,
            sinta_count: usize::try_from(sinta_count.max(0)).unwrap_or(0),
            sinta_year,
            cached_papers: usize::try_from(cached_papers.max(0)).unwrap_or(0),
        })
    }

    fn lookup_scimago_by_issn(&self, issn: &str) -> Result<Option<JournalRecord>, StoreError> {
        self.conn
            .query_row(
                "SELECT j.title, j.quartile, j.sjr, j.h_index, j.sjr_year, j.publisher, j.country, j.categories
                 FROM scimago_issns i
                 JOIN scimago_journals j ON j.id = i.journal_id
                 WHERE i.issn = ?1
                 LIMIT 1",
                params![issn],
                |row| {
                    let q: Option<String> = row.get(1)?;
                    let sjr: Option<f64> = row.get(2)?;
                    let h: Option<i64> = row.get(3)?;
                    let y: Option<i64> = row.get(4)?;
                    Ok(JournalRecord {
                        title: row.get(0)?,
                        issns: vec![issn.to_owned()],
                        quartile: q.as_deref().and_then(Quartile::parse),
                        sjr: sjr.map(|v| v as f32),
                        h_index: h.and_then(|v| u32::try_from(v).ok()),
                        sjr_year: y.and_then(|v| u16::try_from(v).ok()),
                        sinta: None,
                        sinta_year: None,
                        publisher: row.get(5)?,
                        country: row.get(6)?,
                        categories: row.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(StoreError::from)
    }

    fn lookup_scimago_by_title(&self, title: &str) -> Result<Option<JournalRecord>, StoreError> {
        let norm = normalize_title(title);
        if norm.len() < 4 {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT title, quartile, sjr, h_index, sjr_year, publisher, country, categories
                 FROM scimago_journals
                 WHERE norm_title = ?1
                 LIMIT 1",
                params![norm],
                |row| {
                    let q: Option<String> = row.get(1)?;
                    let sjr: Option<f64> = row.get(2)?;
                    let h: Option<i64> = row.get(3)?;
                    let y: Option<i64> = row.get(4)?;
                    Ok(JournalRecord {
                        title: row.get(0)?,
                        issns: vec![],
                        quartile: q.as_deref().and_then(Quartile::parse),
                        sjr: sjr.map(|v| v as f32),
                        h_index: h.and_then(|v| u32::try_from(v).ok()),
                        sjr_year: y.and_then(|v| u16::try_from(v).ok()),
                        sinta: None,
                        sinta_year: None,
                        publisher: row.get(5)?,
                        country: row.get(6)?,
                        categories: row.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(StoreError::from)
    }

    fn lookup_sinta_by_issn(&self, issn: &str) -> Result<Option<JournalRecord>, StoreError> {
        self.conn
            .query_row(
                "SELECT j.title, j.sinta, j.sinta_year, j.publisher
                 FROM sinta_issns i
                 JOIN sinta_journals j ON j.id = i.journal_id
                 WHERE i.issn = ?1
                 LIMIT 1",
                params![issn],
                |row| {
                    let s: String = row.get(1)?;
                    let y: Option<i64> = row.get(2)?;
                    Ok(JournalRecord {
                        title: row.get(0)?,
                        issns: vec![issn.to_owned()],
                        quartile: None,
                        sjr: None,
                        h_index: None,
                        sjr_year: None,
                        sinta: SintaTier::parse(&s),
                        sinta_year: y.and_then(|v| u16::try_from(v).ok()),
                        publisher: row.get(3)?,
                        country: Some("Indonesia".to_owned()),
                        categories: None,
                    })
                },
            )
            .optional()
            .map_err(StoreError::from)
    }

    fn lookup_sinta_by_title(&self, title: &str) -> Result<Option<JournalRecord>, StoreError> {
        let norm = normalize_title(title);
        if norm.len() < 4 {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT title, sinta, sinta_year, publisher
                 FROM sinta_journals
                 WHERE norm_title = ?1
                 LIMIT 1",
                params![norm],
                |row| {
                    let s: String = row.get(1)?;
                    let y: Option<i64> = row.get(2)?;
                    Ok(JournalRecord {
                        title: row.get(0)?,
                        issns: vec![],
                        quartile: None,
                        sjr: None,
                        h_index: None,
                        sjr_year: None,
                        sinta: SintaTier::parse(&s),
                        sinta_year: y.and_then(|v| u16::try_from(v).ok()),
                        publisher: row.get(3)?,
                        country: Some("Indonesia".to_owned()),
                        categories: None,
                    })
                },
            )
            .optional()
            .map_err(StoreError::from)
    }

    /// Look up both SCImago and SINTA records by ISSNs first, then exact normalized title,
    /// merging both rankings when a journal appears in both indexes (e.g. Scopus Q2 + SINTA 1).
    pub fn lookup_merged(
        &self,
        issns: &[String],
        journal_title: Option<&str>,
    ) -> Result<Option<(JournalRecord, bool)>, StoreError> {
        let mut scimago: Option<JournalRecord> = None;
        let mut sinta: Option<JournalRecord> = None;
        let mut matched_by_issn = false;

        for issn in issns {
            if scimago.is_none()
                && let Some(hit) = self.lookup_scimago_by_issn(issn)?
            {
                scimago = Some(hit);
                matched_by_issn = true;
            }
            if sinta.is_none()
                && let Some(hit) = self.lookup_sinta_by_issn(issn)?
            {
                sinta = Some(hit);
                matched_by_issn = true;
            }
        }

        if let Some(title) = journal_title {
            if scimago.is_none() {
                scimago = self.lookup_scimago_by_title(title)?;
            }
            if sinta.is_none() {
                sinta = self.lookup_sinta_by_title(title)?;
            }
        }

        let merged = match (scimago, sinta) {
            (Some(mut sc), Some(si)) => {
                sc.sinta = si.sinta;
                sc.sinta_year = si.sinta_year;
                if sc.publisher.is_none() {
                    sc.publisher = si.publisher;
                }
                Some(sc)
            }
            (Some(sc), None) => Some(sc),
            (None, Some(si)) => Some(si),
            (None, None) => None,
        };
        Ok(merged.map(|rec| (rec, matched_by_issn)))
    }

    pub fn get_cached_review(
        &self,
        path: &Path,
        bytes: u64,
        mtime_ns: u128,
    ) -> Result<Option<PaperReview>, StoreError> {
        let key = canonical_path_key(path);
        let row: Option<(i64, String, String)> = self
            .conn
            .query_row(
                "SELECT bytes, mtime_ns, review_json FROM paper_cache WHERE path_key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((cached_bytes, cached_mtime, json)) = row else {
            return Ok(None);
        };
        if cached_bytes != bytes as i64 || cached_mtime != mtime_ns.to_string() {
            return Ok(None);
        }
        let mut review: PaperReview = serde_json::from_str(&json)?;
        review.path = path.to_path_buf();
        review.from_cache = true;
        Ok(Some(review))
    }

    pub fn put_cached_review(
        &self,
        path: &Path,
        bytes: u64,
        mtime_ns: u128,
        review: &PaperReview,
    ) -> Result<(), StoreError> {
        let key = canonical_path_key(path);
        let json = serde_json::to_string(review)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO paper_cache (path_key, bytes, mtime_ns, review_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![key, bytes as i64, mtime_ns.to_string(), json, now_secs()],
        )?;
        Ok(())
    }

    pub fn clear_paper_cache(&self) -> Result<(), StoreError> {
        self.conn.execute("DELETE FROM paper_cache", [])?;
        Ok(())
    }

    /// Populate the local SCImagoJR table from the bundled compressed 2025 catalog
    /// if the table is currently empty. Zero network calls, instant offline readiness.
    pub fn seed_bundled_scimago_if_empty(&mut self) -> Result<Option<usize>, StoreError> {
        if self.stats()?.scimago_count > 0 {
            return Ok(None);
        }
        let count = self.restore_bundled_scimago()?;
        Ok(Some(count))
    }

    /// Replace the local SCImagoJR table with the bundled compressed 2025 catalog.
    pub fn restore_bundled_scimago(&mut self) -> Result<usize, StoreError> {
        let mut decoder = GzDecoder::new(BUNDLED_SCIMAGO_CSV_GZ);
        let mut csv = String::new();
        decoder.read_to_string(&mut csv)?;
        let records = parse_scimago_csv(&csv, Some(BUNDLED_SCIMAGO_YEAR))
            .map_err(|e| StoreError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
        self.replace_scimago(&records, Some(BUNDLED_SCIMAGO_YEAR))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importers::{parse_scimago_csv, parse_sinta_csv};

    #[test]
    fn merges_scimago_and_sinta_for_same_issn_and_caches_by_fingerprint()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let mut store = JournalStore::open(dir.path())?;
        let scimago = parse_scimago_csv(
            "Title;Issn;SJR;SJR Best Quartile;H index;Country;Publisher;Categories\n\
TELKOMNIKA;\"16936930, 23029293\";0,398;Q2;42;Indonesia;Universitas Ahmad Dahlan;Electrical Engineering (Q2)\n",
            Some(2024),
        )?;
        let sinta = parse_sinta_csv(
            "Nama Jurnal,P-ISSN,E-ISSN,Peringkat,Penerbit,Tahun\n\
TELKOMNIKA,1693-6930,2302-9293,SINTA 1,UAD,2024\n",
            Some(2024),
        )?;
        store.replace_scimago(&scimago, Some(2024))?;
        store.replace_sinta(&sinta, Some(2024))?;

        let stats = store.stats()?;
        assert_eq!(stats.scimago_count, 1);
        assert_eq!(stats.sinta_count, 1);
        assert_eq!(stats.scimago_year, Some(2024));

        let hit = store.lookup_merged(&["16936930".into()], None)?;
        assert!(hit.is_some());
        if let Some((rec, by_issn)) = hit {
            assert!(by_issn);
            assert_eq!(rec.quartile, Some(Quartile::Q2));
            assert_eq!(rec.sinta, Some(SintaTier::S1));
            assert_eq!(rec.h_index, Some(42));
        }

        let pdf = dir.path().join("sample.pdf");
        std::fs::write(&pdf, b"stub")?;
        let sample_review = PaperReview {
            path: pdf.clone(),
            file_name: "sample.pdf".into(),
            title: "Paper Uji".into(),
            journal_name: Some("TELKOMNIKA".into()),
            doi: None,
            issns: vec!["16936930".into()],
            year: Some(2024),
            citations: Some(15),
            quartile: Some(Quartile::Q2),
            sjr: Some(0.398),
            h_index: Some(42),
            sjr_year: Some(2024),
            sinta: Some(SintaTier::S1),
            sinta_year: Some(2024),
            publisher: Some("Universitas Ahmad Dahlan".into()),
            country: Some("Indonesia".into()),
            categories: None,
            match_source: crate::model::MatchSource::OfflineIssn,
            from_cache: false,
            needs_online_lookup: false,
        };
        store.put_cached_review(&pdf, 100, 999, &sample_review)?;
        let loaded = store.get_cached_review(&pdf, 100, 999)?;
        assert!(
            loaded
                .as_ref()
                .is_some_and(|r| r.from_cache && r.quartile == Some(Quartile::Q2))
        );
        // Changed fingerprint must miss cache.
        assert!(store.get_cached_review(&pdf, 101, 999)?.is_none());
        Ok(())
    }

    #[test]
    fn seeds_bundled_scimago_2025_catalog_and_finds_real_journals()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let mut store = JournalStore::open(dir.path())?;
        let seeded = store.seed_bundled_scimago_if_empty()?;
        assert!(seeded.is_some_and(|n| n > 30_000));
        // Second call must be a no-op since catalog is already populated.
        assert_eq!(store.seed_bundled_scimago_if_empty()?, None);

        let stats = store.stats()?;
        assert!(stats.scimago_count > 30_000);
        assert_eq!(stats.scimago_year, Some(BUNDLED_SCIMAGO_YEAR));

        let nature = store.lookup_merged(&["00280836".into()], None)?;
        assert!(nature.is_some_and(|(rec, by_issn)| by_issn && rec.quartile == Some(Quartile::Q1)));
        Ok(())
    }
}
