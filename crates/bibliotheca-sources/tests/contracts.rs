//! Testes de contrato HTTP (`wiremock`) para todos os conectores e downloader concorrente.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use bibliotheca_core::pdf_forensics::PdfClassification;
use bibliotheca_sources::aggregator::deduplicate_and_rank;
use bibliotheca_sources::downloader::{BatchDownloader, DownloadTask};
use bibliotheca_sources::models::{DownloadMode, SearchCandidate, SourceKind};
use bibliotheca_sources::sources::{
    crossref, gallica, google_books, heritage, internet_archive, mdz,
};
use lopdf::dictionary;
use tempfile::tempdir;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn make_minimal_pdf() -> Vec<u8> {
    let mut doc = lopdf::Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(lopdf::Stream::new(dictionary! {}, b"".to_vec()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Contents" => content_id,
    });
    doc.objects.insert(
        pages_id,
        lopdf::Object::Dictionary(dictionary! {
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
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[tokio::test]
async fn internet_archive_search_e_metadata_melhor_pdf() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/advancedsearch.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "response": {
                "docs": [{
                    "identifier": "cajetanus_summa_1540",
                    "title": "Commentaria in Summam Theologiae Tom. I",
                    "creator": "Thomas de Vio Cajetanus",
                    "year": 1540,
                    "language": "lat",
                    "publisher": "Lugduni",
                    "imagecount": 480
                }]
            }
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/metadata/cajetanus_summa_1540"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "files": [
                { "name": "stub.pdf", "format": "Image PDF", "size": "1200" },
                { "name": "cajetanus_full.pdf", "format": "Text PDF", "size": "45000000" }
            ]
        })))
        .mount(&server)
        .await;

    let cli = reqwest::Client::new();
    let res = internet_archive::search_with_base(&cli, &server.uri(), "Cajetanus", 10)
        .await
        .unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].year, Some(1540));
    assert_eq!(res[0].division.tomus, Some(1));
    assert_eq!(res[0].download_mode, DownloadMode::DiretoLote);

    let best = internet_archive::resolve_best_pdf_url_with_base(
        &cli,
        &server.uri(),
        "cajetanus_summa_1540",
    )
    .await
    .unwrap();
    assert!(best.unwrap().ends_with("cajetanus_full.pdf"));
}

#[tokio::test]
async fn gallica_sru_xml_parser() {
    let server = MockServer::start().await;
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<srw:searchRetrieveResponse xmlns:srw="http://www.loc.gov/zing/srw/" xmlns:oai_dc="http://www.openarchives.org/OAI/2.0/oai_dc/" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <srw:records>
    <srw:record>
      <srw:recordData>
        <oai_dc:dc>
          <dc:title>Opera Omnia Tomus II</dc:title>
          <dc:creator>Franciscus Suarez</dc:creator>
          <dc:date>1856</dc:date>
          <dc:language>lat</dc:language>
          <dc:publisher>Vivès</dc:publisher>
          <dc:identifier>https://gallica.bnf.fr/ark:/12148/bpt6k123456z</dc:identifier>
        </oai_dc:dc>
      </srw:recordData>
    </srw:record>
  </srw:records>
</srw:searchRetrieveResponse>"#;

    Mock::given(method("GET"))
        .and(path("/SRU"))
        .respond_with(ResponseTemplate::new(200).set_body_string(xml))
        .mount(&server)
        .await;

    let cli = reqwest::Client::new();
    let res = gallica::search_with_base(&cli, &server.uri(), "Suarez", 10)
        .await
        .unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].source, SourceKind::Gallica);
    assert_eq!(res[0].division.tomus, Some(2));
    assert!(res[0]
        .pdf_url
        .as_deref()
        .unwrap()
        .ends_with("ark:/12148/bpt6k123456z.pdf"));
}

