use std::sync::Arc;

use axum::{
    extract::{Multipart, State, multipart::MultipartRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use utoipa::ToSchema;

use super::{
    books::started,
    error::{ApiError, ErrorCode, FieldError, Json, Path},
    input::{Check, field_error},
    receipts::{MAX_FILE, sniff},
};
use crate::{
    App, audit,
    auth::{Auth, OwnerOnly, OwnerOrAccountant, now},
    private_items::{self, MAX_PERCENT, PrivateItem, Share, month_index},
};

#[derive(Debug, Serialize, ToSchema)]
pub struct PrivateYear {
    year: i16,
    /// EUR cents of its whole depreciation.
    depreciation: i64,
    /// EUR cents booked as Nutzungseinlage.
    business: i64,
    booked: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PrivateItemView {
    #[serde(flatten)]
    item: PrivateItem,
    schedule: Vec<PrivateYear>,
    /// Once a year is booked, its months and the item's purchase stay as they are.
    booked: bool,
    /// When its invoice was deleted after the retention period; the item stays.
    file_deleted_at: Option<i64>,
}

pub(super) async fn view(
    db: &mut SqliteConnection,
    item: PrivateItem,
) -> Result<PrivateItemView, ApiError> {
    let booked = private_items::booked_years(db, item.id).await?;
    let schedule = item
        .life()
        .map(|year| PrivateYear {
            year,
            depreciation: item.depreciation(year),
            business: item.business(year),
            booked: booked.contains(&year),
        })
        .collect();
    Ok(PrivateItemView {
        schedule,
        booked: !booked.is_empty(),
        file_deleted_at: super::retention::deleted_at(db, &subject(item.id)).await?,
        item,
    })
}

async fn find(db: &mut SqliteConnection, id: i64) -> Result<PrivateItem, ApiError> {
    private_items::find(db, id)
        .await?
        .ok_or(ApiError::new(ErrorCode::NotFound))
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PrivateItemInput {
    name: Option<String>,
    /// ISO date of the purchase, also before the books start.
    acquired: Option<String>,
    /// EUR cents it cost, VAT included.
    cost: Option<i64>,
    life_years: Option<i16>,
    /// The business share from each month on, at most 50 %.
    #[serde(default)]
    shares: Vec<Share>,
}

/// The item as the input sets it, `before` if it is changed.
async fn fields(
    db: &mut SqliteConnection,
    input: PrivateItemInput,
    before: Option<&PrivateItem>,
) -> Result<PrivateItem, ApiError> {
    let mut check = Check::default();
    let name = check.required("name", input.name, 200);
    let acquired = match input.acquired.unwrap_or_default().parse() {
        Ok::<jiff::civil::Date, _>(d) => d.to_string(),
        Err(_) => {
            check.fail("acquired", FieldError::InvalidFormat);
            String::new()
        }
    };
    let cost = input.cost.unwrap_or(0);
    if !(1..=100_000_000_000).contains(&cost) {
        check.fail("cost", FieldError::InvalidFormat);
    }
    let life_years = input.life_years.unwrap_or(0);
    if !(1..=50).contains(&life_years) {
        check.fail("life_years", FieldError::InvalidFormat);
    }
    let mut shares = input.shares;
    shares.sort_by(|a, b| a.month.cmp(&b.month));
    let valid = shares.iter().all(|s| {
        month_index(&s.month).is_some()
            && s.month.len() == 7
            && (0..=MAX_PERCENT).contains(&s.percent)
    }) && shares.windows(2).all(|w| w[0].month != w[1].month);
    if !valid {
        check.fail("shares", FieldError::InvalidFormat);
    }
    check.done()?;
    let item = PrivateItem {
        id: before.map_or(0, |b| b.id),
        name,
        acquired,
        cost,
        life_years,
        file: before.and_then(|b| b.file.clone()),
        file_name: before.and_then(|b| b.file_name.clone()),
        file_type: before.and_then(|b| b.file_type.clone()),
        contributed: before.and_then(|b| b.contributed.clone()),
        created_at: before.map_or(0, |b| b.created_at),
        updated_at: before.map_or(0, |b| b.updated_at),
        shares,
    };
    // a new item is checked against one without shares, so it puts nothing into a closed year
    let base = before.cloned().unwrap_or_else(|| PrivateItem {
        shares: Vec::new(),
        ..item.clone()
    });
    fixed(db, &base, &item).await?;
    Ok(item)
}

/// Refuses a change to a booked or closed year: its months' shares and the purchase it
/// depreciates stay as they were.
pub(super) async fn fixed(
    db: &mut SqliteConnection,
    before: &PrivateItem,
    after: &PrivateItem,
) -> Result<(), ApiError> {
    let booked = private_items::booked_years(db, before.id).await?;
    let closed: Option<i16> = sqlx::query_scalar("SELECT max(year) FROM closed_year")
        .fetch_one(&mut *db)
        .await?;
    let fixed: Vec<i16> = before
        .life()
        .chain(after.life())
        .filter(|y| booked.contains(y) || closed.is_some_and(|c| *y <= c))
        .collect();
    let purchase = |i: &PrivateItem| (i.acquired.clone(), i.cost, i.life_years);
    let settled = !booked.is_empty() || before.contributed.is_some();
    let changed = (settled && purchase(before) != purchase(after))
        || fixed
            .iter()
            .any(|y| before.business(*y) != after.business(*y));
    if changed {
        return Err(ApiError::new(ErrorCode::PrivateItemBooked));
    }
    Ok(())
}

async fn write_shares(db: &mut SqliteConnection, item: &PrivateItem) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM private_item_share WHERE private_item_id = ?")
        .bind(item.id)
        .execute(&mut *db)
        .await?;
    for share in &item.shares {
        sqlx::query(
            "INSERT INTO private_item_share (private_item_id, month, percent) VALUES (?, ?, ?)",
        )
        .bind(item.id)
        .bind(&share.month)
        .bind(share.percent)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

fn subject(id: i64) -> String {
    format!("private_item:{id}")
}

/// Registers a private item used partly for the business.
#[utoipa::path(post, path = "/private-items", tag = "books", request_body = PrivateItemInput,
    responses((status = OK, body = PrivateItemView), (status = "default", body = ApiError)))]
pub async fn create_private_item(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Json(input): Json<PrivateItemInput>,
) -> Result<Json<PrivateItemView>, ApiError> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    started(&mut tx).await?;
    let mut item = fields(&mut tx, input, None).await?;
    let at = now();
    item.id = sqlx::query_scalar(
        "INSERT INTO private_item (name, acquired, cost, life_years, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&item.name)
    .bind(&item.acquired)
    .bind(item.cost)
    .bind(item.life_years)
    .bind(at)
    .bind(at)
    .fetch_one(&mut *tx)
    .await?;
    write_shares(&mut tx, &item).await?;
    let item = find(&mut tx, item.id).await?;
    audit::record(
        &mut tx,
        auth.user.id,
        "private_item.create",
        &subject(item.id),
        None,
        Some(serde_json::to_value(&item).map_err(ApiError::internal)?),
    )
    .await?;
    let view = view(&mut tx, item).await?;
    tx.commit().await?;
    Ok(Json(view))
}

/// Changes a private item; a booked or closed year keeps its months' shares, and once anything
/// is booked the purchase stays as it is.
#[utoipa::path(put, path = "/private-items/{id}", tag = "books", request_body = PrivateItemInput,
    params(("id" = i64, Path)),
    responses((status = OK, body = PrivateItemView), (status = "default", body = ApiError)))]
pub async fn put_private_item(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(id): Path<i64>,
    Json(input): Json<PrivateItemInput>,
) -> Result<Json<PrivateItemView>, ApiError> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    started(&mut tx).await?;
    let before = find(&mut tx, id).await?;
    let item = fields(&mut tx, input, Some(&before)).await?;
    sqlx::query(
        "UPDATE private_item SET name = ?, acquired = ?, cost = ?, life_years = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(&item.name)
    .bind(&item.acquired)
    .bind(item.cost)
    .bind(item.life_years)
    .bind(now())
    .bind(id)
    .execute(&mut *tx)
    .await?;
    write_shares(&mut tx, &item).await?;
    let after = find(&mut tx, id).await?;
    if let Some((old, new)) = audit::changes(&before, &after) {
        audit::record(
            &mut tx,
            auth.user.id,
            "private_item.update",
            &subject(id),
            Some(old),
            Some(new),
        )
        .await?;
    }
    crate::mirror::queue(&app, &mut tx, &subject(id)).await?;
    let view = view(&mut tx, after).await?;
    tx.commit().await?;
    Ok(Json(view))
}

async fn postings(db: &mut SqliteConnection, id: i64) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT count(*) FROM posting WHERE private_item_id = ?")
        .bind(id)
        .fetch_one(db)
        .await
}

