use crate::common;

use axum::http::StatusCode;
use common::{Browser, TestApp, json as body, start};
use compact_company::config::Config;
use serde_json::{Value, json};

fn this_year() -> i16 {
    jiff::Timestamp::now()
        .to_zoned(jiff::tz::TimeZone::get("Europe/Berlin").unwrap())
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
            "PUT",
            &format!("{path}/file"),
            &[("file", Some("rechnung.pdf"), b"%PDF-1.7 invoice")],
        )
        .await;
    assert_eq!(body(pdf).await["file_name"], "rechnung.pdf");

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
}
