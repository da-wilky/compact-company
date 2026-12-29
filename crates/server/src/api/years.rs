use std::{fmt::Write as _, io::Write as _, sync::Arc};

use axum::{
    body::Bytes,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use sqlx::SqliteConnection;
use utoipa::ToSchema;

use super::{
    books::started,
    documents::{business, rule_error, today},
    error::{ApiError, ErrorCode, FieldError, Json, Path},
    exports::buchungsstapel,
    input::field_error,
};
use crate::{
    App, assets, audit,
    auth::{Auth, OwnerOnly, OwnerOrAccountant, now},
    files::ContentHash,
    settings::{Business, Taxation},
    tax::{self, Basis},
};

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct ClosedYear {
    year: i16,
    /// SHA-256 of the archive as it is now: pruned after retention periods, none once the year
    /// is anonymised.
    archive: Option<String>,
    /// Bytes.
    size: Option<i64>,
    /// Whether files were deleted from the archive after their retention period.
    pruned: bool,
    closed_at: i64,
    closed_by: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Years {
    /// Newest first.
    closed: Vec<ClosedYear>,
    /// The year that may be closed next: finished, booked, and every year before it closed.
    next: Option<i16>,
    /// Questions of the process documentation unanswered or unchanged for a year, to review
    /// before closing.
    review_answers: Vec<String>,
}

async fn closed(db: &mut SqliteConnection) -> Result<Vec<ClosedYear>, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.year, a.archive, a.size, a.pruned, c.closed_at, u.name AS closed_by
         FROM closed_year c
         JOIN year_archive a ON a.year = c.year JOIN user u ON u.id = c.closed_by
         ORDER BY c.year DESC",
    )
    .fetch_all(db)
    .await
}

async fn next(db: &mut SqliteConnection, business: &Business) -> Result<Option<i16>, ApiError> {
    let Some(books) = crate::books::books(db).await? else {
        return Ok(None);
    };
    let last: Option<i16> = sqlx::query_scalar("SELECT max(year) FROM closed_year")
        .fetch_one(&mut *db)
        .await?;
    let first: i16 = books.start_date[..4].parse().map_err(ApiError::internal)?;
    let year = last.map_or(first, |y| y + 1);
    Ok((year < today(business)?.year()).then_some(year))
}

#[utoipa::path(get, path = "/years", tag = "books",
    responses((status = OK, body = Years), (status = "default", body = ApiError)))]
pub async fn list_years(
    State(app): State<Arc<App>>,
    _: Auth<OwnerOrAccountant>,
) -> Result<Json<Years>, ApiError> {
    let business = business(&app).await?;
    let mut db = app.db.acquire().await?;
    Ok(Json(Years {
        closed: closed(&mut db).await?,
        next: next(&mut db, &business).await?,
        review_answers: super::process::stale(&mut db).await?,
    }))
}

/// Closes a finished year for good: no posting may be dated in it afterwards, and its archive is
/// kept with a checksum of every file.
#[utoipa::path(post, path = "/years/{year}/close", tag = "books", params(("year" = i16, Path)),
    responses((status = OK, body = ClosedYear), (status = "default", body = ApiError)))]
pub async fn close_year(
    State(app): State<Arc<App>>,
    auth: Auth<OwnerOnly>,
    Path(year): Path<i16>,
) -> Result<Json<ClosedYear>, ApiError> {
    let business = business(&app).await?;
    // the archive carries the process documentation as it is now
    crate::process::refresh(&app)
        .await
        .map_err(ApiError::internal)?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let books = started(&mut tx).await?;
    let done: bool = sqlx::query_scalar("SELECT count(*) > 0 FROM closed_year WHERE year = ?")
        .bind(year)
        .fetch_one(&mut *tx)
        .await?;
    if done {
        return Err(ApiError::new(ErrorCode::YearClosed));
    }
    if next(&mut tx, &business).await? != Some(year) {
        return Err(field_error("year", FieldError::InvalidFormat));
    }
    for asset in assets::all(&mut tx).await? {
        if !assets::due(&mut tx, &asset, year, year).await?.is_empty() {
            return Err(ApiError::new(ErrorCode::DepreciationDue));
        }
    }
    for item in crate::private_items::all(&mut tx).await? {
        if !crate::private_items::due(&mut tx, &item, year, year)
            .await?
            .is_empty()
        {
            return Err(ApiError::new(ErrorCode::DepreciationDue));
        }
    }
    let closed_at = now();
    let files = archive_files(&app, &mut tx, &business, books.chart, year, closed_at).await?;
    let archive = tar_gz(files, closed_at, SUMS)?;
    let size = i64::try_from(archive.len()).map_err(ApiError::internal)?;
    let hash = app
        .files
        .put(Bytes::from(archive))
        .await
        .map_err(ApiError::internal)?;
    sqlx::query(
        "INSERT INTO closed_year (year, archive, size, closed_at, closed_by) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(year)
    .bind(hash.to_string())
    .bind(size)
    .bind(closed_at)
    .bind(auth.user.id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        auth.user.id,
        "year.close",
        &format!("year:{year}"),
        None,
        Some(serde_json::json!({ "archive": hash.to_string(), "size": size })),
    )
    .await?;
    crate::mirror::queue(&app, &mut tx, &format!("year:{year}")).await?;
    let closed = closed(&mut tx)
        .await?
        .into_iter()
        .find(|c| c.year == year)
        .expect("the year was just closed");
    tx.commit().await?;
    Ok(Json(closed))
}

#[utoipa::path(get, path = "/years/{year}/archive", tag = "books", params(("year" = i16, Path)),
    responses((status = OK, content_type = "application/gzip", body = Vec<u8>),
        (status = "default", body = ApiError)))]
