//! Recognize passive third-party annotations and ordinary hyperlinks (`/Link`),
//! while blocking interactive widgets, media, attachments, and active scripts.
use super::object;
use pdf_application::export::ExportError;
use serde_json::{Map, Value};
use std::collections::HashSet;

const PASSIVE_MARKUP_SUBTYPES: &[&str] = &[
    "/Highlight",
    "/Underline",
    "/Squiggly",
    "/StrikeOut",
    "/Ink",
    "/Text",
    "/Popup",
    "/FreeText",
    "/Stamp",
    "/Square",
    "/Circle",
    "/Line",
    "/Polygon",
    "/PolyLine",
    "/Caret",
    "/Redact",
];

fn bad() -> ExportError {
    ExportError::Unsupported(
        "dokumen memiliki anotasi interaktif, form, atau aksi aktif yang belum didukung.",
    )
}

fn contains_active_threat(v: &Value, depth: usize) -> bool {
    if depth > 24 {
        return true;
    }
    match v {
        Value::Object(dict) => {
            for (k, val) in dict {
                if matches!(
                    k.as_str(),
                    "/ByteRange"
                        | "/XFA"
                        | "/JavaScript"
                        | "/JS"
                        | "/AA"
                        | "/OpenAction"
                        | "/EmbeddedFiles"
                        | "/EF"
                        | "/RichMedia"
                        | "/FT"
                        | "/SigFlags"
                ) {
                    return true;
                }
                if k == "/Type" && matches!(val.as_str(), Some("/Sig" | "/EmbeddedFile")) {
                    return true;
                }
                if k == "/S"
                    && matches!(
                        val.as_str(),
                        Some(
                            "/JavaScript"
                                | "/Launch"
                                | "/GoToR"
                                | "/SubmitForm"
                                | "/ImportData"
                                | "/ResetForm"
                                | "/Rendition"
                                | "/Movie"
                                | "/Sound"
                                | "/SetOCGState"
                                | "/Trans"
                                | "/GoTo3DView"
                        )
                    )
                {
                    return true;
                }
                if contains_active_threat(val, depth + 1) {
                    return true;
                }
            }
            false
        }
        Value::Array(arr) => arr
            .iter()
            .any(|item| contains_active_threat(item, depth + 1)),
        _ => false,
    }
}

fn validate_link_action(
    objects: &Map<String, Value>,
    action: &Value,
    checked: &mut HashSet<String>,
) -> Result<(), ExportError> {
    let dict = if let Some(r) = action.as_str() {
        let obj = object(objects, action)?;
        checked.insert(format!("obj:{r}"));
        obj.as_object().ok_or(ExportError::Inspection)?
    } else {
        action.as_object().ok_or(ExportError::Inspection)?
    };
    if dict.contains_key("/Next") || contains_active_threat(&Value::Object(dict.clone()), 0) {
        return Err(bad());
    }
    match dict.get("/S").and_then(Value::as_str) {
        Some("/URI") => {
            if dict.get("/URI").and_then(Value::as_str).is_none() {
                return Err(bad());
            }
            Ok(())
        }
        Some("/GoTo") => {
            if !dict.contains_key("/D") {
                return Err(bad());
            }
            Ok(())
        }
        _ => Err(bad()),
    }
}

fn validate_passive_annotation(
    objects: &Map<String, Value>,
    dict: &Map<String, Value>,
    page: &str,
    checked: &mut HashSet<String>,
) -> Result<(), ExportError> {
    if dict
        .get("/Type")
        .is_some_and(|t| t.as_str() != Some("/Annot"))
    {
        return Err(bad());
    }
    if dict.get("/P").is_some_and(|p| p.as_str() != Some(page)) {
        return Err(bad());
    }
    if contains_active_threat(&Value::Object(dict.clone()), 0) {
        return Err(bad());
    }
    let subtype = dict
        .get("/Subtype")
        .and_then(Value::as_str)
        .ok_or_else(bad)?;
    if subtype == "/Link" {
        if let Some(action) = dict.get("/A") {
            validate_link_action(objects, action, checked)?;
        }
        return Ok(());
    }
    if !PASSIVE_MARKUP_SUBTYPES.contains(&subtype) {
        return Err(bad());
    }
    // Markup annotations must not carry an action dictionary (/A).
    if dict.contains_key("/A") {
        return Err(bad());
    }
    // If an Ink annotation has an InkList, verify finite coordinates.
    if subtype == "/Ink"
        && let Some(ink) = dict.get("/InkList")
    {
        let strokes = ink.as_array().ok_or_else(bad)?;
        if strokes.is_empty()
            || strokes.iter().any(|line| {
                !line.as_array().is_some_and(|pts| {
                    pts.len() >= 4
                        && pts.len().is_multiple_of(2)
                        && pts.iter().all(|n| n.as_f64().is_some_and(f64::is_finite))
                })
            })
        {
            return Err(bad());
        }
    }
    if let Some(rect) = dict.get("/Rect")
        && !rect.as_array().is_some_and(|r| {
            r.len() == 4 && r.iter().all(|n| n.as_f64().is_some_and(f64::is_finite))
        })
    {
        return Err(bad());
    }
    Ok(())
}

