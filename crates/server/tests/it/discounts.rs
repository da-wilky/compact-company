use crate::common;

use std::collections::BTreeMap;

use common::{Browser, TestApp, json as body, start};
use compact_company::config::Config;
use serde_json::{Value, json};

async fn vat_business(app: &TestApp, owner: &mut Browser) -> i64 {
    let customer = app.ready_to_issue(owner).await;
    app.ok(
        owner,
        "PUT",
        "/api/business",
        json!({
            "name": "Beispiel UG (haftungsbeschränkt)", "street": "Hauptstraße 1",
            "postcode": "01067", "city": "Dresden", "tax_number": "201/123/45678",
            "seller_identifier": "DE123456789-00001",
            "taxation": "accrual", "iban": "DE89370400440532013000"
        }),
    )
    .await;
    customer
}

fn line(description: &str, quantity: &str, price: i64, vat: &str) -> Value {
    json!({ "description": description, "quantity": quantity, "unit": "piece",
            "unit_price": price, "vat_rate": vat })
}

async fn issue(app: &TestApp, owner: &mut Browser, id: &Value) -> Value {
    app.ok(
        owner,
        "POST",
        &format!("/api/documents/{id}/issue"),
        json!({}),
    )
    .await
}

#[tokio::test]
async fn line_and_document_discounts_lower_the_net_per_vat_rate_and_the_booking() {
    let app = start(Config::default()).await;
    let mut owner = app.setup_owner().await;
    let customer = vat_business(&app, &mut owner).await;
    app.ok(
        &mut owner,
        "POST",
        "/api/books",
        json!({ "chart": "skr03", "start_date": "2026-01-01" }),
    )
    .await;
    let mut lines = vec![
        line("Entwicklung", "10", 10000, "19"),
        line("Fachbuch", "1", 10000, "7"),
        line("Lizenz", "3", 3333, "19"),
    ];
    lines[0]["discount_percent"] = json!("10");
    lines[1]["discount_amount"] = json!(2000);
    let draft = app
        .ok(
            &mut owner,
            "POST",
            "/api/documents",
            json!({ "kind": "invoice", "customer_id": customer, "discount_amount": 5000,
                    "lines": lines }),
        )
        .await;
    let data = &draft["data"];
    assert_eq!(
        data["lines"][0]["discount"],
        json!({ "percent": "10", "base": "1000.00", "amount": "100.00" })
    );
    assert_eq!(data["lines"][0]["net"], "900.00");
    assert_eq!(data["lines"][1]["net"], "80.00");
    assert_eq!(data["lines"][2]["discount"], Value::Null);
    assert_eq!(
        data["discount"],
        json!({ "percent": null, "base": "1079.99", "amount": "50.00", "vat": [
            { "rate": "7", "base": "80.00", "amount": "3.70" },
            { "rate": "19", "base": "999.99", "amount": "46.30" }
        ] }),
        "split by net, the largest rate takes the remainder"
    );
    assert_eq!(
        data["vat"],
        json!([
            { "rate": "7", "net": "76.30", "tax": "5.34" },
            { "rate": "19", "net": "953.69", "tax": "181.20" }
        ])
    );
    assert_eq!(data["totals"]["gross"], "1216.53");
    assert_eq!(draft["missing"], json!({}));

    issue(&app, &mut owner, &draft["id"]).await;
    let postings = app.ok(&mut owner, "GET", "/api/postings", json!({})).await;
    let booked: BTreeMap<String, i64> = postings[0]["lines"]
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
        booked,
        BTreeMap::from(
            [
                ("1400", 121_653),
                ("8400", -95_369),
                ("1776", -18_120),
                ("8300", -7_630),
                ("1771", -534)
            ]
            .map(|(n, a)| (n.to_owned(), a))
        ),
        "revenue and VAT at the discounted net, no account of their own"
    );
}

