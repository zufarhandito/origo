//! Generated fixtures only. No customer documents or external assets.
pub fn ocr_scan_pdf(
    images: &(Vec<u8>, u32, u32),
    count: usize,
    mixed: bool,
    [page_width, page_height]: [f32; 2],
) -> Vec<u8> {
    let (jpeg, width, height) = images;
    let kids = (5..5 + count)
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let font = 5 + count;
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {count} /MediaBox [0 0 {page_width} {page_height}] >>")
            .into_bytes(),
        stream("", format!("q {page_width} 0 0 {page_height} 0 0 cm /Scan Do Q\n").as_bytes()),
        stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"
            ),
            jpeg,
        ),
    ];
    for index in 0..count {
        let (resources, content) = if mixed && index.is_multiple_of(2) && index > 0 {
            (format!("/Font << /F1 {font} 0 R >>"), font + 1)
        } else {
            ("/XObject << /Scan 4 0 R >>".into(), 3)
        };
        objects.push(format!("<< /Type /Page /Parent 2 0 R /Resources << {resources} >> /Contents {content} 0 R >>").into_bytes());
    }
    if mixed {
        objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
        objects.push(stream(
            "",
            format!(
                "BT /F1 14 Tf 20 {} Td (Native text remains searchable.) Tj ET\n",
                page_height * 0.85
            )
            .as_bytes(),
        ));
    }
    assemble(&objects)
}

/// Image-only pages exercise PDFium image decoding. RunLengthDecode keeps the
/// generated fixture small; these are simulated scans, not real scanner output.
pub fn scanned_book(count: usize) -> Vec<u8> {
    let kids = (0..count)
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>").into_bytes(),
    ];
    for index in 0..count {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 840] /Resources << /XObject << /Scan {} 0 R >> >> /Contents {} 0 R >>", 5 + index * 3, 4 + index * 3).into_bytes());
        let content = b"q 600 0 0 840 0 0 cm /Scan Do Q\n";
        objects.push(stream("", content));
        let mut image = Vec::new();
        // 1500x2100 grayscale, white margins and simulated text lines.
        for y in 0..2100 {
            for block in 0..12 {
                let length = if block == 11 { 92 } else { 128 };
                let ink = (120..1980).contains(&y)
                    && y % 32 < 5
                    && (1..11).contains(&block)
                    && (block + index) % 7 != 0;
                image.extend_from_slice(&[(257 - length) as u8, if ink { 32 } else { 248 }]);
            }
        }
        image.push(128);
        objects.push(stream("/Type /XObject /Subtype /Image /Width 1500 /Height 2100 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /RunLengthDecode", &image));
    }
    assemble(&objects)
}
fn stream(attributes: &str, bytes: &[u8]) -> Vec<u8> {
    let mut object = format!("<< {attributes} /Length {} >>\nstream\n", bytes.len()).into_bytes();
    object.extend_from_slice(bytes);
    object.extend_from_slice(b"\nendstream");
    object
}
pub fn jpeg_pdf() -> Vec<u8> {
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 240] /Resources << /XObject << /Photo 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream("", b"q 320 0 0 240 0 0 cm /Photo Do Q\n"),
        stream("/Type /XObject /Subtype /Image /Width 32 /Height 24 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode",
            include_bytes!("../../../tests/fixtures/optimize-photo.jpg")),
    ])
}
pub fn blank_pdf() -> Vec<u8> {
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << >> >>".to_vec(),
    ])
}

