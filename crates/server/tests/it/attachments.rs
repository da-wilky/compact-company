use std::collections::BTreeMap;

use crate::common;

use axum::http::StatusCode;
use common::{
    Browser, TestApp, account, backdate_attachment, json as body, mirror_config, receipt, start,
    webdav,
};
use compact_company::{api::years, config::Config};
use serde_json::{Value, json};

fn last_year() -> i16 {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::get("Europe/Berlin").unwrap())
        .year()
        - 1
}

/// An owner of a small business with SKR 04 books from 1 January of `start`.
async fn books(app: &TestApp, start: i16) -> Browser {
    let mut owner = app.setup_owner().await;
    app.ready_to_issue(&mut owner).await;
    app.ok(
        &mut owner,
        "PUT",
        "/api/business",
        json!({
            "name": "Beispiel IT-Services", "street": "Hauptstraße 1", "postcode": "01067",
            "city": "Dresden", "tax_number": "201/123/45678", "taxation": "small_business"
        }),
    )
    .await;
    app.ok(
        &mut owner,
        "POST",
        "/api/books",
        json!({ "chart": "skr04", "start_date": format!("{start}-01-01") }),
    )
    .await;
    owner
}

async fn attach(
    app: &TestApp,
    owner: &mut Browser,
    path: &str,
    file: (&str, &[u8]),
    label: Option<&str>,
) -> (StatusCode, Value) {
    let mut parts = vec![("file", Some(file.0), file.1)];
    if let Some(label) = label {
        parts.push(("label", None, label.as_bytes()));
    }
    let response = app.multipart(owner, "POST", path, &parts).await;
    (response.status(), body(response).await)
}

async fn status(
    app: &TestApp,
    owner: &mut Browser,
    method: &str,
    path: &str,
) -> (StatusCode, Value) {
    let response = app.as_browser(owner, method, path, json!(null)).await;
    (response.status(), body(response).await)
}

async fn download(app: &TestApp, browser: &mut Browser, path: &str) -> Vec<u8> {
    let response = app.as_browser(browser, "GET", path, json!(null)).await;
    assert_eq!(response.status(), StatusCode::OK, "{path}");
    axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec()
}

async fn archive(app: &TestApp, owner: &mut Browser, year: i16) -> BTreeMap<String, Vec<u8>> {
    let bytes = download(app, owner, &format!("/api/years/{year}/archive")).await;
    years::unpack(&bytes).unwrap().into_iter().collect()
}

