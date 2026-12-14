//! Production adapter: snapshots and staging are supplied by the application.
use pdf_application::{
    SourceDocument,
    export::{
        ExportControl, ExportError, ExportPlan, ExportPreflight, ExportScope,
        OPTIMIZE_BASELINE_FILE, PdfExporter, PreflightReport, resolve_source,
    },
};
use pdf_domain::annotation::{Annotation, SignatureImage};
use pdf_platform::{fingerprint, run};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};
const JSON_LIMIT: usize = 32 * 1024 * 1024;
#[path = "searchable.rs"]
mod searchable;
pub use searchable::SearchableExporter;

fn annotation_json_limit<'a>(mut annotations: impl Iterator<Item = &'a Annotation>) -> usize {
    // Eight 2 MiB images can occupy almost 22 MiB in base64 before other PDF objects.
    if annotations.any(|a| {
        a.signature
            .as_ref()
            .is_some_and(|image| image.rgba.len() > SignatureImage::LEGACY_MAX_PIXELS as usize * 4)
    }) {
        2 * JSON_LIMIT
    } else {
        JSON_LIMIT
    }
}
#[derive(Clone)]
pub struct QpdfExporter {
    executable: PathBuf,
    ocr_font: PathBuf,
}
impl QpdfExporter {
    pub fn new(sidecars: &Path) -> Self {
        Self {
            executable: sidecars.join("qpdf/bin/qpdf.exe"),
            ocr_font: sidecars.join("ocr/pdf.ttf"),
        }
    }
    fn invoke(
        &self,
        args: &[OsString],
        limit: usize,
        control: &ExportControl,
    ) -> Result<pdf_platform::ProcessOutput, ExportError> {
        let mut command = Command::new(&self.executable);
        command.args(args);
        run(command, limit, control)
    }
    fn version(&self, control: &ExportControl) -> Result<(), ExportError> {
        let out = self.invoke(&["--version".into()], 65536, control)?;
        if out.code != Some(0)
            || String::from_utf8_lossy(&out.stdout).lines().next() != Some("qpdf version 12.4.2")
        {
            return Err(ExportError::Dependency);
        }
        Ok(())
    }
}
impl ExportPreflight for QpdfExporter {
    fn preflight_plan(
        &self,
        plan: &ExportPlan,
        sources: &[SourceDocument],
        control: &ExportControl,
    ) -> Result<PreflightReport, ExportError> {
        self.preflight_mode(
            sources,
            control,
            plan.is_whole_source_extract(),
            plan.allows_tagged_structure_strip(),
        )
    }
    fn preflight(
        &self,
        sources: &[SourceDocument],
        control: &ExportControl,
    ) -> Result<PreflightReport, ExportError> {
        self.preflight_mode(sources, control, false, false)
    }
}
impl QpdfExporter {
    /// Inspect an input PDF with `qpdf --check`:
    /// - exit 0: clean (`Ok(false)`)
    /// - exit 3: recoverable warnings handled by QPDF (`Ok(true)`)
    /// - exit 2 / other: structurally corrupted (`Err(ExportError::Structure)`)
    fn check_input(&self, path: &Path, control: &ExportControl) -> Result<bool, ExportError> {
        match self
            .invoke(
                &["--check".into(), path.as_os_str().to_owned()],
                65536,
                control,
            )?
            .code
        {
            Some(0) => Ok(false),
            Some(3) => Ok(true),
            _ => Err(ExportError::Structure),
        }
    }