pub fn search_pdf() -> Vec<u8> {
    let lines = [
        "(Hasil PENELITIAN data database) Tj",
        "(hasil penelitian) Tj",
        "(HASIL PENELITIAN) Tj",
        "(hasil penelitian) Tj",
        "(hasil) Tj 0 -28 Td (penelitian) Tj",
        "(hasil lain penelitian) Tj",
        "",
    ];
    let kids = (0..lines.len())
        .map(|i| format!("{} 0 R", 4 + i * 2))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", lines.len()).into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    for (index, line) in lines.iter().enumerate() {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 600] /Rotate {} /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", if index < 4 { index * 90 } else { 0 }, 5 + index * 2).into_bytes());
        objects.push(stream(
            "",
            format!("BT /F1 18 Tf 25 100 Td {line} ET").as_bytes(),
        ));
    }
    assemble(&objects)
}
pub fn tagged_ink_pdf() -> Vec<u8> {
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 10 0 R /MarkInfo << /Marked true >> /ViewerPreferences << /DisplayDocTitle true >> /Metadata 16 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R] /Count 3 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    for index in 0..3 {
        let annotations = if index == 2 { "/Annots [15 0 R]" } else { "" };
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R /StructParents {index} /Tabs /S {annotations} >>", 5 + index * 2).into_bytes());
        objects.push(stream(
            "",
            format!(
                "/P << /MCID 0 >> BDC BT /F1 18 Tf 25 330 Td (PAGE {}) Tj ET EMC",
                index + 1
            )
            .as_bytes(),
        ));
    }
    objects.push(b"<< /Type /StructTreeRoot /K [11 0 R 12 0 R 13 0 R] /ParentTree 14 0 R /ParentTreeNextKey 3 /RoleMap << /CustomP /P >> >>".to_vec());
    for index in 0..3 {
        objects.push(
            format!(
                "<< /Type /StructElem /S /CustomP /P 10 0 R /Pg {} 0 R /K 0 >>",
                4 + index * 2
            )
            .into_bytes(),
        );
    }
    objects.push(b"<< /Nums [0 [11 0 R] 1 [12 0 R] 2 [13 0 R]] >>".to_vec());
    objects.push(b"<< /Type /Annot /Subtype /Ink /P 8 0 R /Rect [20 20 130 100] /InkList [[30 30 60 80 100 40 120 90]] /C [0 0 0] /CA 1 /F 4 /Border [0 0 0] /Contents (Synthetic ink) /T (Test) >>".to_vec());
    objects.push(stream(
        "/Type /Metadata /Subtype /XML",
        b"<metadata>synthetic</metadata>",
    ));
    assemble(&objects)
}
fn assemble(objects: &[Vec<u8>]) -> Vec<u8> {
    assemble_trailer(objects, "")
}
fn assemble_trailer(objects: &[Vec<u8>], trailer: &str) -> Vec<u8> {
    let mut document = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(document.len());
        document.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        document.extend_from_slice(object);
        document.extend_from_slice(b"\nendobj\n");
    }
    let xref = document.len();
    document.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        document.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    document.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R {trailer} >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    document
}

pub fn pdf(count: usize, mixed: bool) -> Vec<u8> {
    vector_pdf(count, mixed, false, "PAGE")
}
pub fn selection_pdf() -> Vec<u8> {
    vector_pdf(4, false, true, "PAGE")
}
pub fn selection_pdf_named(prefix: &str) -> Vec<u8> {
    vector_pdf(4, false, true, prefix)
}
pub fn mixed_selection_pdf_named(prefix: &str) -> Vec<u8> {
    vector_pdf(4, true, true, prefix)
}
fn vector_pdf(count: usize, mixed: bool, selection: bool, prefix: &str) -> Vec<u8> {
    let kids = (0..count)
        .map(|i| format!("{} 0 R", 4 + i * 2))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for index in 0..count {
        let (width, height) = if mixed && index % 3 == 1 {
            (420, 300)
        } else {
            (300, 420)
        };
        let rotation = if selection {
            format!("/Rotate {}", index * 90)
        } else if mixed && index % 4 == 3 {
            "/Rotate 90".into()
        } else {
            String::new()
        };
        let color = if index % 2 == 0 {
            "0.95 0.2 0.15"
        } else {
            "0.1 0.25 0.95"
        };
        let extra = if selection {
            "0 -40 Td (Second line) Tj\n"
        } else {
            ""
        };
        let stream = format!(
            "{color} rg 0 0 {width} {height} re f\n1 1 1 rg BT /F1 24 Tf 25 180 Td ({prefix} {}) Tj {extra} ET\n",
            index + 1
        );
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] {rotation} /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + index * 2));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{stream}endstream",
            stream.len()
        ));
    }
    let mut document = "%PDF-1.4\n".to_string();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(document.len());
        document.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    let xref = document.len();
    document.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        objects.len() + 1
    ));
    for offset in offsets {
        document.push_str(&format!("{offset:010} 00000 n \n"));
    }
    document.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    ));
    document.into_bytes()
}

