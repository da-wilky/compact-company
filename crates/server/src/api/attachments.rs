use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Multipart, State, multipart::MultipartRejection},
    http::header,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sqlx::SqliteConnection;
use utoipa::ToSchema;

use super::{
    error::{ApiError, ErrorCode, FieldError, Json, Path},
    input::field_error,
    receipts::{MAX_FILE, sniff},
};
use crate::{
    App, audit,
    auth::{Auth, OwnerOnly, OwnerOrAccountant, now},
};

/// A further file a receipt, fixed asset or private item rests on (ADR 0033).
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct Attachment {
    id: i64,
    label: String,
    file_name: Option<String>,
    file_type: String,
    added_at: i64,
    /// None for an invoice moved over from its private item with no upload in the audit log.
    added_by: Option<String>,
    /// The attachment this one superseded.
    replaces: Option<i64>,
    /// The attachment that superseded this one; a superseded one stays.
    replaced_by: Option<i64>,
    /// When its file was deleted after the retention period.
    #[sqlx(skip)]
    file_deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Parent {
    Receipt(i64),
    Asset(i64),
    PrivateItem(i64),
}

impl Parent {
    fn column(self) -> (&'static str, i64) {
        match self {
            Self::Receipt(id) => ("receipt_id", id),
            Self::Asset(id) => ("asset_id", id),
            Self::PrivateItem(id) => ("private_item_id", id),
        }
    }

    fn subject(self) -> String {
        match self {
            Self::Receipt(id) => format!("receipt:{id}"),
            Self::Asset(id) => format!("asset:{id}"),
            Self::PrivateItem(id) => format!("private_item:{id}"),
        }
    }

    /// Whether anything of the record is booked, after which its attachments stay.
    async fn booked(self, db: &mut SqliteConnection) -> Result<bool, ApiError> {
        let sql = match self {
            Self::Receipt(_) => "SELECT status = 'booked' FROM receipt WHERE id = ?",
            Self::Asset(_) => {
                "SELECT EXISTS (SELECT 1 FROM posting WHERE asset_id = a.id) FROM asset a
                 WHERE a.id = ?"
            }
            Self::PrivateItem(_) => {
                "SELECT EXISTS (SELECT 1 FROM posting WHERE private_item_id = i.id)
                 FROM private_item i WHERE i.id = ?"
            }
        };
        sqlx::query_scalar(sql)
            .bind(self.column().1)
            .fetch_optional(db)
            .await?
            .ok_or(ApiError::new(ErrorCode::NotFound))
    }
}

/// Logs each attachment that goes with its record when the record is deleted.
pub(super) async fn record_cascade(
    db: &mut SqliteConnection,
    user_id: i64,
    parent: Parent,
) -> Result<(), sqlx::Error> {
    let (column, id) = parent.column();
    let sql = format!("SELECT id, label, file FROM attachment WHERE {column} = ? ORDER BY id");
    let rows: Vec<(i64, String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_all(&mut *db)
        .await?;
    for (attachment, label, file) in rows {
        let before = serde_json::json!({ "attachment": attachment, "label": label, "file": file });
        audit::record(
            db,
            user_id,
            "attachment.delete",
            &parent.subject(),
            Some(before),
            None,
        )
        .await?;
    }
    Ok(())
}

pub fn subject(id: i64) -> String {
    format!("attachment:{id}")
}

/// Every attachment of a record, superseded ones included, oldest first.
pub(super) async fn of(
    db: &mut SqliteConnection,
    parent: Parent,
) -> Result<Vec<Attachment>, sqlx::Error> {
    let (column, id) = parent.column();
    let sql = format!(
        "SELECT a.id, a.label, a.file_name, a.file_type, a.added_at, u.name AS added_by,
         a.replaces, (SELECT n.id FROM attachment n WHERE n.replaces = a.id) AS replaced_by
         FROM attachment a LEFT JOIN user u ON u.id = a.added_by WHERE a.{column} = ?
         ORDER BY a.id"
    );
    let mut list: Vec<Attachment> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_all(&mut *db)
        .await?;
    for a in &mut list {
        a.file_deleted_at = super::retention::deleted_at(db, &subject(a.id)).await?;
    }
    Ok(list)
}

#[derive(ToSchema)]
#[expect(
    dead_code,
    reason = "describes the multipart body for the OpenAPI document"
)]
pub struct AttachmentUpload {
    /// A PDF or a photo (JPEG, PNG, WebP).
    #[schema(format = Binary, content_media_type = "application/octet-stream")]
    file: Vec<u8>,
    /// What it is, such as "Aktennotiz zur Nutzung" or "AGB des Anbieters"; when replacing,
    /// the old label unless given.
    label: Option<String>,
}