pub async fn year_archive(
    State(app): State<Arc<App>>,
    _: Auth<OwnerOrAccountant>,
    Path(year): Path<i16>,
) -> Result<Response, ApiError> {
    let hash: String =
        sqlx::query_scalar::<_, Option<String>>("SELECT archive FROM year_archive WHERE year = ?")
            .bind(year)
            .fetch_optional(&app.db)
            .await?
            .flatten()
            .ok_or(ApiError::new(ErrorCode::NotFound))?;
    let hash: ContentHash = hash.parse().map_err(ApiError::internal)?;
    let bytes = app.files.get(hash).await.map_err(ApiError::internal)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/gzip".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"compact-company-{year}.tar.gz\""),
            ),
        ],
        bytes,
    )
        .into_response())
}

fn file_name(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn cents(amount: i64) -> String {
    let sign = if amount < 0 { "-" } else { "" };
    format!("{sign}{},{:02}", amount.abs() / 100, amount.abs() % 100)
}

fn csv(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

/// Everything a year's books rest on, by path in the archive.
async fn archive_files(
    app: &App,
    db: &mut SqliteConnection,
    business: &Business,
    chart: crate::books::Chart,
    year: i16,
    closed_at: i64,
) -> Result<Vec<(String, Vec<u8>)>, ApiError> {
    let (from, to) = (format!("{year}-01-01"), format!("{year}-12-31"));
    let mut files = Vec::new();

    let lines: Vec<JournalLine> = sqlx::query_as(
        "SELECT p.date, p.id, p.description, p.reverses_id, a.number, a.name, l.amount
         FROM posting p JOIN posting_line l ON l.posting_id = p.id
         JOIN ledger_account a ON a.id = l.account_id
         WHERE p.date >= ? AND p.date <= ? ORDER BY p.date, p.id, l.id",
    )
    .bind(&from)
    .bind(&to)
    .fetch_all(&mut *db)
    .await?;
    let mut journal =
        String::from("Datum;Buchung;Beschreibung;Storno von;Konto;Kontoname;Soll;Haben\n");
    for line in lines {
        let amount = line.amount;
        writeln!(
            journal,
            "{};{};{};{};{};{};{};{}",
            line.date,
            line.id,
            csv(&line.description),
            line.reverses_id.map(|r| r.to_string()).unwrap_or_default(),
            line.number,
            csv(&line.name),
            if amount > 0 {
                cents(amount)
            } else {
                String::new()
            },
            if amount < 0 {
                cents(-amount)
            } else {
                String::new()
            },
        )
        .expect("writing to a string");
    }
    files.push(("journal.csv".to_owned(), journal.into_bytes()));

    let accounts: Vec<(String, String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT a.number, a.name, a.type, a.euer_line,
         coalesce((SELECT sum(l.amount) FROM posting_line l JOIN posting p ON p.id = l.posting_id
                   WHERE l.account_id = a.id AND p.date <= ?), 0)
         FROM ledger_account a ORDER BY a.number",
    )
    .bind(&to)
    .fetch_all(&mut *db)
    .await?;
    let mut chart_csv =
        String::from("Konto;Name;Art;EÜR-Zeile;Saldo zum Jahresende (Soll positiv)\n");
    let zeilen = crate::tax::zeilen(year);
    for (number, name, kind, line, balance) in accounts {
        let zeile = line.map(|line| {
            let suffix = if line.ends_with("_nd") { "_nd" } else { "" };
            format!("{}{suffix}", zeilen.get(&line).unwrap_or(&line))
        });
        writeln!(
            chart_csv,
            "{number};{};{kind};{};{}",
            csv(&name),
            zeile.unwrap_or_default(),
            cents(balance)
        )
        .expect("writing to a string");
    }
    files.push(("accounts.csv".to_owned(), chart_csv.into_bytes()));

    files.push((
        format!("datev/EXTF_Buchungsstapel_{year}.csv"),
        buchungsstapel(db, business, chart, &from, &to).await?,
    ));
    let basis = match business.taxation() {
        Taxation::Accrual => Some(Basis::Accrual),
        Taxation::Cash => Some(Basis::Cash),
        Taxation::SmallBusiness => None,
    };
    if let Some(basis) = basis {
        let figures = tax::vat_return(db, basis, &from, &to)
            .await
            .map_err(rule_error)?;
        files.push((
            "tax/vat-return.json".to_owned(),
            serde_json::to_vec_pretty(&figures).map_err(ApiError::internal)?,
        ));
    }
    let euer = tax::euer(db, business.small_business(), &from, &to)
        .await
        .map_err(rule_error)?;
    files.push((
        "tax/euer.json".to_owned(),
        serde_json::to_vec_pretty(&euer).map_err(ApiError::internal)?,
    ));
    let register = assets::register(&assets::all(db).await?, year);
    files.push((
        "tax/assets.json".to_owned(),
        serde_json::to_vec_pretty(&register).map_err(ApiError::internal)?,
    ));

    let documents: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT number, pdf, xml FROM document WHERE status = 'issued' AND pdf IS NOT NULL
         AND issue_date >= ? AND issue_date <= ? ORDER BY number",
    )
    .bind(&from)
    .bind(&to)
    .fetch_all(&mut *db)
    .await?;
    for (number, pdf, xml) in documents {
        let name = file_name(&number);
        files.push((format!("documents/{name}.pdf"), stored(app, &pdf).await?));
        if let Some(xml) = xml {
            files.push((format!("documents/{name}.xml"), stored(app, &xml).await?));
        }
    }
    let receipts: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, file, file_name FROM receipt WHERE status = 'booked' AND file IS NOT NULL
         AND date >= ? AND date <= ? ORDER BY id",
    )
    .bind(&from)
    .bind(&to)
    .fetch_all(&mut *db)
    .await?;
    for (id, file, name) in receipts {
        let name = file_name(name.as_deref().unwrap_or("file"));
        files.push((format!("receipts/{id}-{name}"), stored(app, &file).await?));
    }
    // under their record; one added after its record's year goes into the year it was added
    let attachments: Vec<ArchivedAttachment> = sqlx::query_as(
        "SELECT a.id, a.file, a.file_name, a.label, date(a.added_at, 'unixepoch') AS added,
           a.replaces, CASE
           WHEN a.receipt_id IS NOT NULL THEN 'receipt-' || a.receipt_id
           WHEN a.asset_id IS NOT NULL THEN 'asset-' || a.asset_id
           ELSE 'private-item-' || a.private_item_id END AS record
         FROM attachment a JOIN attachment_day d ON d.id = a.id
         WHERE d.day >= ?1 AND d.day <= ?2
           OR date(a.added_at, 'unixepoch') <= ?2 AND (
             EXISTS (SELECT 1 FROM receipt r WHERE r.id = a.receipt_id AND r.status = 'booked'
                     AND r.date >= ?1 AND r.date <= ?2)
             OR EXISTS (SELECT 1 FROM posting p WHERE (p.private_item_id = a.private_item_id
                        OR p.asset_id = a.asset_id) AND p.date >= ?1 AND p.date <= ?2)
             OR EXISTS (SELECT 1 FROM asset s WHERE s.private_item_id = a.private_item_id
                        AND s.acquired >= ?1 AND s.acquired <= ?2))
         ORDER BY a.id",
    )
    .bind(&from)
    .bind(&to)
    .fetch_all(&mut *db)
    .await?;
    let mut index = Vec::new();
    for a in attachments {
        let name = file_name(a.file_name.as_deref().unwrap_or("file"));
        let path = format!("attachments/{}/{}-{name}", a.record, a.id);
        files.push((path.clone(), stored(app, &a.file).await?));
        index.push(
            serde_json::json!({ "id": a.id, "record": a.record, "label": a.label,
            "file": path, "added": a.added, "replaces": a.replaces }),
        );
    }
    if !index.is_empty() {
        files.push((
            "attachments/index.json".to_owned(),
            serde_json::to_vec_pretty(&index).map_err(ApiError::internal)?,
        ));
    }
    let statements: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT i.id, i.file, i.file_name FROM bank_import i WHERE EXISTS (
           SELECT 1 FROM bank_transaction t WHERE t.import_id = i.id
           AND t.booking_date >= ? AND t.booking_date <= ?) ORDER BY i.id",
    )
    .bind(&from)
    .bind(&to)
    .fetch_all(&mut *db)
    .await?;
    for (id, file, name) in statements {
        let name = file_name(name.as_deref().unwrap_or("statement"));
        files.push((format!("bank/{id}-{name}"), stored(app, &file).await?));
    }

    for (id, data, de, en) in crate::process::versions_of_year(db, year).await? {
        let base = format!("process-documentation/v{id}");
        files.push((format!("{base}.json"), stored(app, &data).await?));
        files.push((format!("{base}-de.pdf"), stored(app, &de).await?));
        files.push((format!("{base}-en.pdf"), stored(app, &en).await?));
    }

    let tz = jiff::tz::TimeZone::get(business.timezone.as_deref().unwrap_or("Europe/Berlin"))
        .map_err(ApiError::internal)?;
    let second = |y: i16| -> Result<i64, ApiError> {
        Ok(jiff::civil::date(y, 1, 1)
            .to_zoned_datetime(tz.clone())
            .map_err(ApiError::internal)?
            .timestamp()
            .as_second())
    };
    let entries: Vec<String> = sqlx::query_scalar(
        "SELECT json_object('at', a.at, 'user', u.name, 'action', a.action,
           'subject', a.subject, 'before', json(a.before), 'after', json(a.after))
         FROM audit a JOIN user u ON u.id = a.user_id WHERE a.at >= ? AND a.at <= ? ORDER BY a.id",
    )
    .bind(second(year)?)
    .bind(closed_at)
    .fetch_all(&mut *db)
    .await?;
    files.push((
        "audit.json".to_owned(),
        format!("[{}]\n", entries.join(",\n")).into_bytes(),
    ));
    Ok(files)
}