/// Structural export-policy fixtures; the signature marker is not cryptographically valid.
pub fn export_safety_pdf(feature: &str) -> Vec<u8> {
    let (catalog, page, extra, trailer): (&str, &str, Vec<Vec<u8>>, &str) = match feature {
        "cropped-signature" => ("", "/CropBox [30 50 280 390] /Rotate 90",vec![],""),
        "info" => (
            "",
            "",
            vec![b"<< /Producer (PDF Studio tests) /Title (Synthetic metadata) >>".to_vec()],
            "/Info 6 0 R",
        ),
        "metadata" => (
            "/Metadata 6 0 R",
            "",
            vec![stream(
                "/Type /Metadata /Subtype /XML",
                b"<metadata>test</metadata>",
            )],
            "",
        ),
        "form" => (
            "/AcroForm 6 0 R",
            "/Annots [7 0 R]",
            vec![
                b"<< /Fields [7 0 R] >>".to_vec(),
                b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [10 10 100 30] >>"
                    .to_vec(),
            ],
            "",
        ),
        "empty-form-tagged" => (
            "/AcroForm 6 0 R /StructTreeRoot 7 0 R /MarkInfo << /Marked true >> /ViewerPreferences << /DisplayDocTitle true >>",
            "/StructParents 0 /Tabs /S /Annots []",
            vec![
                b"<< /Fields [] >>".to_vec(),
                b"<< /Type /StructTreeRoot /K [8 0 R] /ParentTree 9 0 R >>".to_vec(),
                b"<< /Type /StructElem /S /P /P 7 0 R /Pg 4 0 R /K 0 >>".to_vec(),
                b"<< /Nums [0 [8 0 R]] >>".to_vec(),
            ], "",
        ),
        "signature" => (
            "/Perms << /DocMDP 6 0 R >>",
            "",
            vec![b"<< /Type /Sig /ByteRange [0 1 2 3] /Contents <00> >>".to_vec()],
            "",
        ),
        "tagged" => (
            "/StructTreeRoot 6 0 R /MarkInfo << /Marked true >>",
            "",
            vec![b"<< /Type /StructTreeRoot /K [] >>".to_vec()],
            "",
        ),
        "bookmark" => (
            "/Outlines 6 0 R",
            "",
            vec![
                b"<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>".to_vec(),
                b"<< /Title (Part) /Parent 6 0 R /Dest [4 0 R /Fit] >>".to_vec(),
            ],
            "",
        ),
        "bookmark-action" | "bookmark-javascript" | "bookmark-remote" | "bookmark-chained" => (
            "/Outlines 6 0 R /PageMode /UseOutlines",
            "",
            vec![
                b"<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>".to_vec(),
                b"<< /Title (Part) /Parent 6 0 R /A 8 0 R >>".to_vec(),
                match feature {
                    "bookmark-javascript" => b"<< /S /JavaScript /JS (void 0) >>".to_vec(),
                    "bookmark-remote" => b"<< /S /GoToR /F (other.pdf) /D [0 /Fit] >>".to_vec(),
                    "bookmark-chained" => b"<< /S /GoTo /D [4 0 R /Fit] /Next << /S /JavaScript /JS (void 0) >> >>".to_vec(),
                    _ => b"<< /Type /Action /S /GoTo /D [4 0 R /XYZ null 100 0] >>".to_vec(),
                },
            ],
            "",
        ),
        "bookmark-named" => (
            "/Outlines 6 0 R /Names << /Dests 8 0 R >> /PageMode /UseOutlines", "",
            vec![
                b"<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>".to_vec(),
                b"<< /Title (Part) /Parent 6 0 R /A << /S /GoTo /D (chapter) >> >>".to_vec(),
                b"<< /Kids [9 0 R] >>".to_vec(),
                b"<< /Limits [(chapter) (chapter)] /Names [(chapter) << /D [4 0 R /Fit] >>] >>".to_vec(),
            ], "",
        ),
        "bookmark-legacy" => (
            "/Outlines 6 0 R /Dests << /chapter [4 0 R /Fit] >>", "",
            vec![
                b"<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>".to_vec(),
                b"<< /Title (Part) /Parent 6 0 R /Dest /chapter >>".to_vec(),
            ], "",
        ),
        "bookmark-nested" => (
            "/Outlines 6 0 R", "",
            vec![
                b"<< /Type /Outlines /First 7 0 R /Last 8 0 R /Count 3 >>".to_vec(),
                b"<< /Title (Part) /Parent 6 0 R /First 9 0 R /Last 9 0 R /Count 1 /Next 8 0 R /Dest [4 0 R /Fit] >>".to_vec(),
                b"<< /Title (Sibling) /Parent 6 0 R /Prev 7 0 R /Dest [4 0 R /Fit] >>".to_vec(),
                b"<< /Title (Nested) /Parent 7 0 R /Dest [4 0 R /FitH 100] >>".to_vec(),
            ], "",
        ),
        "bookmark-info" => (
            "/Outlines 6 0 R", "",
            vec![
                b"<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>".to_vec(),
                b"<< /Title (Part) /Parent 6 0 R /Dest [4 0 R /Fit] >>".to_vec(),
                b"<< /Title (Synthetic metadata) >>".to_vec(),
            ], "/Info 8 0 R",
        ),
        "annotation" => (
            "",
            "/Annots [6 0 R]",
            vec![
                b"<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (Note) >>".to_vec(),
            ],
            "",
        ),
        "javascript" => (
            "/OpenAction 6 0 R",
            "",
            vec![b"<< /S /JavaScript /JS (void 0) >>".to_vec()],
            "",
        ),
        "attachment" => (
            "/Names << /EmbeddedFiles << /Names [(test) 6 0 R] >> >>",
            "",
            vec![
                b"<< /Type /Filespec /F (test.txt) /EF << /F 7 0 R >> >>".to_vec(),
                stream("/Type /EmbeddedFile", b"test"),
            ],
            "",
        ),
        "labels" => ("/PageLabels << /Nums [0 << /S /r >>] >>", "", vec![], ""),
        "unknown" => ("/FutureFeature true", "", vec![], ""),
        _ => ("", "", vec![], ""),
    };
    let contents: &[u8] = if feature == "empty-form-tagged" {
        b"/P << /MCID 0 >> BDC BT /F1 12 Tf 20 80 Td (SAFE) Tj ET EMC"
    } else {
        b"BT /F1 12 Tf 20 80 Td (SAFE) Tj ET"
    };
    let mut objects=vec![format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>").into_bytes(),b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R {page} >>").into_bytes(),stream("",contents)];
    objects.extend(extra);
    assemble_trailer(&objects, trailer)
}