#[tokio::test]
async fn mdz_e_google_books_e_open_library_e_byok() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/iiif/search/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "items": [{
                "id": "bsb10123456",
                "title": "De Nominum Analogia",
                "authors": ["Thomas de Vio"],
                "publicationDate": "1506",
                "publicationPlaces": ["Venetiis"],
                "languages": ["lat"]
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/books/v1/volumes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "items": [{
                "id": "ABC123DEF456",
                "volumeInfo": {
                    "title": "Theologia Platonica",
                    "authors": ["Marsilio Ficino"],
                    "publishedDate": "1559",
                    "language": "la",
                    "pageCount": 400
                },
                "accessInfo": {
                    "accessViewStatus": "FULL_PUBLIC_DOMAIN",
                    "publicDomain": true,
                    "pdf": { "isAvailable": true }
                }
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/search.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "docs": [{
                "key": "/works/OL1W",
                "title": "Disputationes Metaphysicae",
                "author_name": ["Francisco Suárez"],
                "first_publish_year": 1597,
                "ebook_access": "public",
                "public_scan_b": true,
                "ia": ["disputationes_1597"]
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/record/v2/search.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "items": [{
                "id": "/99/eu1",
                "title": ["Summa Theologiae"],
                "dcCreator": ["Thomas Aquinas"],
                "year": ["1495"],
                "edmIsShownBy": ["https://example.org/summa.pdf"]
            }]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v2/items"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "docs": [{
                "id": "dpla1",
                "isShownAt": "https://dp.la/item/dpla1",
                "sourceResource": {
                    "title": ["De Ente et Essentia"],
                    "creator": ["Thomas Aquinas"],
                    "date": { "displayDate": "1520" }
                }
            }]
        })))
        .mount(&server)
        .await;

    let cli = reqwest::Client::new();
    let mdz_err = mdz::search_with_base(&cli, &server.uri(), "Cajetan", 5).await;
    assert!(
        mdz_err.is_err(),
        "esperado erro propagado quando o endpoint retorna 404"
    );

    let gb_res = google_books::search_with_base(&cli, &server.uri(), "Ficino", 5, None)
        .await
        .unwrap();
    assert_eq!(gb_res.len(), 1);
    assert_eq!(gb_res[0].download_mode, DownloadMode::AssistidoNavegador);

    let ol_res = crossref::search_open_library_with_base(&cli, &server.uri(), "Suarez", 5)
        .await
        .unwrap();
    assert_eq!(ol_res.len(), 1);
    assert_eq!(ol_res[0].download_mode, DownloadMode::DiretoLote);

    assert!(
        heritage::search_europeana_with_base(&cli, &server.uri(), "Aquinas", 5, None)
            .await
            .is_err()
    );
    let eu_res =
        heritage::search_europeana_with_base(&cli, &server.uri(), "Aquinas", 5, Some("demo-key"))
            .await
            .unwrap();
    assert_eq!(eu_res.len(), 1);

    assert!(
        heritage::search_dpla_with_base(&cli, &server.uri(), "Aquinas", 5, None)
            .await
            .is_err()
    );
    let dpla_res =
        heritage::search_dpla_with_base(&cli, &server.uri(), "Aquinas", 5, Some("demo-key"))
            .await
            .unwrap();
    assert_eq!(dpla_res.len(), 1);
}

#[tokio::test]
async fn downloader_suporta_retomada_http_206_range() {
    let server = MockServer::start().await;
    let pdf_bytes = make_minimal_pdf();
    let split_at = pdf_bytes.len() / 2;
    let rest = pdf_bytes[split_at..].to_vec();
    let total = pdf_bytes.len();

    Mock::given(method("GET"))
        .and(path("/livro.pdf"))
        .and(header("range", format!("bytes={split_at}-").as_str()))
        .respond_with(
            ResponseTemplate::new(206)
                .insert_header(
                    "content-range",
                    format!("bytes {split_at}-{}/{total}", total - 1),
                )
                .set_body_bytes(rest),
        )
        .mount(&server)
        .await;

    let dir = tempdir().unwrap();
    let dst = dir.path().join("livro.pdf");
    let part = dir.path().join("livro.pdf.part");
    std::fs::write(&part, &pdf_bytes[..split_at]).unwrap();

    let dl = BatchDownloader::new(reqwest::Client::new(), 2, 1).allow_local_hosts_for_tests();
    let audit = dl
        .download_one(
            DownloadTask {
                id: "t1".into(),
                label: "Teste Range".into(),
                url: format!("{}/livro.pdf", server.uri()),
                destination: dst.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
            },
            None,
        )
        .await
        .unwrap();

    assert!(dst.exists());
    assert!(!part.exists());
    assert_eq!(audit.page_count, 1);
    assert_ne!(audit.classification, PdfClassification::Corrompido);
}

