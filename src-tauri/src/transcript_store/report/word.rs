use super::{
    charts::Chart,
    paper::{Row, Text},
};
use std::{fmt::Write, fs, process::Command};
pub(super) fn docx(rows: &[Row]) -> Result<Vec<u8>, String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let base = tmp.path();
    let write =
        |path: &str, data: &str| fs::write(base.join(path), data).map_err(|e| e.to_string());
    for dir in ["_rels", "word/_rels"] {
        fs::create_dir_all(base.join(dir)).map_err(|e| e.to_string())?;
    }
    write(
        "[Content_Types].xml",
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/footer.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#,
    )?;
    write(
        "_rels/.rels",
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
    )?;
    let mut links = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer.xml"/>"#,
    );
    let body = document(rows, base, &mut links)?;
    links.push_str("</Relationships>");
    write("word/_rels/document.xml.rels", &links)?;
    write("word/styles.xml", STYLES)?;
    write("word/footer.xml", FOOTER)?;
    write("word/document.xml", &body)?;
    let zipped = Command::new("/usr/bin/zip")
        .current_dir(base)
        .env_remove("ZIPOPT")
        .args([
            "-q",
            "-X",
            "-r",
            "report.zip",
            "[Content_Types].xml",
            "_rels",
            "word",
        ])
        .status()
        .map_err(|e| e.to_string())?;
    if !zipped.success() {
        return Err("Word 문서 묶기에 실패했습니다.".into());
    }
    fs::read(base.join("report.zip")).map_err(|e| e.to_string())
}

const STYLES: &str = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr><w:rPr><w:rFonts w:ascii="Apple SD Gothic Neo" w:hAnsi="Apple SD Gothic Neo" w:eastAsia="Apple SD Gothic Neo"/><w:sz w:val="22"/><w:lang w:eastAsia="ko-KR"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Caption"><w:name w:val="Caption"/><w:basedOn w:val="Normal"/></w:style>
</w:styles>"#;
const FOOTER: &str = r#"<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:pPr><w:pBdr><w:top w:val="single" w:sz="5" w:space="7" w:color="CCD9E5"/></w:pBdr><w:tabs><w:tab w:val="right" w:pos="10130"/></w:tabs></w:pPr><w:r><w:rPr><w:b/><w:color w:val="172D4A"/><w:sz w:val="20"/></w:rPr><w:t>Malimana</w:t><w:tab/></w:r><w:fldSimple w:instr="PAGE"/><w:r><w:t xml:space="preserve">   /   </w:t></w:r><w:fldSimple w:instr="NUMPAGES"/></w:p></w:ftr>"#;

#[cfg(target_os = "macos")]
fn chart_image(chart: &Chart, path: &std::path::Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        fn malimana_chart_png(
            bytes: *const u8,
            length: usize,
            path: *const std::ffi::c_char,
        ) -> bool;
    }
    let bytes = serde_json::to_vec(chart).map_err(|err| err.to_string())?;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // The renderer is synchronous and creates a single file in the DOCX temp directory.
    if !unsafe { malimana_chart_png(bytes.as_ptr(), bytes.len(), name.as_ptr()) } {
        return Err("Word 문서의 그래프를 만들지 못했습니다.".into());
    }
    Ok(())
}