pub fn outline_pdf() -> Vec<u8> {
    outline_pdf_with_title("Bab 3 terotasi")
}
pub fn long_outline_pdf() -> Vec<u8> {
    outline_pdf_with_title(
        "Bab III identifikasi kasus dan pemetaan pengetahuan dalam sistem informasi spasial serta pembahasan hasil penelitian",
    )
}
fn outline_pdf_with_title(third_title: &str) -> Vec<u8> {
    let objects=vec![
        b"<< /Type /Catalog /Pages 2 0 R /Outlines 10 0 R /Names << /Dests 17 0 R >> >>".to_vec(),
        b"<< /Type /Pages /Count 3 /Kids [4 0 R 6 0 R 8 0 R] >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>".to_vec(),
        stream("",b"BT /F1 18 Tf 20 380 Td (CHAPTER ONE) Tj ET"),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] /Resources << /Font << /F1 3 0 R >> >> /Contents 7 0 R >>".to_vec(),
        stream("",b"BT /F1 18 Tf 20 380 Td (SECTION TWO) Tj ET"),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] /CropBox [20 30 280 390] /Rotate 90 /Resources << /Font << /F1 3 0 R >> >> /Contents 9 0 R >>".to_vec(),
        stream("",b"BT /F1 18 Tf 30 350 Td (CHAPTER THREE) Tj ET"),
        b"<< /Type /Outlines /First 11 0 R /Last 15 0 R /Count 6 >>".to_vec(),
        b"<< /Title (Bab 1) /Parent 10 0 R /Next 14 0 R /Dest [4 0 R /Fit] /First 12 0 R /Last 13 0 R /Count 2 >>".to_vec(),
        b"<< /Title (Subbab bernama) /Parent 11 0 R /Next 13 0 R /Dest (section) >>".to_vec(),
        b"<< /Title (Tautan eksternal) /Parent 11 0 R /Prev 12 0 R /A << /S /URI /URI (https://example.invalid) >> >>".to_vec(),
        format!("<< /Title ({third_title}) /Parent 10 0 R /Prev 11 0 R /Next 15 0 R /Dest [8 0 R /XYZ 30 350 2] >>").into_bytes(),
        b"<< /Title (Kelompok) /Parent 10 0 R /Prev 14 0 R /First 16 0 R /Last 16 0 R /Count 1 >>".to_vec(),
        b"<< /Title <FEFF004200610062002000D800DF> /Parent 15 0 R /Dest [6 0 R /FitH 300] >>".to_vec(),
        b"<< /Names [(section) [6 0 R /XYZ 20 200 null]] >>".to_vec(),
    ];
    assemble(&objects)
}
pub fn print_flags_pdf() -> Vec<u8> {
    let objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] /Annots [4 0 R 5 0 R] >>".to_vec(),
        b"<< /Type /Annot /Subtype /Stamp /Rect [20 20 100 60] /F 0 /AP << /N 6 0 R >> >>".to_vec(),
        b"<< /Type /Annot /Subtype /Stamp /Rect [150 20 230 60] /F 4 /AP << /N 7 0 R >> >>"
            .to_vec(),
        stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 80 40]",
            b"1 0 0 rg 0 0 80 40 re f",
        ),
        stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 80 40]",
            b"0 0 1 rg 0 0 80 40 re f",
        ),
    ];
    assemble(&objects)
}

pub fn large_outline_pdf(count: usize) -> Vec<u8> {
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] >>".to_vec(),
        format!(
            "<< /Type /Outlines /First 5 0 R /Last {} 0 R /Count {count} >>",
            4 + count
        )
        .into_bytes(),
    ];
    for i in 0..count {
        let next = if i + 1 < count {
            format!("/Next {} 0 R", i + 6)
        } else {
            String::new()
        };
        objects.push(
            format!("<< /Title (Item {i}) /Parent 4 0 R /Dest [3 0 R /Fit] {next} >>").into_bytes(),
        );
    }
    assemble(&objects)
}