#[derive(sqlx::FromRow)]
struct ArchivedAttachment {
    id: i64,
    file: String,
    file_name: Option<String>,
    label: String,
    added: String,
    replaces: Option<i64>,
    record: String,
}

#[derive(sqlx::FromRow)]
struct JournalLine {
    date: String,
    id: i64,
    description: String,
    reverses_id: Option<i64>,
    number: String,
    name: String,
    amount: i64,
}

async fn stored(app: &App, hash: &str) -> Result<Vec<u8>, ApiError> {
    let hash: ContentHash = hash.parse().map_err(ApiError::internal)?;
    Ok(app
        .files
        .get(hash)
        .await
        .map_err(ApiError::internal)?
        .to_vec())
}

/// A gzipped tar of the files with their checksums under `sums_name`, in the format
/// `sha256sum -c` checks.
pub(super) fn tar_gz(
    files: Vec<(String, Vec<u8>)>,
    mtime: i64,
    sums_name: &str,
) -> Result<Vec<u8>, ApiError> {
    let mut sums = String::new();
    for (path, bytes) in &files {
        writeln!(sums, "{}  {path}", ContentHash::of(bytes)).expect("writing to a string");
    }
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    let mtime = u64::try_from(mtime).map_err(ApiError::internal)?;
    for (path, bytes) in files
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .chain([(sums_name, sums.as_bytes())])
    {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(mtime);
        header.set_cksum();
        tar.append_data(&mut header, path, bytes)
            .map_err(ApiError::internal)?;
    }
    let mut gz = tar.into_inner().map_err(ApiError::internal)?;
    gz.flush().map_err(ApiError::internal)?;
    gz.finish().map_err(ApiError::internal)
}

/// The files of a year archive by path.
pub fn unpack(archive: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    let mut files = Vec::new();
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry
            .path()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).map_err(|e| e.to_string())?;
        files.push((path, bytes));
    }
    Ok(files)
}

/// Checks every file of a year archive against its checksum list, the pruned one if any.
pub fn verify_archive(archive: &[u8]) -> Result<(), String> {
    let files: std::collections::BTreeMap<String, Vec<u8>> = unpack(archive)?.into_iter().collect();
    let sums = files
        .get(PRUNED_SUMS)
        .or_else(|| files.get(SUMS))
        .ok_or("no SHA256SUMS")?;
    for line in String::from_utf8_lossy(sums).lines() {
        let (hash, path) = line.split_once("  ").ok_or("malformed SHA256SUMS")?;
        let bytes = files
            .get(path)
            .ok_or_else(|| format!("{path} is missing"))?;
        if ContentHash::of(bytes).to_string() != hash {
            return Err(format!("{path} does not match its checksum"));
        }
    }
    Ok(())
}

pub(super) const SUMS: &str = "SHA256SUMS";
/// In an archive pruned after retention periods: the checksums of what it still holds.
pub(super) const PRUNED_SUMS: &str = "SHA256SUMS.pruned";
