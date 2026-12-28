use crate::common;

use axum::http::StatusCode;
use common::{Browser, TestApp, json as body, start};
use compact_company::config::Config;
use serde_json::{Value, json};

fn this_year() -> i16 {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::get("Europe/Berlin").unwrap())
        .year()
}

/// An owner of a small business with SKR 04 books from the first day of `start`.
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

async fn status(
    app: &TestApp,
    owner: &mut Browser,
    method: &str,
    path: &str,
    input: Value,
) -> (StatusCode, Value) {
    let response = app.as_browser(owner, method, path, input).await;
    (response.status(), body(response).await)
}

fn laptop(first: i16, shares: Value) -> Value {
    json!({ "name": "Laptop", "acquired": format!("{first}-03-17"), "cost": 144_000,
            "life_years": 3, "shares": shares })
}

#[tokio::test]
async fn a_private_laptop_books_its_business_share_against_private_deposits() {
    let app = start(Config::default()).await;
    let last = this_year() - 1;
    let first = last - 1;
    let mut owner = books(&app, first).await;
    let shares = json!([
        { "month": format!("{first}-08"), "percent": 30 },
        { "month": format!("{last}-04"), "percent": 45 }
    ]);

    let (status_code, error) = status(
        &app,
        &mut owner,
        "POST",
        "/api/private-items",
        laptop(
            first,
            json!([{ "month": format!("{first}-08"), "percent": 51 }]),
        ),
    )
    .await;
    assert_eq!(status_code, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["fields"]["shares"], "invalid_format", "{error}");

    let item = app
        .ok(
            &mut owner,
            "POST",
            "/api/private-items",
            laptop(first, shares),
        )
        .await;
    let path = format!("/api/private-items/{}", item["id"]);
    let business: Vec<i64> = item["schedule"]
        .as_array()
        .unwrap()
        .iter()
        .map(|y| y["business"].as_i64().unwrap())
        .collect();
    assert_eq!(business, vec![6_000, 19_800, 21_600, 3_600]);

    let pdf = app
        .multipart(
            &mut owner,
            "POST",
            &format!("{path}/attachments"),
            &[
                ("file", Some("rechnung.pdf"), b"%PDF-1.7 invoice"),
                ("label", None, b"Rechnung"),
            ],
        )
        .await;
    let pdf = body(pdf).await;
    assert_eq!(pdf[0]["file_name"], "rechnung.pdf");
    let invoice = pdf[0]["id"].as_i64().unwrap();
    common::backdate_attachment(&app, invoice, &format!("{first}-03-20")).await;

    let listing = app.ok(&mut owner, "GET", "/api/assets", json!({})).await;
    assert_eq!(listing["due"], json!([first, last]));
    assert_eq!(listing["assets"], json!([]));
    let (status_code, error) = status(
        &app,
        &mut owner,
        "POST",
        &format!("/api/years/{first}/close"),
        json!({}),
    )
    .await;
    assert_eq!(status_code, StatusCode::CONFLICT);
    assert_eq!(error["code"], "depreciation_due");

    let listing = app
        .ok(
            &mut owner,
            "POST",
            "/api/assets/depreciation",
            json!({ "year": last }),
        )
        .await;
    assert_eq!(listing["due"], json!([]));
    let postings = app
        .ok(
            &mut owner,
            "GET",
            &format!("/api/postings?from={last}-01-01&to={last}-12-31"),
            json!({}),
        )
        .await;
    let posting = &postings.as_array().unwrap()[0];
    assert_eq!(
        posting["description"],
        format!("Nutzungseinlage {last} Laptop")
    );
    assert_eq!(posting["private_item_id"], item["id"]);
    let lines: Vec<(String, i64)> = posting["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["number"].as_str().unwrap().to_owned(),
                l["amount"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        vec![("6300".to_owned(), 19_800), ("2180".to_owned(), -19_800)]
    );

    let euer = app
        .ok(
            &mut owner,
            "GET",
            &format!("/api/tax/euer?year={last}"),
            json!({}),
        )
        .await;
    let other = euer["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["key"] == "60")
        .unwrap();
    assert_eq!(other["amount"], 19_800);
    assert_eq!(euer["deposits"], 19_800);
    let register = app
        .ok(
            &mut owner,
            "GET",
            &format!("/api/assets/register?year={last}"),
            json!({}),
        )
        .await;
    assert_eq!(register["groups"], json!({}));

    let (status_code, error) = status(
        &app,
        &mut owner,
        "PUT",
        &path,
        laptop(
            first,
            json!([{ "month": format!("{first}-08"), "percent": 40 }]),
        ),
    )
    .await;
    assert_eq!(status_code, StatusCode::CONFLICT);
    assert_eq!(error["code"], "private_item_booked");
    let changed = app
        .ok(
            &mut owner,
            "PUT",
            &path,
            json!({ "name": "Laptop (privat)", "acquired": format!("{first}-03-17"),
                    "cost": 144_000, "life_years": 3, "shares": [
                { "month": format!("{first}-08"), "percent": 30 },
                { "month": format!("{last}-04"), "percent": 45 },
                { "month": format!("{}-01", this_year() + 1), "percent": 20 }
            ] }),
        )
        .await;
    assert_eq!(changed["name"], "Laptop (privat)");

    let (status_code, error) = status(&app, &mut owner, "DELETE", &path, json!({})).await;
    assert_eq!(status_code, StatusCode::CONFLICT);
    assert_eq!(error["code"], "private_item_booked");
    let reversal = app
        .as_browser(
            &mut owner,
            "POST",
            &format!("/api/postings/{}/reverse", posting["id"]),
            json!({ "date": format!("{last}-12-31") }),
        )
        .await;
    assert_eq!(body(reversal).await["code"], "automatic_posting");

    app.ok(
        &mut owner,
        "POST",
        &format!("/api/years/{first}/close"),
        json!({}),
    )
    .await;
    let archive = app
        .as_browser(
            &mut owner,
            "GET",
            &format!("/api/years/{first}/archive"),
            json!({}),
        )
        .await;
    let bytes = axum::body::to_bytes(archive.into_body(), usize::MAX)
        .await
        .unwrap();
    let files = compact_company::api::years::unpack(&bytes).unwrap();
    assert!(
        files
            .iter()
            .any(|(name, data)| name.ends_with("rechnung.pdf") && data == b"%PDF-1.7 invoice"),
        "{:?}",
        files.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );

    let (status_code, error) = status(
        &app,
        &mut owner,
        "POST",
        "/api/private-items",
        laptop(
            first,
            json!([{ "month": format!("{first}-10"), "percent": 20 }]),
        ),
    )
    .await;
    assert_eq!(
        status_code,
        StatusCode::CONFLICT,
        "a closed year takes no share"
    );
    assert_eq!(error["code"], "private_item_booked");
    let office = app
        .ok(&mut owner, "GET", "/api/accounts", json!({}))
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["number"] == "0650")
        .unwrap()["id"]
        .clone();
    let (_, error) = status(
        &app,
        &mut owner,
        "POST",
        "/api/assets",
        json!({ "name": "Drucker", "kind": "office", "method": "straight_line",
                "life_months": 24, "account_id": office, "acquired": format!("{first}-11-01"),
                "cost": 20_000, "contributed": true }),
    )
    .await;
    assert_eq!(
        error["fields"]["acquired"], "invalid_format",
        "a contribution in a closed year could never be booked"
    );
}

#[tokio::test]
async fn a_contributed_laptop_becomes_a_fixed_asset_at_its_einlagewert() {
    let app = start(Config::default()).await;
    let last = this_year() - 1;
    let first = last - 1;
    let mut owner = books(&app, first).await;
    let item = app
        .ok(
            &mut owner,
            "POST",
            "/api/private-items",
            laptop(
                first,
                json!([{ "month": format!("{first}-08"), "percent": 30 }]),
            ),
        )
        .await;
    let office = app
        .ok(&mut owner, "GET", "/api/accounts", json!({}))
        .await
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["number"] == "0650")
        .unwrap()["id"]
        .clone();
    let contribution = |cost: i64, acquired: String| {
        json!({ "name": "Laptop", "kind": "office", "method": "straight_line",
                "life_months": 20, "account_id": office, "acquired": acquired, "cost": cost,
                "contributed": true, "private_item_id": item["id"] })
    };

    let (status_code, error) = status(
        &app,
        &mut owner,
        "POST",
        "/api/assets",
        contribution(80_001, format!("{last}-07-01")),
    )
    .await;
    assert_eq!(status_code, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        error["fields"]["cost"], "invalid_format",
        "within three years of the purchase at most its cost less the depreciation since"
    );
    let (_, error) = status(
        &app,
        &mut owner,
        "POST",
        "/api/assets",
        contribution(80_000, format!("{}-12-31", first - 1)),
    )
    .await;
    assert_eq!(error["fields"]["acquired"], "invalid_format", "{error}");
    let asset = app
        .ok(
            &mut owner,
            "POST",
            "/api/assets",
            contribution(80_000, format!("{last}-07-01")),
        )
        .await;
    let (_, error) = status(
        &app,
        &mut owner,
        "POST",
        "/api/assets",
        contribution(50_000, format!("{last}-08-01")),
    )
    .await;
    assert_eq!(error["fields"]["private_item_id"], "taken");
    let path = format!("/api/private-items/{}", item["id"]);
    let (_, error) = status(&app, &mut owner, "DELETE", &path, json!({})).await;
    assert_eq!(error["code"], "has_asset");
    let (_, error) = status(
        &app,
        &mut owner,
        "PUT",
        &path,
        json!({ "name": "Laptop", "acquired": format!("{first}-03-17"), "cost": 150_000,
                "life_years": 3, "shares": [{ "month": format!("{first}-08"), "percent": 30 }] }),
    )
    .await;
    assert_eq!(
        error["code"], "private_item_booked",
        "the Einlagewert rests on the purchase"
    );

    let listing = app.ok(&mut owner, "GET", "/api/assets", json!({})).await;
    assert_eq!(listing["due"], json!([first, last]));
    let schedule = &listing["private_items"][0]["schedule"];
    assert_eq!(schedule.as_array().unwrap().len(), 2);
    assert_eq!(schedule[1]["business"], 7_200);
    assert_eq!(asset["schedule"][0]["depreciation"], 24_000);

    app.ok(
        &mut owner,
        "POST",
        "/api/assets/depreciation",
        json!({ "year": last }),
    )
    .await;
    let postings = app
        .ok(
            &mut owner,
            "GET",
            &format!("/api/postings?from={last}-01-01&to={last}-12-31"),
            json!({}),
        )
        .await;
    let described: Vec<(String, String)> = postings
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["date"].as_str().unwrap().to_owned(),
                p["description"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        described,
        vec![
            (format!("{last}-07-01"), "Einlage Laptop".to_owned()),
            (
                format!("{last}-12-31"),
                format!("Abschreibung {last} Laptop")
            ),
            (
                format!("{last}-12-31"),
                format!("Nutzungseinlage {last} Laptop")
            ),
        ]
    );
    let euer = app
        .ok(
            &mut owner,
            "GET",
            &format!("/api/tax/euer?year={last}"),
            json!({}),
        )
        .await;
    assert_eq!(euer["deposits"], 80_000 + 7_200);
    let register = app
        .ok(
            &mut owner,
            "GET",
            &format!("/api/assets/register?year={last}"),
            json!({}),
        )
        .await;
    assert_eq!(register["groups"]["office"]["additions"], 80_000);
    assert_eq!(register["groups"]["office"]["end"], 56_000);
}

