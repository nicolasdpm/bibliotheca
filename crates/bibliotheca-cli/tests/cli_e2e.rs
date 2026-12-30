//! Testes de integração ponta a ponta do binário CLI `bibliotheca`.

use std::process::Command;

use lopdf::{content::Content, content::Operation, dictionary, Document, Object, Stream};
use tempfile::tempdir;

fn make_pdf(path: &std::path::Path, body: &str) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let mut ops = vec![
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec!["F1".into(), 12.into()]),
        Operation::new("Td", vec![48.into(), 740.into()]),
    ];
    for (i, line) in body.lines().enumerate() {
        if i > 0 {
            ops.push(Operation::new("Td", vec![0.into(), (-16).into()]));
        }
        ops.push(Operation::new("Tj", vec![Object::string_literal(line)]));
    }
    ops.push(Operation::new("ET", vec![]));
    let content = Content { operations: ops };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Contents" => content_id,
        "Resources" => resources_id,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.compress();
    doc.save(path).unwrap();
}

#[test]
fn cli_expandir_caetano_json() {
    let bin = env!("CARGO_BIN_EXE_bibliotheca");
    let out = Command::new(bin)
        .args(["expandir", "Caetano De Ente", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["canonical_author"], "Tomás de Vio Caetano");
    assert_eq!(json["work_terms"], "De Ente");
}

#[test]
fn cli_inspecionar_metadados_organizar_e_exportar() {
    let bin = env!("CARGO_BIN_EXE_bibliotheca");
    let dir = tempdir().unwrap();
    let pdf = dir.path().join("cajetanus_in_summam_tom_I_1540.pdf");
    make_pdf(
        &pdf,
        "Thomas de Vio Cajetanus\nCommentaria in Summam Theologiae",
    );

    // 1. Inspecionar
    let ins = Command::new(bin)
        .args(["inspecionar", &pdf.to_string_lossy(), "--json"])
        .output()
        .unwrap();
    assert!(ins.status.success());
    let rep: serde_json::Value = serde_json::from_slice(&ins.stdout).unwrap();
    assert_eq!(rep["page_count"], 1);

    // 2. Atualizar metadados
    let meta = Command::new(bin)
        .args([
            "metadados",
            &pdf.to_string_lossy(),
            "--titulo",
            "In Summam Theologiae - T01",
            "--autor",
            "Tomás de Vio Caetano",
            "--assunto",
            "Tomismo",
        ])
        .output()
        .unwrap();
    assert!(meta.status.success());

    // 3. Re-inspecionar para confirmar round-trip
    let ins2 = Command::new(bin)
        .args(["inspecionar", &pdf.to_string_lossy(), "--json"])
        .output()
        .unwrap();
    let rep2: serde_json::Value = serde_json::from_slice(&ins2.stdout).unwrap();
    assert_eq!(rep2["metadata"]["title"], "In Summam Theologiae - T01");
    assert_eq!(rep2["metadata"]["author"], "Tomás de Vio Caetano");

    // 4. Organizar em dry-run (não altera disco!)
    let org = Command::new(bin)
        .args(["organizar", &dir.path().to_string_lossy(), "--json"])
        .output()
        .unwrap();
    assert!(org.status.success());
    let plan: serde_json::Value = serde_json::from_slice(&org.stdout).unwrap();
    assert_eq!(plan["actionable_count"], 1);
    assert!(pdf.exists());

    // 5. Exportar BibTeX
    let bib = dir.path().join("catalogo.bib");
    let exp = Command::new(bin)
        .args([
            "exportar",
            &dir.path().to_string_lossy(),
            "--formato",
            "bibtex",
            "--saida",
            &bib.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(exp.status.success());
    let bib_txt = std::fs::read_to_string(&bib).unwrap();
    assert!(bib_txt.contains("@book{"));
    assert!(bib_txt.contains("Caetano"));
}
