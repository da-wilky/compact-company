use std::collections::BTreeMap;

use axum::{
    extract::{
        FromRequest, FromRequestParts,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use utoipa::ToSchema;

/// The one error body every endpoint returns; `message` and each field error are catalog keys.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApiError {
    #[serde(skip)]
    status: StatusCode,
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, FieldError>,
    /// What went wrong in detail, such as the errors of a layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    MalformedRequest,
    InvalidInput,
    Unauthenticated,
    Forbidden,
    CsrfToken,
    SetupDone,
    InvalidSetupToken,
    CeremonyExpired,
    PasskeyRejected,
    LastSignIn,
    LastOwner,
    InvitationInvalid,
    OidcFailed,
    OidcUnknownIdentity,
    OidcIdentityTaken,
    OidcAlreadyLinked,
    Archived,
    StatusInUse,
    HasTime,
    Issued,
    LayoutFailed,
    PackageNotApproved,
    PackageUnavailable,
    FollowUpNotAllowed,
    QuoteNotAccepted,
    QuoteDecided,
    Billed,
    NoUnbilledTime,
    AlreadyCancelled,
    BooksNotStarted,
    BooksStarted,
    AlreadyReversed,
    AutomaticPosting,
    NoLedgerAccount,
    HasPayments,
    BankMatched,
    YearClosed,
    HasAsset,
    AssetBooked,
    PrivateItemBooked,
    AttachmentKept,
    AttachmentReplaced,
    DepreciationDue,
    HasInvoices,
    FinalInvoiceSettled,
    PartialInvoicePartlyPaid,
    DeductionsExceedInvoice,
    FinalInvoiceInFull,
    NumbersExhausted,
    MailNotConfigured,
    MirrorNotConfigured,
    BackupNotConfigured,
    NothingToDelete,
    YearAnonymised,
    AnonymisationNotDue,
    FileDeleted,
    MailFailed,
    RateLimited,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldError {
    Required,
    TooLong,
    InvalidFormat,
    Pinned,
    Locked,
    NotShown,
    Taken,
    AfterBooksStart,
    AboveDue,
}

impl ErrorCode {
    pub const ALL: &[Self] = &[
        Self::NotFound,
        Self::MalformedRequest,
        Self::InvalidInput,
        Self::Unauthenticated,
        Self::Forbidden,
        Self::CsrfToken,
        Self::SetupDone,
        Self::InvalidSetupToken,
        Self::CeremonyExpired,
        Self::PasskeyRejected,
        Self::LastSignIn,
        Self::LastOwner,
        Self::InvitationInvalid,
        Self::OidcFailed,
        Self::OidcUnknownIdentity,
        Self::OidcIdentityTaken,
        Self::OidcAlreadyLinked,
        Self::Archived,
        Self::StatusInUse,
        Self::HasTime,
        Self::Issued,
        Self::LayoutFailed,
        Self::PackageNotApproved,
        Self::PackageUnavailable,
        Self::FollowUpNotAllowed,
        Self::QuoteNotAccepted,
        Self::QuoteDecided,
        Self::Billed,
        Self::NoUnbilledTime,
        Self::AlreadyCancelled,
        Self::BooksNotStarted,
        Self::BooksStarted,
        Self::AlreadyReversed,
        Self::AutomaticPosting,
        Self::NoLedgerAccount,
        Self::HasPayments,
        Self::BankMatched,
        Self::YearClosed,
        Self::HasAsset,
        Self::AssetBooked,
        Self::PrivateItemBooked,
        Self::AttachmentKept,
        Self::AttachmentReplaced,
        Self::DepreciationDue,
        Self::HasInvoices,
        Self::FinalInvoiceSettled,
        Self::PartialInvoicePartlyPaid,
        Self::DeductionsExceedInvoice,
        Self::FinalInvoiceInFull,
        Self::NumbersExhausted,
        Self::MailNotConfigured,
        Self::MirrorNotConfigured,
        Self::BackupNotConfigured,
        Self::NothingToDelete,
        Self::YearAnonymised,
        Self::AnonymisationNotDue,
        Self::FileDeleted,
        Self::MailFailed,
        Self::RateLimited,
        Self::Internal,
    ];

    fn status(self) -> StatusCode {
        match self {
            Self::NotFound | Self::InvitationInvalid => StatusCode::NOT_FOUND,
            Self::MalformedRequest
            | Self::CeremonyExpired
            | Self::PasskeyRejected
            | Self::OidcFailed => StatusCode::BAD_REQUEST,
            Self::InvalidInput | Self::LayoutFailed | Self::PackageNotApproved => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            Self::PackageUnavailable | Self::MailFailed => StatusCode::BAD_GATEWAY,
            Self::Unauthenticated => StatusCode::UNAUTHORIZED,
            Self::Forbidden
            | Self::CsrfToken
            | Self::InvalidSetupToken
            | Self::OidcUnknownIdentity => StatusCode::FORBIDDEN,
            Self::SetupDone
            | Self::LastSignIn
            | Self::LastOwner
            | Self::OidcIdentityTaken
            | Self::OidcAlreadyLinked
            | Self::Archived
            | Self::StatusInUse
            | Self::HasTime
            | Self::Issued
            | Self::FollowUpNotAllowed
            | Self::QuoteNotAccepted
            | Self::QuoteDecided
            | Self::Billed
            | Self::NoUnbilledTime
            | Self::AlreadyCancelled
            | Self::BooksNotStarted
            | Self::BooksStarted
            | Self::AlreadyReversed
            | Self::AutomaticPosting
            | Self::NoLedgerAccount
            | Self::HasPayments
            | Self::BankMatched
            | Self::YearClosed
            | Self::HasAsset
            | Self::AssetBooked
            | Self::PrivateItemBooked
            | Self::AttachmentKept
            | Self::AttachmentReplaced
            | Self::DepreciationDue
            | Self::HasInvoices
            | Self::FinalInvoiceSettled
            | Self::PartialInvoicePartlyPaid
            | Self::DeductionsExceedInvoice
            | Self::FinalInvoiceInFull
            | Self::NumbersExhausted
            | Self::MailNotConfigured
            | Self::MirrorNotConfigured
            | Self::BackupNotConfigured
            | Self::NothingToDelete
            | Self::YearAnonymised
            | Self::AnonymisationNotDue => StatusCode::CONFLICT,
            Self::FileDeleted => StatusCode::GONE,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn key(self) -> String {
        format!("error.{}", snake_case(self))
    }
}

impl FieldError {
    pub const ALL: &[Self] = &[
        Self::Required,
        Self::TooLong,
        Self::InvalidFormat,
        Self::Pinned,
        Self::Locked,
        Self::NotShown,
        Self::Taken,
        Self::AfterBooksStart,
        Self::AboveDue,
    ];

    pub fn key(self) -> String {
        format!("field.{}", snake_case(self))
    }
}

fn snake_case(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .expect("unit variants serialize to strings")
}

impl ApiError {
    pub fn new(code: ErrorCode) -> Self {
        Self {
            status: code.status(),
            code,
            message: code.key(),
            fields: BTreeMap::new(),
            detail: None,
        }
    }

    pub fn fields(fields: BTreeMap<String, FieldError>) -> Self {
        Self {
            fields,
            ..Self::new(ErrorCode::InvalidInput)
        }
    }

    pub fn with_detail(self, detail: String) -> Self {
        Self {
            detail: Some(detail),
            ..self
        }
    }

    /// A layout that does not render, with Typst's errors as the detail.
    pub fn layout(error: crate::render::Error) -> Self {
        Self::new(ErrorCode::LayoutFailed).with_detail(error.to_string())
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("internal error: {error}");
        Self::new(ErrorCode::Internal)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, axum::Json(&self)).into_response()
    }
}

impl From<JsonRejection> for ApiError {
    fn from(_: JsonRejection) -> Self {
        Self::new(ErrorCode::MalformedRequest)
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        // raised by the trigger that keeps postings out of closed years
        if error
            .as_database_error()
            .is_some_and(|e| e.message().contains("the year is closed"))
        {
            return Self::new(ErrorCode::YearClosed);
        }
        Self::internal(error)
    }
}

/// `axum::Json` whose rejection uses the API's error format.
#[derive(FromRequest)]
#[from_request(via(axum::Json), rejection(ApiError))]
pub struct Json<T>(pub T);

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

impl From<QueryRejection> for ApiError {
    fn from(_: QueryRejection) -> Self {
        Self::new(ErrorCode::MalformedRequest)
    }
}

impl From<PathRejection> for ApiError {
    fn from(_: PathRejection) -> Self {
        Self::new(ErrorCode::NotFound)
    }
}

/// `axum::extract::Query` whose rejection uses the API's error format.
#[derive(FromRequestParts)]
#[from_request(via(axum::extract::Query), rejection(ApiError))]
pub struct Query<T>(pub T);

/// `axum::extract::Path` whose rejection uses the API's error format.
#[derive(FromRequestParts)]
#[from_request(via(axum::extract::Path), rejection(ApiError))]
pub struct Path<T>(pub T);