fn xml_text(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            (!c.is_control() || matches!(c, '\t' | '\n')) && !matches!(c, '\u{fffe}' | '\u{ffff}')
        })
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn chart_paragraph(out: &mut String, id: usize, chart: &Chart) {
    const EMU: u32 = 12700;
    let width = 507 * EMU;
    let height = u32::from(chart.height) * EMU;
    let description = xml_text(&chart.description()).replace('"', "&quot;");
    write!(out, r#"<w:p><w:pPr><w:spacing w:before="120" w:after="60" w:line="240" w:lineRule="auto"/></w:pPr>
<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
<wp:extent cx="{width}" cy="{height}"/><wp:docPr id="{id}" name="그래프 {id}" descr="{description}"/>
<a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
<a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
<pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
<pic:nvPicPr><pic:cNvPr id="{id}" name="chart{id}.png"/><pic:cNvPicPr/></pic:nvPicPr>
<pic:blipFill><a:blip r:embed="chart{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{width}" cy="{height}"/></a:xfrm>
<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>
</wp:inline></w:drawing></w:r></w:p>"#).unwrap();
}

fn paragraph(out: &mut String, r: &Row, part: &Text, column: usize) {
    let style = if r.style.is_empty() || column > 0 {
        "Normal"
    } else {
        r.style
    };
    let next = if r.keep { "<w:keepNext/>" } else { "" };
    let before = if r.group.is_empty() { r.before * 20 } else { 0 };
    let line_height = u16::from(part.size) * if r.group.is_empty() { 29 } else { 27 };
    let bold = if part.bold { "<w:b/>" } else { "" };
    let value = xml_text(&part.text).replace('\n', r#"</w:t><w:br/><w:t xml:space="preserve">"#);
    write!(out,r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{next}<w:spacing w:before="{}" w:after="{}" w:line="{}" w:lineRule="atLeast"/></w:pPr><w:r><w:rPr>{bold}<w:color w:val="{}"/><w:sz w:val="{}"/></w:rPr><w:t xml:space="preserve">{value}</w:t></w:r></w:p>"#,before,r.after*20,line_height,part.color,part.size*2).unwrap();
}
// Estimate the height of each column independently. Very narrow columns with
// long unbroken names and manually entered line breaks must be allowed to flow.
fn fits_one_page(row: &Row) -> bool {
    row.cells.iter().enumerate().all(|(index, cell)| {
        let width =
            usize::from(cell.width - 2 * row.side_pad - if index == 0 { row.inset } else { 0 });
        let mut height = usize::from(row.pad * 2);
        for part in &cell.lines {
            let size = usize::from(part.size);
            let capacity = (width / size).max(1);
            for line in part.text.split('\n') {
                height += line.chars().count().max(1).div_ceil(capacity) * size * 3 / 2;
                if height > 620 {
                    return false;
                }
            }
        }
        true
    })
}

fn document(rows: &[Row], base: &std::path::Path, links: &mut String) -> Result<String, String> {
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>"#,
    );
    let mut group = "";
    #[cfg(target_os = "macos")]
    let mut chart_id = 0;
    for r in rows {
        if group != r.group || r.header {
            if !group.is_empty() {
                xml.push_str("</w:tbl>");
            }
            group = r.group;
            if !group.is_empty() {
                if r.before > 0 {
                    // Word merges adjacent tables unless a paragraph separates them.
                    write!(xml, r#"<w:p><w:pPr><w:keepNext/><w:spacing w:before="0" w:after="0" w:line="{}" w:lineRule="exact"/></w:pPr></w:p>"#,r.before*20).unwrap();
                }
                xml.push_str(r#"<w:tbl><w:tblPr><w:tblW w:w="10140" w:type="dxa"/><w:jc w:val="center"/><w:tblBorders><w:bottom w:val="single" w:sz="5" w:color="CBD8E5"/><w:insideH w:val="single" w:sz="4" w:color="CBD8E5"/></w:tblBorders><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid>"#);
                for c in &r.cells {
                    write!(xml, r#"<w:gridCol w:w="{}"/>"#, c.width * 20).unwrap();
                }
                xml.push_str("</w:tblGrid>");
            }
        }
        if let Some(chart) = &r.chart {
            #[cfg(target_os = "macos")]
            {
                chart_id += 1;
                fs::create_dir_all(base.join("word/media")).map_err(|e| e.to_string())?;
                let path = format!("media/chart{chart_id}.png");
                chart_image(chart, &base.join("word").join(&path))?;
                write!(links, r#"<Relationship Id="chart{chart_id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="{path}"/>"#).unwrap();
                chart_paragraph(&mut xml, chart_id, chart);
            }
            continue;
        }
        if group.is_empty() {
            paragraph(&mut xml, r, &r.cells[0].lines[0], 0);
            continue;
        }
        xml.push_str("<w:tr><w:trPr>");
        if fits_one_page(r) {
            xml.push_str("<w:cantSplit/>");
        }
        if r.header {
            xml.push_str("<w:tblHeader/>");
        }
        xml.push_str("</w:trPr>");
        for (index, c) in r.cells.iter().enumerate() {
            let right = r.side_pad * 20;
            let left = right + if index == 0 { r.inset * 20 } else { 0 };
            let pad = r.pad * 20;
            // Word adds font leading inside the cells. Match the PDF's visual inset.
            let vertical = pad.saturating_sub(20);
            let align = if r.align_top { "top" } else { "center" };
            write!(
                xml,
                r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/>"#,
                c.width * 20
            )
            .unwrap();
            if index == 0 && !r.stripe.is_empty() {
                write!(
                    xml,
                    r#"<w:tcBorders><w:left w:val="single" w:sz="20" w:color="{}"/></w:tcBorders>"#,
                    r.stripe
                )
                .unwrap();
            }
            write!(xml,r#"<w:shd w:val="clear" w:fill="{}"/><w:tcMar><w:top w:w="{vertical}" w:type="dxa"/><w:left w:w="{left}" w:type="dxa"/><w:bottom w:w="{vertical}" w:type="dxa"/><w:right w:w="{right}" w:type="dxa"/></w:tcMar><w:vAlign w:val="{align}"/></w:tcPr>"#,r.fill).unwrap();
            for part in &c.lines {
                paragraph(&mut xml, r, part, index);
            }
            xml.push_str("</w:tc>");
        }
        xml.push_str("</w:tr>");
    }
    if !group.is_empty() {
        xml.push_str("</w:tbl>");
    }
    xml.push_str(r#"<w:sectPr><w:footerReference w:type="default" r:id="rId2"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="850" w:bottom="1200" w:left="883" w:right="883" w:header="600" w:footer="600" w:gutter="0"/></w:sectPr></w:body></w:document>"#);
    Ok(xml)
}