/// Inspect every page's `/Annots` list:
/// - Origo-owned annotations (`owned_name(dict).is_some()`) are strictly validated via
///   `crate::annotations::validate` and recursively checked by `forbidden_check`.
/// - Third-party passive annotations and ordinary `/Link` (`/URI`, `/GoTo`, `/Dest`)
///   annotations are validated here and their object IDs are returned so the generic
///   object scanner skips them while still rejecting unlinked rogue objects.
pub(super) fn inspect(
    objects: &Map<String, Value>,
    pages: &[String],
    budget: &mut crate::annotations::SignatureBudget,
    mut check_owned_inline: impl FnMut(
        &Value,
        &mut crate::annotations::SignatureBudget,
    ) -> Result<(), ExportError>,
) -> Result<HashSet<String>, ExportError> {
    let mut checked = HashSet::new();
    for page in pages {
        let page_ref = Value::String(page.clone());
        let dict = object(objects, &page_ref)?
            .as_object()
            .ok_or(ExportError::Inspection)?;
        let Some(reference) = dict.get("/Annots") else {
            continue;
        };
        let annotations = if reference.is_array() {
            reference
        } else {
            checked.insert(format!(
                "obj:{}",
                reference.as_str().ok_or(ExportError::Inspection)?
            ));
            object(objects, reference)?
        };
        for item in annotations.as_array().ok_or(ExportError::Inspection)? {
            let (is_inline, annotation, item_obj_id) = if item.is_object() {
                (true, item, None)
            } else {
                let r = item.as_str().ok_or(ExportError::Inspection)?;
                (false, object(objects, item)?, Some(format!("obj:{r}")))
            };
            let annot_dict = annotation.as_object().ok_or(ExportError::Inspection)?;
            if crate::annotations::owned_name(annot_dict).is_some() {
                // Inline owned annotations must be checked before the page's /Annots key is stripped;
                // indirect owned annotations are checked by the main object loop (preserving budget count!).
                if is_inline {
                    check_owned_inline(annotation, budget)?;
                }
                continue;
            }
            if let Some(obj_id) = item_obj_id {
                checked.insert(obj_id);
            }
            validate_passive_annotation(objects, annot_dict, page, &mut checked)?;
        }
    }
    Ok(checked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_passive_well_formed_ink_and_links_are_accepted() -> Result<(), ExportError> {
        let objects = json!({
            "obj:1 0 R": {"value": {"/Type": "/Page", "/Annots": "2 0 R"}},
            "obj:2 0 R": {"value": ["3 0 R", "4 0 R", "6 0 R"]},
            "obj:3 0 R": {"value": {"/Type": "/Annot", "/Subtype": "/Ink", "/P": "1 0 R", "/Rect": [0, 0, 20, 20], "/InkList": [[1, 1, 10, 10]], "/Contents": "u:Test"}},
            "obj:4 0 R": {"value": {"/Type": "/Annot", "/Subtype": "/Link", "/Rect": [0, 0, 50, 12], "/A": "5 0 R"}},
            "obj:5 0 R": {"value": {"/S": "/URI", "/URI": "u:https://doi.org/10.1000/xyz"}},
            "obj:6 0 R": {"value": {"/Type": "/Annot", "/Subtype": "/Highlight", "/Rect": [0, 0, 40, 10], "/C": [1, 1, 0]}}
        });
        let map = objects.as_object().ok_or(ExportError::Inspection)?;
        let mut budget = crate::annotations::SignatureBudget::new();
        let checked = inspect(map, &["1 0 R".into()], &mut budget, |_, _| Ok(()))?;
        assert!(checked.contains("obj:2 0 R"));
        assert!(checked.contains("obj:3 0 R"));
        assert!(checked.contains("obj:4 0 R"));
        assert!(checked.contains("obj:5 0 R"));
        assert!(checked.contains("obj:6 0 R"));

        for (key, value) in [
            ("/Subtype", json!("/Widget")),
            ("/Subtype", json!("/FileAttachment")),
            ("/A", json!({"/S": "/JavaScript", "/JS": "u:alert(1)"})),
            ("/AA", json!({})),
            ("/InkList", json!([])),
            ("/P", json!("9 0 R")),
            ("/Rect", json!([0, 0])),
        ] {
            let mut bad = objects.clone();
            bad["obj:3 0 R"]["value"][key] = value;
            let mut b = crate::annotations::SignatureBudget::new();
            assert!(
                inspect(
                    bad.as_object().ok_or(ExportError::Inspection)?,
                    &["1 0 R".into()],
                    &mut b,
                    |_, _| Ok(()),
                )
                .is_err()
            );
        }

        // Link with Launch or GoToR or JavaScript must still be rejected.
        for bad_action in [
            json!({"/S": "/JavaScript", "/JS": "u:void 0"}),
            json!({"/S": "/Launch", "/F": "u:calc.exe"}),
            json!({"/S": "/GoToR", "/F": "u:other.pdf", "/D": [0, "/Fit"]}),
            json!({"/S": "/URI", "/URI": "u:https://example.com", "/Next": {"/S": "/JavaScript"}}),
        ] {
            let mut bad = objects.clone();
            bad["obj:5 0 R"]["value"] = bad_action;
            let mut b = crate::annotations::SignatureBudget::new();
            assert!(
                inspect(
                    bad.as_object().ok_or(ExportError::Inspection)?,
                    &["1 0 R".into()],
                    &mut b,
                    |_, _| Ok(()),
                )
                .is_err()
            );
        }
        Ok(())
    }
}