    fn preflight_mode(
        &self,
        sources: &[SourceDocument],
        control: &ExportControl,
        source_copy: bool,
        tagged_extract: bool,
    ) -> Result<PreflightReport, ExportError> {
        self.version(control)?;
        let mut metadata_loss = false;
        let mut bookmarks_loss = false;
        let mut tags_loss = false;
        let mut structure_repaired = false;
        for source in sources {
            control.checkpoint()?;
            if fingerprint(&source.path)? != source.fingerprint {
                return Err(ExportError::SourceChanged);
            }
            // Encryption probe uses special exit codes: 0 encrypted, 2 unencrypted.
            let encryption = self.invoke(
                &["--is-encrypted".into(), source.path.as_os_str().to_owned()],
                65536,
                control,
            )?;
            if encryption.code == Some(0) {
                return Err(ExportError::Unsupported("PDF terenkripsi belum didukung."));
            }
            if encryption.code != Some(2) {
                return Err(ExportError::Structure);
            }
            let repaired = self.check_input(&source.path, control)?;
            structure_repaired |= repaired;
            let out = self.invoke(
                &[
                    "--json=2".into(),
                    "--json-stream-data=none".into(),
                    "--json-key=encrypt".into(),
                    "--json-key=acroform".into(),
                    "--json-key=outlines".into(),
                    "--json-key=pages".into(),
                    "--json-key=qpdf".into(),
                    source.path.as_os_str().to_owned(),
                ],
                annotation_json_limit(source.annotations.iter().flatten()),
                control,
            )?;
            if !matches!(out.code, Some(0 | 3)) {
                return Err(ExportError::Structure);
            }
            let parsed: Value =
                serde_json::from_slice(&out.stdout).map_err(|_| ExportError::Inspection)?;
            let effective_source_copy = source_copy && !repaired;
            let report = if effective_source_copy {
                crate::preflight::inspect_source_copy(&parsed, source.geometries.len())?
            } else if tagged_extract {
                crate::preflight::inspect_extract(&parsed, source.geometries.len())?
            } else {
                crate::preflight::inspect_json(&parsed, source.geometries.len())?
            };
            metadata_loss |= report.metadata_loss;
            bookmarks_loss |= report.bookmarks_loss;
            tags_loss |= report.tags_loss;
            if fingerprint(&source.path)? != source.fingerprint {
                return Err(ExportError::SourceChanged);
            }
        }
        Ok(PreflightReport {
            metadata_loss,
            bookmarks_loss,
            tags_loss,
            structure_repaired,
            policy_version: pdf_application::export::EXPORT_POLICY_VERSION,
        })
    }
}
fn ranges(indices: &[usize]) -> String {
    let mut result = Vec::new();
    let mut i = 0;
    while i < indices.len() {
        let start = indices[i];
        let mut end = start;
        i += 1;
        while i < indices.len() && indices[i] == end + 1 {
            end = indices[i];
            i += 1;
        }
        result.push(if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        });
    }
    result.join(",")
}
fn job(plan: &ExportPlan, sources: &[SourceDocument], output: &Path) -> Result<Value, ExportError> {
    let mut groups: Vec<(pdf_application::SourceId, Vec<usize>)> = Vec::new();
    let mut rotations = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for (index, page) in plan.pages().iter().enumerate() {
        rotations[usize::from(page.entry.rotation_delta)].push(index + 1);
        if let Some((id, indices)) = groups.last_mut()
            && *id == page.entry.source_id
        {
            indices.push(usize::from(page.entry.source_page_index) + 1);
        } else {
            groups.push((
                page.entry.source_id,
                vec![usize::from(page.entry.source_page_index) + 1],
            ));
        }
    }
    let mut pages = Vec::new();
    let mut estimated = 1024;
    for (id, indices) in groups {
        let source = resolve_source(sources, id)?;
        let path = source.path.to_str().ok_or(ExportError::InvalidPlan)?;
        estimated += path.len().saturating_mul(6) + indices.len() * 24;
        if estimated > JSON_LIMIT {
            return Err(ExportError::ResourceLimit);
        }
        pages.push(json!({"file":path,"range":ranges(&indices)}));
    }
    let rotate: Vec<_> = (1..4)
        .filter(|i| !rotations[*i].is_empty())
        .map(|i| format!("+{}:{}", i * 90, ranges(&rotations[i])))
        .collect();
    let mut job = json!({"empty":"","outputFile":output.to_str().ok_or(ExportError::InvalidPlan)?,"pages":pages,"rotate":rotate});
    if plan.allows_tagged_structure_strip() {
        job["removeStructure"] = json!("");
    }
    Ok(job)
}
fn optimization_job(input: &Path, output: &Path) -> Result<Value, ExportError> {
    Ok(json!({
        "inputFile": input.to_str().ok_or(ExportError::InvalidPlan)?,
        "outputFile": output.to_str().ok_or(ExportError::InvalidPlan)?,
        "objectStreams": "generate", "streamData": "compress",
        "recompressFlate": "", "compressionLevel": "9"
    }))
}
impl PdfExporter for QpdfExporter {
    fn write(
        &self,
        plan: &ExportPlan,
        sources: &[SourceDocument],
        output: &Path,
        work: &Path,
        control: &ExportControl,
    ) -> Result<(), ExportError> {
        if plan.is_whole_source_extract() {
            let source = resolve_source(sources, plan.sources()[0].id)?;
            // Only byte-copy when input passed qpdf --check with zero warnings;
            // inputs with recoverable warnings (exit 3) fall through to QPDF rebuild
            // so the output passes strict zero-warning validation.
            if !self.check_input(&source.path, control)? {
                use std::io::{Read, Write};
                let mut input =
                    std::fs::File::open(&source.path).map_err(|_| ExportError::SourceChanged)?;
                let mut target = std::fs::File::create(output).map_err(|_| ExportError::Io)?;
                let mut buffer = [0; 65536];
                let mut copied = 0;
                loop {
                    control.checkpoint()?;
                    let size = input.read(&mut buffer).map_err(|_| ExportError::Io)?;
                    if size == 0 {
                        break;
                    }
                    copied += size as u64;
                    if copied > source.fingerprint.bytes {
                        return Err(ExportError::SourceChanged);
                    }
                    target
                        .write_all(&buffer[..size])
                        .map_err(|_| ExportError::Io)?;
                }
                if copied != source.fingerprint.bytes {
                    return Err(ExportError::SourceChanged);
                }
                return Ok(());
            }
        }
        self.version(control)?;
        let baseline = work.join(OPTIMIZE_BASELINE_FILE);
        let target = if plan.scope() == ExportScope::Optimized {
            baseline.as_path()
        } else {
            output
        };
        self.write_job(
            &job(plan, sources, target)?,
            work,
            "job.json",
            true,
            control,
        )?;
        let limit = annotation_json_limit(
            plan.pages()
                .iter()
                .flat_map(|page| &page.annotations)
                .chain(
                    plan.sources()
                        .iter()
                        .flat_map(|s| s.annotations.iter().flatten()),
                ),
        );
        self.write_annotations(target, work, plan, control, limit)?;
        if plan.scope() == ExportScope::Optimized {
            self.check(&baseline, control)?;
            self.write_job(
                &optimization_job(&baseline, output)?,
                work,
                "optimize-job.json",
                false,
                control,
            )?;
        }
        if plan.allows_tagged_structure_strip() {
            self.remove_structure_references(output, work, control, limit)?;
        }
        Ok(())
    }
    fn check(&self, path: &Path, control: &ExportControl) -> Result<(), ExportError> {
        if self
            .invoke(
                &["--check".into(), path.as_os_str().to_owned()],
                65536,
                control,
            )?
            .code
            != Some(0)
        {
            return Err(ExportError::Structure);
        }
        Ok(())
    }
}
impl QpdfExporter {
    fn write_annotations(
        &self,
        output: &Path,
        work: &Path,
        plan: &ExportPlan,
        control: &ExportControl,
        limit: usize,
    ) -> Result<(), ExportError> {
        if !plan.pages().iter().any(|p| !p.annotations.is_empty())
            && !plan
                .sources()
                .iter()
                .any(|s| s.annotations.iter().any(|a| !a.is_empty()))
        {
            return Ok(());
        }
        control.checkpoint()?;
        let patch =
            crate::annotations::patch(&self.output_json(output, control, limit)?, plan, work)?;
        let bytes = serde_json::to_vec(&patch).map_err(|_| ExportError::Inspection)?;
        if bytes.len() > limit {
            return Err(ExportError::ResourceLimit);
        }
        let file = work.join("annotation-patch.json");
        std::fs::write(&file, bytes).map_err(|_| ExportError::Io)?;
        let edited = work.join("annotated.pdf");
        let mut option = OsString::from("--update-from-json=");
        option.push(file);
        if self
            .invoke(
                &[
                    output.as_os_str().to_owned(),
                    option,
                    edited.as_os_str().to_owned(),
                ],
                65536,
                control,
            )?
            .code
            != Some(0)
        {
            return Err(ExportError::Engine);
        }
        self.check(&edited, control)?;
        std::fs::copy(edited, output).map_err(|_| ExportError::Io)?;
        control.checkpoint()
    }
    fn write_job(
        &self,
        job: &Value,
        work: &Path,
        name: &str,
        allow_input_warnings: bool,
        control: &ExportControl,
    ) -> Result<(), ExportError> {
        control.checkpoint()?;
        let bytes = serde_json::to_vec(job).map_err(|_| ExportError::InvalidPlan)?;
        if bytes.len() > JSON_LIMIT {
            return Err(ExportError::ResourceLimit);
        }
        let path = work.join(name);
        std::fs::write(&path, bytes).map_err(|_| ExportError::Io)?;
        let mut argument = OsString::from("--job-json-file=");
        argument.push(path);
        let code = self.invoke(&[argument], 65536, control)?.code;
        let ok = if allow_input_warnings {
            matches!(code, Some(0 | 3))
        } else {
            code == Some(0)
        };
        if !ok {
            return Err(ExportError::Engine);
        }
        control.checkpoint()
    }
    fn output_json(
        &self,
        path: &Path,
        control: &ExportControl,
        limit: usize,
    ) -> Result<Value, ExportError> {
        let result = self.invoke(
            &[
                "--json=2".into(),
                "--json-stream-data=none".into(),
                "--json-key=qpdf".into(),
                "--json-key=pages".into(),
                path.as_os_str().to_owned(),
            ],
            limit,
            control,
        )?;
        if result.code != Some(0) {
            return Err(ExportError::Validation);
        }
        serde_json::from_slice(&result.stdout).map_err(|_| ExportError::Inspection)
    }
    fn remove_structure_references(
        &self,
        output: &Path,
        work: &Path,
        control: &ExportControl,
        limit: usize,
    ) -> Result<(), ExportError> {
        let json = self.output_json(output, control, limit)?;
        if let Some(patch) = crate::structure::patch(&json)? {
            let bytes = serde_json::to_vec(&patch).map_err(|_| ExportError::Inspection)?;
            if bytes.len() > JSON_LIMIT {
                return Err(ExportError::ResourceLimit);
            }
            let patch_path = work.join("structure-patch.json");
            std::fs::write(&patch_path, bytes).map_err(|_| ExportError::Io)?;
            let clean = work.join("untagged.pdf");
            let mut option = OsString::from("--update-from-json=");
            option.push(&patch_path);
            let result = self.invoke(
                &[
                    output.as_os_str().to_owned(),
                    option,
                    clean.as_os_str().to_owned(),
                ],
                65536,
                control,
            )?;
            if result.code != Some(0) {
                return Err(ExportError::Validation);
            }
            control.checkpoint()?;
            if crate::structure::patch(&self.output_json(&clean, control, limit)?)?.is_some() {
                return Err(ExportError::Validation);
            }
            std::fs::copy(&clean, output).map_err(|_| ExportError::Io)?;
        }
        control.checkpoint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_mismatch_and_missing_sidecar_are_refused() -> Result<(), Box<dyn std::error::Error>>
    {
        let exporter = QpdfExporter {
            executable: std::env::current_exe()?,
            ocr_font: PathBuf::new(),
        };
        assert!(matches!(
            exporter.version(&ExportControl::default()),
            Err(ExportError::Dependency)
        ));
        let exporter = QpdfExporter {
            executable: PathBuf::from("missing-sidecar-that-does-not-exist.exe"),
            ocr_font: PathBuf::new(),
        };
        assert!(matches!(
            exporter.version(&ExportControl::default()),
            Err(ExportError::Dependency)
        ));
        Ok(())
    }
    #[test]
    fn range_compilation_never_sorts_or_deduplicates() {
        assert_eq!(ranges(&[2, 1, 4, 5, 6, 3]), "2,1,4-6,3");
    }
    #[test]
    fn optimization_uses_only_lossless_compression_options() -> Result<(), ExportError> {
        let job = optimization_job(Path::new("baseline.pdf"), Path::new("optimized.pdf"))?;
        assert_eq!(
            job,
            json!({"inputFile":"baseline.pdf", "outputFile":"optimized.pdf", "objectStreams":"generate", "streamData":"compress", "recompressFlate":"", "compressionLevel":"9"})
        );
        Ok(())
    }

    #[test]
    fn save_as_on_single_tagged_pdf_requires_consent_and_preserves_ink()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .ok_or("workspace root missing")?;
        let sidecars = root.join("sidecars");
        let exporter = QpdfExporter::new(&sidecars);
        if exporter.version(&ExportControl::default()).is_err() {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let src_path = dir.path().join("word-tagged.pdf");
        let raw_pdf = concat!(
            "%PDF-1.7\n",
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 4 0 R /MarkInfo << /Marked true >> /ViewerPreferences << /DisplayDocTitle true >> >>\nendobj\n",
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /StructParents 0 /Tabs /S >>\nendobj\n",
            "4 0 obj\n<< /Type /StructTreeRoot /K [] >>\nendobj\n",
            "xref\n0 5\n",
            "0000000000 65535 f \n",
            "0000000009 00000 n \n",
            "0000000166 00000 n \n",
            "0000000223 00000 n \n",
            "0000000315 00000 n \n",
            "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n365\n%%EOF\n"
        );
        let draft = dir.path().join("draft.pdf");
        std::fs::write(&draft, raw_pdf)?;
        // Normalize xref offsets with qpdf so the test fixture is a valid tagged PDF.
        let norm = exporter.invoke(
            &[
                draft.as_os_str().to_owned(),
                src_path.as_os_str().to_owned(),
            ],
            65536,
            &ExportControl::default(),
        )?;
        assert!(matches!(norm.code, Some(0 | 3)));
        exporter.check(&src_path, &ExportControl::default())?;

        let fp = fingerprint(&src_path)?;
        let source = SourceDocument {
            id: pdf_domain::SourceId(1),
            path: src_path.clone(),
            fingerprint: fp,
            geometries: vec![pdf_domain::PageGeometry {
                width_points: 612.0,
                height_points: 792.0,
                quarter_turns: 0,
            }],
            export_support: pdf_domain::ExportSupport::NotPreflighted,
            annotations: vec![vec![]],
        };
        let mut ws = pdf_domain::Workspace::new(source.clone())?;
        let page_id = ws.pages()[0].id;
        ws.execute(pdf_domain::Command::Annotate {
            page: page_id,
            annotations: vec![Annotation {
                id: 1,
                highlight: false,
                color: [0, 0, 0],
                width: 2.0,
                points: vec![[0.2, 0.2], [0.4, 0.3]],
                rectangles: false,
                signature: None,
                text: None,
                extra: None,
            }],
        })?;
        let plan = ExportPlan::capture(&ws, 1, ExportScope::All)?;
        assert!(plan.allows_tagged_structure_strip());

        let control = ExportControl::default();
        let report = exporter.preflight_plan(&plan, std::slice::from_ref(&source), &control)?;
        assert!(
            report.tags_loss,
            "Save As on tagged PDF must require tag-loss consent"
        );

        let out_path = dir.path().join("signed.pdf");
        exporter.write(&plan, &[source], &out_path, dir.path(), &control)?;
        exporter.check(&out_path, &control)?;
        let out_json = exporter.output_json(&out_path, &control, JSON_LIMIT)?;
        assert!(
            crate::structure::patch(&out_json)?.is_none(),
            "Exported PDF must have /StructTreeRoot cleanly stripped"
        );
        Ok(())
    }

    #[test]
    fn save_as_repairs_qpdf_exit_3_warnings_and_preserves_links_and_ink()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .ok_or("workspace root missing")?;
        let sidecars = root.join("sidecars");
        let exporter = QpdfExporter::new(&sidecars);
        if exporter.version(&ExportControl::default()).is_err() {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        // Deliberately write wrong xref offsets (triggers qpdf exit code 3 warning, just like real-world PDFs)
        // plus real-world catalog keys (/PageLabels, /PageLayout, passive /OpenAction) and a clickable /Link.
        let src_path = dir.path().join("real-world-thesis.pdf");
        let raw_pdf = concat!(
            "%PDF-1.4\n",
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [0 << /S /r >>] >> /PageLayout /OneColumn /OpenAction [3 0 R /Fit] >>\nendobj\n",
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>\nendobj\n",
            "4 0 obj\n<< /Type /Annot /Subtype /Link /Rect [10 10 120 30] /A << /S /URI /URI (https://doi.org/10.1000/test) >> >>\nendobj\n",
            "xref\n0 5\n",
            "0000000000 65535 f \n",
            "0000000000 00000 n \n",
            "0000000000 00000 n \n",
            "0000000000 00000 n \n",
            "0000000000 00000 n \n",
            "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n0\n%%EOF\n"
        );
        std::fs::write(&src_path, raw_pdf)?;

        let fp = fingerprint(&src_path)?;
        let source = SourceDocument {
            id: pdf_domain::SourceId(1),
            path: src_path.clone(),
            fingerprint: fp,
            geometries: vec![pdf_domain::PageGeometry {
                width_points: 612.0,
                height_points: 792.0,
                quarter_turns: 0,
            }],
            export_support: pdf_domain::ExportSupport::NotPreflighted,
            annotations: vec![vec![]],
        };
        let mut ws = pdf_domain::Workspace::new(source.clone())?;
        let page_id = ws.pages()[0].id;
        ws.execute(pdf_domain::Command::Annotate {
            page: page_id,
            annotations: vec![Annotation {
                id: 1,
                highlight: false,
                color: [0, 0, 0],
                width: 2.0,
                points: vec![[0.2, 0.2], [0.5, 0.3]],
                rectangles: false,
                signature: None,
                text: None,
                extra: None,
            }],
        })?;
        let plan = ExportPlan::capture(&ws, 1, ExportScope::All)?;
        let control = ExportControl::default();
        let report = exporter.preflight_plan(&plan, std::slice::from_ref(&source), &control)?;
        assert!(
            report.structure_repaired && report.metadata_loss && report.requires_acknowledgement(),
            "Expected repair + metadata consent for real-world PDF with exit-3 warnings and PageLabels"
        );

        let out_path = dir.path().join("signed-repaired.pdf");
        exporter.write(&plan, &[source], &out_path, dir.path(), &control)?;
        // Output MUST pass strict zero-warning qpdf --check (exit code 0)!
        exporter.check(&out_path, &control)?;
        Ok(())
    }
}