struct Upload {
    name: Option<String>,
    bytes: Bytes,
    kind: &'static str,
    label: Option<String>,
}

async fn upload(multipart: Result<Multipart, MultipartRejection>) -> Result<Upload, ApiError> {
    fn malformed(_: impl std::fmt::Display) -> ApiError {
        ApiError::new(ErrorCode::MalformedRequest)
    }
    let mut multipart = multipart.map_err(malformed)?;
    let (mut file, mut label) = (None, None);
    while let Some(field) = multipart.next_field().await.map_err(malformed)? {
        match field.name() {
            Some("file") => {
                let name = field
                    .file_name()
                    .map(|n| n.chars().take(200).collect::<String>());
                file = Some((name, field.bytes().await.map_err(malformed)?));
            }
            Some("label") => {
                let text = field.text().await.map_err(malformed)?;
                let text = text.trim();
                if text.chars().count() > 200 {
                    return Err(field_error("label", FieldError::TooLong));
                }
                label = (!text.is_empty()).then(|| text.to_owned());
            }
            _ => {}
        }
    }
    let (name, bytes) = file.ok_or_else(|| field_error("file", FieldError::Required))?;
    if bytes.len() > MAX_FILE {
        return Err(field_error("file", FieldError::TooLong));
    }
    let kind = sniff(&bytes)
        .filter(|k| *k != "application/xml")
        .ok_or_else(|| field_error("file", FieldError::InvalidFormat))?;
    Ok(Upload {
        name,
        bytes,
        kind,
        label,
    })
}

async fn insert(
    app: &App,
    tx: &mut SqliteConnection,
    user: i64,
    parent: Parent,
    upload: Upload,
    label: String,
    replaces: Option<i64>,
) -> Result<i64, ApiError> {
    let hash = app
        .files
        .put(upload.bytes)
        .await
        .map_err(ApiError::internal)?
        .to_string();
    let (column, parent_id) = parent.column();
    let id: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "INSERT INTO attachment ({column}, label, file, file_name, file_type, replaces, added_at,
         added_by) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id"
    )))
    .bind(parent_id)
    .bind(&label)
    .bind(&hash)
    .bind(&upload.name)
    .bind(upload.kind)
    .bind(replaces)
    .bind(now())
    .bind(user)
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        tx,
        user,
        if replaces.is_some() {
            "attachment.replace"
        } else {
            "attachment.add"
        },
        &parent.subject(),
        replaces.map(|r| serde_json::json!({ "attachment": r })),
        Some(serde_json::json!({
            "attachment": id, "label": label, "file": hash, "file_name": upload.name,
        })),
    )
    .await?;
    crate::mirror::queue(app, tx, &subject(id)).await?;
    Ok(id)
}

async fn add(
    app: Arc<App>,
    user: i64,
    parent: Parent,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<Vec<Attachment>>, ApiError> {
    let mut upload = upload(multipart).await?;
    let label = upload
        .label
        .take()
        .ok_or_else(|| field_error("label", FieldError::Required))?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    parent.booked(&mut tx).await?;
    insert(&app, &mut tx, user, parent, upload, label, None).await?;
    let list = of(&mut tx, parent).await?;
    tx.commit().await?;
    Ok(Json(list))
}

/// Attaches a file to a receipt, also once it is booked.
#[utoipa::path(post, path = "/receipts/{id}/attachments", tag = "books",
    params(("id" = i64, Path)),
    request_body(content_type = "multipart/form-data", content = AttachmentUpload),
    responses((status = OK, body = Vec<Attachment>), (status = "default", body = ApiError)))]
pub async fn add_receipt_attachment(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(id): Path<i64>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<Vec<Attachment>>, ApiError> {
    add(app, auth.user.id, Parent::Receipt(id), multipart).await
}

/// Attaches a file to a fixed asset, such as the terms its useful life rests on.
#[utoipa::path(post, path = "/assets/{id}/attachments", tag = "books",
    params(("id" = i64, Path)),
    request_body(content_type = "multipart/form-data", content = AttachmentUpload),
    responses((status = OK, body = Vec<Attachment>), (status = "default", body = ApiError)))]
pub async fn add_asset_attachment(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(id): Path<i64>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<Vec<Attachment>>, ApiError> {
    add(app, auth.user.id, Parent::Asset(id), multipart).await
}

/// Attaches a file to a private item, such as its invoice or a memo on its business use.
#[utoipa::path(post, path = "/private-items/{id}/attachments", tag = "books",
    params(("id" = i64, Path)),
    request_body(content_type = "multipart/form-data", content = AttachmentUpload),
    responses((status = OK, body = Vec<Attachment>), (status = "default", body = ApiError)))]