/// Deletes a private item registered by mistake, while nothing of it is booked.
#[utoipa::path(delete, path = "/private-items/{id}", tag = "books", params(("id" = i64, Path)),
    responses((status = NO_CONTENT), (status = "default", body = ApiError)))]
pub async fn delete_private_item(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let item = find(&mut tx, id).await?;
    if item.contributed.is_some() {
        return Err(ApiError::new(ErrorCode::HasAsset));
    }
    if postings(&mut tx, id).await? > 0 {
        return Err(ApiError::new(ErrorCode::PrivateItemBooked));
    }
    sqlx::query("DELETE FROM private_item WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        auth.user.id,
        "private_item.delete",
        &subject(id),
        Some(serde_json::to_value(&item).map_err(ApiError::internal)?),
        None,
    )
    .await?;
    crate::mirror::queue(&app, &mut tx, &subject(id)).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(ToSchema)]
#[expect(
    dead_code,
    reason = "describes the multipart body for the OpenAPI document"
)]
pub struct InvoiceUpload {
    /// The invoice of the purchase as PDF or image.
    #[schema(format = Binary, content_media_type = "application/octet-stream")]
    file: Vec<u8>,
}

/// Attaches the invoice of the purchase as proof, until a year of the item is booked.
#[utoipa::path(put, path = "/private-items/{id}/file", tag = "books",
    params(("id" = i64, Path)),
    request_body(content_type = "multipart/form-data", content = InvoiceUpload),
    responses((status = OK, body = PrivateItemView), (status = "default", body = ApiError)))]