#[test]
fn deduplicacao_preserva_melhor_modo_e_links_alternativos() {
    let a = SearchCandidate {
        source: SourceKind::InternetArchive,
        source_id: "ia:1".into(),
        title: "Opera Omnia".into(),
        authors: vec!["Marsilio Ficino".into()],
        year: Some(1576),
        edition_or_place: None,
        language: Some("la".into()),
        page_count: Some(900),
        division: Default::default(),
        download_mode: DownloadMode::DiretoLote,
        pdf_url: Some("https://archive.org/download/1/1.pdf".into()),
        viewer_url: Some("https://archive.org/details/1".into()),
        public_domain: true,
        confidence_score: 0.9,
        alternate_links: Vec::new(),
    };
    let b = SearchCandidate {
        source: SourceKind::GoogleBooks,
        source_id: "gb:1".into(),
        title: "Opera Omnia".into(),
        authors: vec!["Marsilio Ficino".into()],
        year: Some(1576),
        edition_or_place: None,
        language: Some("la".into()),
        page_count: Some(900),
        division: Default::default(),
        download_mode: DownloadMode::AssistidoNavegador,
        pdf_url: None,
        viewer_url: Some("https://books.google.com/books?id=1".into()),
        public_domain: true,
        confidence_score: 0.85,
        alternate_links: Vec::new(),
    };

    let out = deduplicate_and_rank(vec![b, a]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].source, SourceKind::InternetArchive);
    assert_eq!(
        out[0].alternate_links,
        vec!["https://books.google.com/books?id=1"]
    );
}

/// Teste real de rede (`cargo test --workspace -- --ignored`).
#[tokio::test]
#[ignore = "Requer acesso à internet (busca real em acervos públicos)"]
async fn busca_real_caetano_em_acervos_publicos() {
    let client = bibliotheca_sources::build_http_client(25);
    let opts = bibliotheca_sources::SearchOptions {
        sources: vec![
            SourceKind::InternetArchive,
            SourceKind::Gallica,
            SourceKind::OpenLibrary,
        ],
        limit_per_source: 5,
        ..Default::default()
    };
    let res = bibliotheca_sources::search_all(
        &client,
        "Caetano",
        &["Cajetanus".into(), "Thomas de Vio".into()],
        &opts,
    )
    .await;
    assert!(
        !res.candidates.is_empty(),
        "Esperava ao menos 1 resultado real para Cajetanus/Thomas de Vio"
    );
}

#[tokio::test]
async fn prdl_e_hathitrust_geram_referencias_validas() {
    let cli = reqwest::Client::new();
    let p = crossref::search_prdl(&cli, "Francisco Suarez", 5)
        .await
        .unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].download_mode, DownloadMode::ReferenciaCruzada);
    assert!(p[0].viewer_url.as_deref().unwrap().contains("prdl.org"));

    let h = crossref::search_hathitrust(&cli, "Cajetanus", 5)
        .await
        .unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].download_mode, DownloadMode::ReferenciaCruzada);
    assert!(h[0]
        .viewer_url
        .as_deref()
        .unwrap()
        .contains("hathitrust.org"));
}