#[tokio::test]
async fn the_invoice_of_a_private_item_reaches_the_mirror_and_leaves_with_the_item() {
    let (url, dav) = common::webdav().await;
    let app = start(common::mirror_config(&url)).await;
    let first = this_year();
    let mut owner = books(&app, first).await;
    let item = app
        .ok(
            &mut owner,
            "POST",
            "/api/private-items",
            laptop(first, json!([])),
        )
        .await;
    let path = format!("/api/private-items/{}", item["id"]);
    let response = app
        .multipart(
            &mut owner,
            "POST",
            &format!("{path}/attachments"),
            &[
                ("file", Some("rechnung.pdf"), b"%PDF-1.7 invoice"),
                ("label", None, b"Rechnung"),
            ],
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let attachment = body(response).await[0]["id"].clone();
    let paths = || {
        dav.files
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    compact_company::mirror::copy_due(&app.app).await.unwrap();
    assert_eq!(
        paths(),
        [format!(
            "Private items/{first}-03-17 Laptop {} - Rechnung {attachment}.pdf",
            item["id"]
        )]
    );

    let mut renamed = laptop(first, json!([]));
    renamed["name"] = json!("Notebook");
    app.ok(&mut owner, "PUT", &path, renamed).await;
    compact_company::mirror::copy_due(&app.app).await.unwrap();
    assert_eq!(
        paths(),
        [format!(
            "Private items/{first}-03-17 Notebook {} - Rechnung {attachment}.pdf",
            item["id"]
        )]
    );

    let response = app
        .as_browser(&mut owner, "DELETE", &path, json!(null))
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    compact_company::mirror::copy_due(&app.app).await.unwrap();
    assert!(paths().is_empty(), "{:?}", paths());
}

#[tokio::test]
async fn the_invoice_of_a_private_item_is_kept_until_the_last_year_it_documents_expires() {
    let app = start(Config::default()).await;
    let now = this_year();
    let first = now - 13;
    let mut owner = books(&app, first).await;
    let item = app
        .ok(
            &mut owner,
            "POST",
            "/api/private-items",
            laptop(
                first,
                json!([{ "month": format!("{first}-08"), "percent": 30 }]),
            ),
        )
        .await;
    let path = format!("/api/private-items/{}", item["id"]);
    let response = app
        .multipart(
            &mut owner,
            "POST",
            &format!("{path}/attachments"),
            &[
                ("file", Some("rechnung.pdf"), b"%PDF-1.7 invoice"),
                ("label", None, b"Rechnung"),
            ],
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let attachment = body(response).await[0]["id"].as_i64().unwrap();
    common::backdate_attachment(&app, attachment, &format!("{first}-03-20")).await;
    for year in first..now {
        if year <= first + 3 {
            app.ok(
                &mut owner,
                "POST",
                "/api/assets/depreciation",
                json!({ "year": year }),
            )
            .await;
        }
        app.ok(
            &mut owner,
            "POST",
            &format!("/api/years/{year}/close"),
            json!({}),
        )
        .await;
    }

    let retention = app.ok(&mut owner, "GET", "/api/retention", json!({})).await;
    let subject = format!("attachment:{attachment}");
    let listed: Vec<i64> = retention
        .as_array()
        .unwrap()
        .iter()
        .filter(|y| {
            y["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["subject"] == subject)
        })
        .map(|y| y["year"].as_i64().unwrap())
        .collect();
    assert_eq!(listed, [i64::from(first + 3)]);
    let year = retention
        .as_array()
        .unwrap()
        .iter()
        .find(|y| y["year"] == first + 3)
        .unwrap();
    let listed = year["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["subject"] == subject)
        .unwrap();
    assert_eq!(listed["kind"], "attachment");
    assert_eq!(listed["label"], "Laptop – Rechnung");
    assert_eq!(listed["deletable_from"], format!("{}-01-01", first + 12));

    app.ok(
        &mut owner,
        "POST",
        &format!("/api/retention/{}/delete", first + 3),
        json!({ "no_open_assessment": true }),
    )
    .await;
    let view =
        app.ok(&mut owner, "GET", "/api/assets", json!({})).await["private_items"][0].clone();
    assert!(view["attachments"][0]["file_deleted_at"].is_i64(), "{view}");
    let (code, error) = status(
        &app,
        &mut owner,
        "GET",
        &format!("/api/attachments/{attachment}/file"),
        json!(null),
    )
    .await;
    assert_eq!(code, StatusCode::GONE, "{error}");
}