pub async fn put_private_item_file(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(id): Path<i64>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<PrivateItemView>, ApiError> {
    fn malformed(_: impl std::fmt::Display) -> ApiError {
        ApiError::new(ErrorCode::MalformedRequest)
    }
    let mut multipart = multipart.map_err(malformed)?;
    let mut file = None;
    while let Some(field) = multipart.next_field().await.map_err(malformed)? {
        if field.name() == Some("file") {
            let name = field
                .file_name()
                .map(|n| n.chars().take(200).collect::<String>());
            file = Some((name, field.bytes().await.map_err(malformed)?));
        }
    }
    let (name, bytes) = file.ok_or_else(|| field_error("file", FieldError::Required))?;
    if bytes.len() > MAX_FILE {
        return Err(field_error("file", FieldError::TooLong));
    }
    let kind = sniff(&bytes)
        .filter(|k| *k != "application/xml")
        .ok_or_else(|| field_error("file", FieldError::InvalidFormat))?;
    let hash = app.files.put(bytes).await.map_err(ApiError::internal)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let before = find(&mut tx, id).await?;
    super::retention::kept(&mut tx, &subject(id)).await?;
    if postings(&mut tx, id).await? > 0 {
        return Err(ApiError::new(ErrorCode::PrivateItemBooked));
    }
    sqlx::query(
        "UPDATE private_item SET file = ?, file_name = ?, file_type = ?, updated_at = ?
         WHERE id = ?",
    )
    .bind(hash.to_string())
    .bind(&name)
    .bind(kind)
    .bind(now())
    .bind(id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        auth.user.id,
        "private_item.file",
        &subject(id),
        before.file.map(|f| serde_json::json!({ "file": f })),
        Some(serde_json::json!({ "file": hash.to_string(), "file_name": name })),
    )
    .await?;
    crate::mirror::queue(&app, &mut tx, &subject(id)).await?;
    let item = find(&mut tx, id).await?;
    let view = view(&mut tx, item).await?;
    tx.commit().await?;
    Ok(Json(view))
}

/// The attached invoice.
#[utoipa::path(get, path = "/private-items/{id}/file", tag = "books", params(("id" = i64, Path)),
    responses((status = OK, content_type = "application/octet-stream", body = Vec<u8>),
        (status = "default", body = ApiError)))]
pub async fn private_item_file(
    State(app): State<Arc<App>>,
    _: Auth<OwnerOrAccountant>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let mut db = app.db.acquire().await?;
    let item = find(&mut db, id).await?;
    super::retention::kept(&mut db, &subject(id)).await?;
    drop(db);
    let (Some(hash), Some(kind)) = (item.file, item.file_type) else {
        return Err(ApiError::new(ErrorCode::NotFound));
    };
    let bytes = app
        .files
        .get(hash.parse().map_err(ApiError::internal)?)
        .await
        .map_err(ApiError::internal)?;
    Ok((
        [
            (header::CONTENT_TYPE, kind),
            (
                header::CONTENT_DISPOSITION,
                format!("inline; filename=\"private-item-{id}\""),
            ),
        ],
        bytes,
    )
        .into_response())
}