#[tokio::test]
async fn downloader_200_ok_e_cancelamento() {
    let server = MockServer::start().await;
    let pdf_bytes = make_minimal_pdf();
    Mock::given(method("GET"))
        .and(path("/novo.pdf"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(pdf_bytes))
        .mount(&server)
        .await;

    let dir = tempdir().unwrap();
    let dst = dir.path().join("novo.pdf");
    let dl = BatchDownloader::new(reqwest::Client::new(), 2, 1).allow_local_hosts_for_tests();

    let audit = dl
        .download_one(
            DownloadTask {
                id: "ok1".into(),
                label: "Novo".into(),
                url: format!("{}/novo.pdf", server.uri()),
                destination: dst.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(audit.page_count, 1);
    assert!(dst.exists());

    let cancel_flag = Arc::new(AtomicBool::new(true));
    let err = dl
        .download_one(
            DownloadTask {
                id: "c1".into(),
                label: "Cancelado".into(),
                url: format!("{}/novo.pdf", server.uri()),
                destination: dir.path().join("cancelado.pdf"),
                cancel: cancel_flag,
            },
            None,
        )
        .await;
    assert!(err.is_err());
}

#[tokio::test]
async fn novas_fontes_erara_hal_openalex_zenodo_wikisource_e_mdz_ia() {
    let server = MockServer::start().await;

    // 1. e-rara SRU MODS XML
    let erara_xml = r#"<srw:searchRetrieveResponse xmlns:srw="http://www.loc.gov/zing/srw/">
  <srw:records><srw:record>
    <srw:recordData><mods xmlns="http://www.loc.gov/mods/v3">
      <titleInfo><title>De triplici vita</title></titleInfo>
      <name><displayForm>Ficinus, Marsilius</displayForm></name>
      <originInfo>
        <place><placeTerm type="text">[Basel]</placeTerm></place>
        <dateIssued keyDate="yes">1497</dateIssued>
      </originInfo>
      <language><languageTerm>lat</languageTerm></language>
      <identifier type="doi">10.3931/e-rara-68641</identifier>
    </mods></srw:recordData>
    <srw:extraRecordData xmlns:vl="http://visuallibrary.net/vl">
      <vl:id>18514438</vl:id>
      <vl:prefix>zuz</vl:prefix>
    </srw:extraRecordData>
  </srw:record></srw:records>
</srw:searchRetrieveResponse>"#;
    Mock::given(method("GET"))
        .and(path("/sru"))
        .respond_with(ResponseTemplate::new(200).set_body_string(erara_xml))
        .mount(&server)
        .await;

    // 2. HAL JSON
    Mock::given(method("GET"))
        .and(path("/search/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "response": {
                "docs": [{
                    "docid": "4326846",
                    "title_s": ["Ficino and Neoplatonism"],
                    "authFullName_s": ["Jean Dupont"],
                    "producedDateY_i": 2022,
                    "fileMain_s": "https://hal.science/hal-4326846/document.pdf",
                    "uri_s": "https://hal.science/hal-4326846",
                    "language_s": ["en"]
                }]
            }
        })))
        .mount(&server)
        .await;

    // 3. OpenAlex JSON
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "results": [{
                "id": "https://openalex.org/W12345",
                "title": "Thomas Aquinas on Being and Essence",
                "publication_year": 2020,
                "language": "en",
                "authorships": [{ "author": { "display_name": "Maria Silva" } }],
                "best_oa_location": {
                    "pdf_url": "https://example.org/aquinas.pdf",
                    "landing_page_url": "https://example.org/aquinas"
                }
            }]
        })))
        .mount(&server)
        .await;

    // 4. Zenodo JSON
    Mock::given(method("GET"))
        .and(path("/api/records"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "hits": {
                "hits": [{
                    "id": 999111,
                    "doi_url": "https://doi.org/10.5281/zenodo.999111",
                    "metadata": {
                        "title": "Disputationes Metaphysicae - Tomus I",
                        "publication_date": "1866-01-01",
                        "creators": [{ "name": "Franciscus Suarez" }],
                        "language": "lat"
                    },
                    "files": [{
                        "key": "suarez_t1.pdf",
                        "size": 500000,
                        "links": { "self": "https://zenodo.org/api/records/999111/files/suarez_t1.pdf/content" }
                    }],
                    "links": { "self_html": "https://zenodo.org/records/999111" }
                }]
            }
        })))
        .mount(&server)
        .await;

    // 5. Wikisource JSON
    Mock::given(method("GET"))
        .and(path("/w/api.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "query": {
                "search": [{ "pageid": 42, "title": "De ente et essentia", "size": 5000 }]
            }
        })))
        .mount(&server)
        .await;

    // 6. MDZ via Internet Archive JSON
    Mock::given(method("GET"))
        .and(path("/advancedsearch.php"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "response": {
                "docs": [{
                    "identifier": "bsb10123456",
                    "title": "Commentaria in Summam",
                    "creator": "Cajetanus",
                    "year": 1570,
                    "language": "lat",
                    "imagecount": 400
                }]
            }
        })))
        .mount(&server)
        .await;

    let cli = reqwest::Client::new();
    let er =
        bibliotheca_sources::sources::e_rara::search_with_base(&cli, &server.uri(), "Ficinus", 5)
            .await
            .unwrap();
    assert_eq!(er.len(), 1);
    assert_eq!(
        er[0].pdf_url.as_deref(),
        Some(format!("{}/download/pdf/18514438", server.uri()).as_str())
    );
    assert_eq!(er[0].year, Some(1497));

    let ha = bibliotheca_sources::sources::hal::search_with_base(&cli, &server.uri(), "Ficino", 5)
        .await
        .unwrap();
    assert_eq!(ha.len(), 1);
    assert_eq!(ha[0].download_mode, DownloadMode::DiretoLote);

    let oa =
        bibliotheca_sources::sources::openalex::search_with_base(&cli, &server.uri(), "Aquinas", 5)
            .await
            .unwrap();
    assert_eq!(oa.len(), 1);
    assert_eq!(oa[0].download_mode, DownloadMode::DiretoLote);

    let zn =
        bibliotheca_sources::sources::zenodo::search_with_base(&cli, &server.uri(), "Suarez", 5)
            .await
            .unwrap();
    assert_eq!(zn.len(), 1);
    assert_eq!(zn[0].download_mode, DownloadMode::DiretoLote);
    assert_eq!(zn[0].division.tomus, Some(1));

    let ws = bibliotheca_sources::sources::wikisource::search_lang_with_base(
        &cli,
        &server.uri(),
        "la",
        "Aquinas",
        5,
    )
    .await
    .unwrap();
    assert_eq!(ws.len(), 1);
    assert!(ws[0]
        .pdf_url
        .as_deref()
        .unwrap()
        .contains("ws-export.wmcloud.org"));

    let mdz_hits = mdz::search_with_base(&cli, &server.uri(), "Cajetanus", 5)
        .await
        .unwrap();
    assert_eq!(mdz_hits.len(), 1);
    assert_eq!(mdz_hits[0].source_id, "mdz:ia:bsb10123456");
    assert_eq!(mdz_hits[0].download_mode, DownloadMode::DiretoLote);
}