#[tokio::test]
async fn cancellations_reverse_their_share_of_the_discount_and_the_last_one_the_rest() {
    let app = start(Config::default()).await;
    let mut owner = app.setup_owner().await;
    let customer = vat_business(&app, &mut owner).await;
    let draft = app
        .ok(
            &mut owner,
            "POST",
            "/api/documents",
            json!({ "kind": "invoice", "customer_id": customer, "discount_percent": "10",
                    "lines": [line("Eins", "1", 33333, "19"), line("Zwei", "1", 33333, "19"),
                              line("Drei", "1", 10000, "7")] }),
        )
        .await;
    let invoice = issue(&app, &mut owner, &draft["id"]).await;
    assert_eq!(invoice["data"]["discount"]["amount"], "76.67");
    let id = &invoice["id"];

    let mut nets: BTreeMap<String, i64> = BTreeMap::new();
    let mut add = |data: &Value| {
        for group in data["vat"].as_array().unwrap() {
            let net: f64 = group["net"].as_str().unwrap().parse().unwrap();
            *nets
                .entry(group["rate"].as_str().unwrap().to_owned())
                .or_default() += (net * 100.0).round() as i64;
        }
    };
    add(&invoice["data"]);
    for wanted in [&[0][..], &[1, 2]] {
        let follow = app
            .ok(
                &mut owner,
                "POST",
                &format!("/api/documents/{id}/follow-up"),
                json!({ "kind": "cancellation" }),
            )
            .await;
        let open: Vec<Value> = invoice["lines"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .filter(|(i, _)| wanted.contains(i))
            .map(|(_, l)| {
                json!({ "description": "x", "quantity": "1", "unit": "piece",
                        "cancels_line_id": l["id"] })
            })
            .collect();
        let path = format!("/api/documents/{}", follow["id"]);
        let chosen = app
            .ok(
                &mut owner,
                "PUT",
                &path,
                json!({ "kind": "cancellation", "customer_id": customer, "lines": open }),
            )
            .await;
        if wanted == [0] {
            assert_eq!(
                chosen["data"]["discount"]["vat"],
                json!([
                    { "rate": "19", "base": "-333.33", "amount": "-33.34" },
                ]),
                "10 % of its 19 % lines"
            );
        }
        let issued = app
            .ok(&mut owner, "POST", &format!("{path}/issue"), json!({}))
            .await;
        add(&issued["data"]);
    }
    assert_eq!(
        nets,
        BTreeMap::from([("19".to_owned(), 0), ("7".to_owned(), 0)]),
        "invoice and cancellations add up to nothing"
    );
}

#[tokio::test]
async fn an_invoice_from_a_quote_keeps_its_discounts_and_a_delivery_note_drops_them() {
    let app = start(Config::default()).await;
    let mut owner = app.setup_owner().await;
    let customer = vat_business(&app, &mut owner).await;
    let mut discounted = line("Gestaltung", "4", 9000, "19");
    discounted["discount_amount"] = json!(1000);
    let quote = app
        .ok(
            &mut owner,
            "POST",
            "/api/documents",
            json!({ "kind": "quote", "customer_id": customer, "discount_percent": "5",
                    "lines": [discounted] }),
        )
        .await;
    let quote = issue(&app, &mut owner, &quote["id"]).await;
    let id = &quote["id"];
    app.ok(
        &mut owner,
        "POST",
        &format!("/api/documents/{id}/outcome"),
        json!({ "outcome": "accepted" }),
    )
    .await;
    let invoice = app
        .ok(
            &mut owner,
            "POST",
            &format!("/api/documents/{id}/follow-up"),
            json!({ "kind": "invoice" }),
        )
        .await;
    assert_eq!(invoice["discount_percent"], "5");
    assert_eq!(invoice["lines"][0]["discount_amount"], 1000);
    assert_eq!(
        invoice["data"]["totals"]["net"],
        quote["data"]["totals"]["net"]
    );
    let note = app
        .ok(
            &mut owner,
            "POST",
            &format!("/api/documents/{id}/follow-up"),
            json!({ "kind": "delivery_note" }),
        )
        .await;
    assert_eq!(note["discount_percent"], Value::Null);
    assert_eq!(note["lines"][0]["discount_amount"], Value::Null);
}

#[tokio::test]
async fn discounts_must_fit_the_lines_and_prices_are_never_negative() {
    let app = start(Config::default()).await;
    let mut owner = app.setup_owner().await;
    let customer = vat_business(&app, &mut owner).await;
    for (document, field) in [
        (
            json!({ "lines": [{ "description": "x", "quantity": "1", "unit": "piece",
                                "unit_price": -100 }] }),
            "lines.0.unit_price",
        ),
        (
            json!({ "lines": [{ "description": "x", "quantity": "2", "unit": "piece",
                                "unit_price": 100, "discount_amount": 201 }] }),
            "lines.0.discount_amount",
        ),
        (
            json!({ "lines": [{ "description": "x", "quantity": "1", "unit": "piece",
                                "unit_price": 100, "discount_percent": "100.5" }] }),
            "lines.0.discount_percent",
        ),
        (
            json!({ "discount_percent": "5", "discount_amount": 100, "lines": [] }),
            "discount_amount",
        ),
    ] {
        let mut document = document;
        document["kind"] = json!("invoice");
        document["customer_id"] = json!(customer);
        let response = app
            .as_browser(&mut owner, "POST", "/api/documents", document)
            .await;
        let error = body(response).await;
        assert_eq!(error["fields"][field], "invalid_format", "{field}");
    }
    let note = app
        .as_browser(
            &mut owner,
            "POST",
            "/api/documents",
            json!({ "kind": "delivery_note", "customer_id": customer, "discount_percent": "5" }),
        )
        .await;
    assert_eq!(
        body(note).await["fields"]["discount_percent"],
        "invalid_format"
    );

    let too_much = app
        .ok(
            &mut owner,
            "POST",
            "/api/documents",
            json!({ "kind": "invoice", "customer_id": customer, "discount_amount": 10001,
                    "lines": [line("x", "1", 10000, "19")] }),
        )
        .await;
    assert_eq!(too_much["missing"]["discount_amount"], "invalid_format");
}