async fn audit_actions(app: &TestApp, subject: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT action FROM audit WHERE subject = ? ORDER BY id")
        .bind(subject)
        .fetch_all(&app.app.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_private_pc_keeps_its_invoice_and_a_memo_on_its_use() {
    let app = start(Config::default()).await;
    let last = last_year();
    let mut owner = books(&app, last).await;
    let item = app
        .ok(
            &mut owner,
            "POST",
            "/api/private-items",
            json!({ "name": "PC", "acquired": format!("{last}-02-01"), "cost": 120_000,
                    "life_years": 3, "shares": [{ "month": format!("{last}-02"), "percent": 40 }] }),
        )
        .await;
    let path = format!("/api/private-items/{}", item["id"]);
    let attachments = format!("{path}/attachments");

    let (code, error) = attach(
        &app,
        &mut owner,
        &attachments,
        ("rechnung.pdf", b"%PDF-1.7 invoice"),
        None,
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["fields"]["label"], "required", "{error}");
    let (code, error) = attach(
        &app,
        &mut owner,
        &attachments,
        ("notiz.txt", b"just text"),
        Some("Notiz"),
    )
    .await;
    assert_eq!(code, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["fields"]["file"], "invalid_format", "{error}");

    let (_, list) = attach(
        &app,
        &mut owner,
        &attachments,
        ("rechnung.pdf", b"%PDF-1.7 invoice"),
        Some("Rechnung"),
    )
    .await;
    let invoice = list[0]["id"].as_i64().unwrap();
    let (_, list) = attach(
        &app,
        &mut owner,
        &attachments,
        ("notiz.pdf", b"%PDF-1.7 wrong memo"),
        Some("Aktennotiz"),
    )
    .await;
    assert_eq!(list.as_array().unwrap().len(), 2);
    let (code, list) = status(
        &app,
        &mut owner,
        "DELETE",
        &format!("/api/attachments/{}", list[1]["id"]),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "nothing is booked yet: {list}");
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (_, list) = attach(
        &app,
        &mut owner,
        &attachments,
        ("aktennotiz.pdf", b"%PDF-1.7 memo"),
        Some("Aktennotiz zur Aufteilung der Nutzung"),
    )
    .await;
    let memo = list[1]["id"].as_i64().unwrap();
    for id in [invoice, memo] {
        backdate_attachment(&app, id, &format!("{last}-02-05")).await;
    }

    app.ok(
        &mut owner,
        "POST",
        "/api/assets/depreciation",
        json!({ "year": last }),
    )
    .await;
    let (code, error) = status(
        &app,
        &mut owner,
        "DELETE",
        &format!("/api/attachments/{memo}"),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(error["code"], "attachment_kept", "{error}");
    let (code, list) = attach(
        &app,
        &mut owner,
        &attachments,
        ("bestaetigung.pdf", b"%PDF-1.7 later proof"),
        Some("Bestätigung des Arbeitgebers"),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "a proof may come later: {list}");

    let response = app
        .multipart(
            &mut owner,
            "POST",
            &format!("/api/attachments/{memo}/replace"),
            &[(
                "file",
                Some("aktennotiz-2.pdf"),
                b"%PDF-1.7 memo, corrected",
            )],
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let list = body(response).await;
    let list = list.as_array().unwrap();
    let new = list.last().unwrap();
    assert_eq!(new["label"], "Aktennotiz zur Aufteilung der Nutzung");
    assert_eq!(new["replaces"], memo);
    let old = list.iter().find(|a| a["id"] == memo).unwrap();
    assert_eq!(old["replaced_by"], new["id"]);
    assert_eq!(
        download(&app, &mut owner, &format!("/api/attachments/{memo}/file")).await,
        b"%PDF-1.7 memo",
        "the old version stays"
    );
    let response = app
        .multipart(
            &mut owner,
            "POST",
            &format!("/api/attachments/{memo}/replace"),
            &[("file", Some("x.pdf"), b"%PDF-1.7 x")],
        )
        .await;
    assert_eq!(body(response).await["code"], "attachment_replaced");
    assert_eq!(
        audit_actions(&app, &format!("private_item:{}", item["id"])).await,
        [
            "private_item.create",
            "attachment.add",
            "attachment.add",
            "attachment.delete",
            "attachment.add",
            "attachment.add",
            "attachment.replace"
        ]
    );

    let mut accountant = app.with_role(&mut owner, "accountant").await;
    let view = app
        .ok(&mut accountant, "GET", "/api/assets", json!({}))
        .await["private_items"][0]
        .clone();
    assert_eq!(view["attachments"].as_array().unwrap().len(), 4);
    assert_eq!(
        download(
            &app,
            &mut accountant,
            &format!("/api/attachments/{invoice}/file")
        )
        .await,
        b"%PDF-1.7 invoice"
    );

    app.ok(
        &mut owner,
        "POST",
        &format!("/api/years/{last}/close"),
        json!({}),
    )
    .await;
    let files = archive(&app, &mut owner, last).await;
    let folder = format!("attachments/private-item-{}", item["id"]);
    assert_eq!(
        files[&format!("{folder}/{invoice}-rechnung.pdf")],
        b"%PDF-1.7 invoice"
    );
    assert_eq!(
        files[&format!("{folder}/{memo}-aktennotiz.pdf")],
        b"%PDF-1.7 memo"
    );
    assert_eq!(
        files.keys().filter(|p| p.starts_with(&folder)).count(),
        2,
        "what came this year goes into this year's archive"
    );
}

#[tokio::test]
async fn a_lifetime_vps_keeps_the_terms_its_useful_life_rests_on() {
    let (url, dav) = webdav().await;
    let app = start(mirror_config(&url)).await;
    let last = last_year();
    let mut owner = books(&app, last).await;
    let software = account(&app, &mut owner, "0135").await;
    let bank = account(&app, &mut owner, "1800").await;
    let supplier = app
        .ok(
            &mut owner,
            "POST",
            "/api/suppliers",
            json!({ "name": "VPS-Anbieter" }),
        )
        .await;
    receipt(
        &app,
        &mut owner,
        b"%PDF-1.4 vps",
        json!({ "supplier_id": supplier["id"], "number": "V-1", "date": format!("{last}-01-10"),
                "lines": [{ "description": "Lifetime-VPS", "account_id": software,
                           "net": 30_000, "vat_rate": "19" }] }),
        &bank,
    )
    .await;
    let line = app.ok(&mut owner, "GET", "/api/assets", json!({})).await["candidates"][0]
        ["receipt_line_id"]
        .clone();
    let input = json!({ "name": "Lifetime-VPS", "kind": "intangible", "method": "straight_line",
                        "life_months": 60, "receipt_line_id": line });
    let asset = app
        .ok(&mut owner, "POST", "/api/assets", input.clone())
        .await;
    let path = format!("/api/assets/{}", asset["id"]);
    let (code, list) = attach(
        &app,
        &mut owner,
        &format!("{path}/attachments"),
        ("agb.pdf", b"%PDF-1.7 terms"),
        Some("AGB des Anbieters"),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{list}");
    let terms = list[0]["id"].as_i64().unwrap();
    backdate_attachment(&app, terms, &format!("{last}-01-12")).await;

    let paths = || {
        let files = dav.files.lock().unwrap();
        let assets = files.keys().filter(|p| p.starts_with("Fixed assets/"));
        assets.cloned().collect::<Vec<_>>()
    };
    compact_company::mirror::copy_due(&app.app).await.unwrap();
    assert_eq!(
        paths(),
        [format!(
            "Fixed assets/{last}-01-10 Lifetime-VPS {} - AGB des Anbieters {terms}.pdf",
            asset["id"]
        )]
    );
    let mut renamed = input;
    renamed["name"] = json!("VPS lebenslang");
    app.ok(&mut owner, "PUT", &path, renamed).await;
    compact_company::mirror::copy_due(&app.app).await.unwrap();
    assert_eq!(
        paths(),
        [format!(
            "Fixed assets/{last}-01-10 VPS lebenslang {} - AGB des Anbieters {terms}.pdf",
            asset["id"]
        )]
    );

    app.ok(
        &mut owner,
        "POST",
        "/api/assets/depreciation",
        json!({ "year": last }),
    )
    .await;
    app.ok(
        &mut owner,
        "POST",
        &format!("/api/years/{last}/close"),
        json!({}),
    )
    .await;
    let files = archive(&app, &mut owner, last).await;
    assert_eq!(
        files[&format!("attachments/asset-{}/{terms}-agb.pdf", asset["id"])],
        b"%PDF-1.7 terms"
    );
    let index: Value = serde_json::from_slice(&files["attachments/index.json"]).unwrap();
    assert_eq!(index[0]["label"], "AGB des Anbieters");
    let retention = app.ok(&mut owner, "GET", "/api/retention", json!({})).await;
    let item = retention[0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["subject"] == format!("attachment:{terms}"))
        .unwrap()
        .clone();
    assert_eq!(item["kind"], "attachment");
    assert_eq!(item["label"], "VPS lebenslang – AGB des Anbieters");
    assert_eq!(
        item["held"],
        json!({ "reason": "asset", "by": "VPS lebenslang" }),
        "kept while the asset is in the register"
    );
}

#[tokio::test]
async fn a_booked_receipt_takes_a_later_attachment_but_never_loses_one() {
    let app = start(Config::default()).await;
    let last = last_year();
    let mut owner = books(&app, last).await;
    let supplier = app
        .ok(
            &mut owner,
            "POST",
            "/api/suppliers",
            json!({ "name": "Restaurant Elbblick" }),
        )
        .await;
    let bank = account(&app, &mut owner, "1800").await;
    let meals = account(&app, &mut owner, "6640").await;
    let id = receipt(
        &app,
        &mut owner,
        b"%PDF-1.4 bill",
        json!({ "supplier_id": supplier["id"], "number": "B-7", "date": format!("{last}-05-04"),
                "lines": [{ "description": "Bewirtung", "account_id": meals, "net": 8_000,
                           "vat_rate": "19" }] }),
        &bank,
    )
    .await;
    app.ok(
        &mut owner,
        "POST",
        &format!("/api/years/{last}/close"),
        json!({}),
    )
    .await;

    let (code, list) = attach(
        &app,
        &mut owner,
        &format!("/api/receipts/{id}/attachments"),
        ("teilnehmer.pdf", b"%PDF-1.7 guests"),
        Some("Teilnehmerliste"),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{list}");
    let guests = list[0]["id"].clone();
    let receipt = app
        .ok(&mut owner, "GET", &format!("/api/receipts/{id}"), json!({}))
        .await;
    assert_eq!(receipt["attachments"][0]["label"], "Teilnehmerliste");
    let (code, error) = status(
        &app,
        &mut owner,
        "DELETE",
        &format!("/api/attachments/{guests}"),
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(error["code"], "attachment_kept");
    assert!(
        !archive(&app, &mut owner, last)
            .await
            .keys()
            .any(|p| p.starts_with("attachments/")),
        "a closed year's archive stays as it was"
    );
    let retention = app.ok(&mut owner, "GET", "/api/retention", json!({})).await;
    assert!(
        !retention[0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["kind"] == "attachment"),
        "it counts in the year it was added"
    );
}

#[tokio::test]
async fn deleting_an_unbooked_record_logs_its_attachments() {
    let app = start(Config::default()).await;
    let mut owner = books(&app, last_year()).await;
    let item = app
        .ok(
            &mut owner,
            "POST",
            "/api/private-items",
            json!({ "name": "Monitor", "acquired": format!("{}-03-01", last_year()),
                    "cost": 30_000, "life_years": 3 }),
        )
        .await;
    let path = format!("/api/private-items/{}", item["id"]);
    let (code, list) = attach(
        &app,
        &mut owner,
        &format!("{path}/attachments"),
        ("rechnung.pdf", b"%PDF-1.7 monitor"),
        Some("Rechnung"),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{list}");
    let response = app
        .as_browser(&mut owner, "DELETE", &path, json!(null))
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        audit_actions(&app, &format!("private_item:{}", item["id"])).await,
        [
            "private_item.create",
            "attachment.add",
            "attachment.delete",
            "private_item.delete"
        ]
    );
}