#[tokio::test]
async fn gallica_403_degrada_para_referencia_sem_erro() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/SRU"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let cli = reqwest::Client::new();
    let res = gallica::search_with_base(&cli, &server.uri(), "Ficino", 5)
        .await
        .unwrap();
    assert_eq!(res.len(), 1);
    assert_eq!(res[0].download_mode, DownloadMode::ReferenciaCruzada);
}

#[test]
fn deduplicacao_unifica_ia_e_open_library_e_ranqueia_relevancia() {
    let ia_cand = SearchCandidate {
        source: SourceKind::InternetArchive,
        source_id: "ia:ficino_opera_1576".into(),
        title: "Marsilii Ficini Opera Omnia".into(),
        authors: vec!["Marsilius Ficinus".into()],
        year: Some(1576),
        edition_or_place: Some("Basileae".into()),
        language: Some("la".into()),
        page_count: Some(1200),
        division: Default::default(),
        download_mode: DownloadMode::DiretoLote,
        pdf_url: Some(
            "https://archive.org/download/ficino_opera_1576/ficino_opera_1576.pdf".into(),
        ),
        viewer_url: Some("https://archive.org/details/ficino_opera_1576".into()),
        public_domain: true,
        confidence_score: 0.9,
        alternate_links: Vec::new(),
    };
    let ol_dup = SearchCandidate {
        source: SourceKind::OpenLibrary,
        source_id: "ol:/works/OL999".into(),
        title: "Opera omnia (alt title)".into(),
        authors: vec!["Ficino".into()],
        year: Some(1576),
        edition_or_place: None,
        language: Some("lat".into()),
        page_count: None,
        division: Default::default(),
        download_mode: DownloadMode::DiretoLote,
        pdf_url: Some(
            "https://archive.org/download/ficino_opera_1576/ficino_opera_1576.pdf".into(),
        ),
        viewer_url: Some("https://openlibrary.org/works/OL999".into()),
        public_domain: true,
        confidence_score: 0.7,
        alternate_links: Vec::new(),
    };
    let noise = SearchCandidate {
        source: SourceKind::InternetArchive,
        source_id: "ia:random_cookbook".into(),
        title: "Recipes of Tuscany".into(),
        authors: vec!["John Chef".into()],
        year: Some(2015),
        edition_or_place: None,
        language: Some("en".into()),
        page_count: Some(8),
        division: Default::default(),
        download_mode: DownloadMode::DiretoLote,
        pdf_url: Some("https://archive.org/download/random_cookbook/random_cookbook.pdf".into()),
        viewer_url: Some("https://archive.org/details/random_cookbook".into()),
        public_domain: true,
        confidence_score: 0.5,
        alternate_links: Vec::new(),
    };

    let eng = bibliotheca_core::onomastics::OnomasticsEngine::embedded();
    let ex = eng.expand_query("Ficino Opera Omnia");
    let s_good = bibliotheca_sources::compute_relevance_score(&ia_cand, &ex);
    let s_noise = bibliotheca_sources::compute_relevance_score(&noise, &ex);
    assert!(
        s_good > s_noise + 0.5,
        "esperado bom ({s_good}) >> ruído ({s_noise})"
    );

    let dedup = deduplicate_and_rank(vec![ol_dup, ia_cand]);
    assert_eq!(dedup.len(), 1);
    assert_eq!(dedup[0].source, SourceKind::InternetArchive);
    assert!(dedup[0]
        .alternate_links
        .contains(&"https://openlibrary.org/works/OL999".to_string()));
}