pub async fn add_private_item_attachment(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(id): Path<i64>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<Vec<Attachment>>, ApiError> {
    add(app, auth.user.id, Parent::PrivateItem(id), multipart).await
}

#[derive(sqlx::FromRow)]
struct Row {
    receipt_id: Option<i64>,
    asset_id: Option<i64>,
    private_item_id: Option<i64>,
    label: String,
    file: String,
    file_type: String,
    replaced_by: Option<i64>,
}

impl Row {
    fn parent(&self) -> Parent {
        match (self.receipt_id, self.asset_id, self.private_item_id) {
            (Some(id), _, _) => Parent::Receipt(id),
            (_, Some(id), _) => Parent::Asset(id),
            (_, _, Some(id)) => Parent::PrivateItem(id),
            _ => unreachable!("an attachment has exactly one record"),
        }
    }
}

async fn find(db: &mut SqliteConnection, id: i64) -> Result<Row, ApiError> {
    sqlx::query_as(
        "SELECT receipt_id, asset_id, private_item_id, label, file, file_type,
         (SELECT n.id FROM attachment n WHERE n.replaces = a.id) AS replaced_by
         FROM attachment a WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or(ApiError::new(ErrorCode::NotFound))
}

/// Supersedes an attachment with a new file; the old one stays, marked as replaced.
#[utoipa::path(post, path = "/attachments/{id}/replace", tag = "books",
    params(("id" = i64, Path)),
    request_body(content_type = "multipart/form-data", content = AttachmentUpload),
    responses((status = OK, body = Vec<Attachment>), (status = "default", body = ApiError)))]
pub async fn replace_attachment(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(id): Path<i64>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<Vec<Attachment>>, ApiError> {
    let mut upload = upload(multipart).await?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let old = find(&mut tx, id).await?;
    if old.replaced_by.is_some() {
        return Err(ApiError::new(ErrorCode::AttachmentReplaced));
    }
    let parent = old.parent();
    let label = upload.label.take().unwrap_or(old.label);
    insert(&app, &mut tx, auth.user.id, parent, upload, label, Some(id)).await?;
    crate::mirror::queue(&app, &mut tx, &subject(id)).await?;
    let list = of(&mut tx, parent).await?;
    tx.commit().await?;
    Ok(Json(list))
}

/// Deletes an attachment added by mistake, with the versions it replaced, while nothing of its
/// record is booked.
#[utoipa::path(delete, path = "/attachments/{id}", tag = "books", params(("id" = i64, Path)),
    responses((status = OK, body = Vec<Attachment>), (status = "default", body = ApiError)))]
pub async fn delete_attachment(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Attachment>>, ApiError> {
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let row = find(&mut tx, id).await?;
    if row.replaced_by.is_some() {
        return Err(ApiError::new(ErrorCode::AttachmentReplaced));
    }
    let parent = row.parent();
    if parent.booked(&mut tx).await? {
        return Err(ApiError::new(ErrorCode::AttachmentKept));
    }
    let mut next = Some(id);
    while let Some(id) = next {
        let row = find(&mut tx, id).await?;
        next = sqlx::query_scalar("SELECT replaces FROM attachment WHERE id = ?")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM attachment WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        audit::record(
            &mut tx,
            auth.user.id,
            "attachment.delete",
            &parent.subject(),
            Some(serde_json::json!({ "attachment": id, "label": row.label, "file": row.file })),
            None,
        )
        .await?;
        crate::mirror::queue(&app, &mut tx, &subject(id)).await?;
    }
    let list = of(&mut tx, parent).await?;
    tx.commit().await?;
    Ok(Json(list))
}

#[utoipa::path(get, path = "/attachments/{id}/file", tag = "books", params(("id" = i64, Path)),
    responses((status = OK, content_type = "application/octet-stream", body = Vec<u8>),
        (status = "default", body = ApiError)))]
pub async fn attachment_file(
    State(app): State<Arc<App>>,
    _: Auth<OwnerOrAccountant>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let mut db = app.db.acquire().await?;
    let row = find(&mut db, id).await?;
    super::retention::kept(&mut db, &subject(id)).await?;
    drop(db);
    let bytes = app
        .files
        .get(row.file.parse().map_err(ApiError::internal)?)
        .await
        .map_err(ApiError::internal)?;
    Ok((
        [
            (header::CONTENT_TYPE, row.file_type),
            (
                header::CONTENT_DISPOSITION,
                format!("inline; filename=\"attachment-{id}\""),
            ),
        ],
        bytes,
    )
        .into_response())
}
