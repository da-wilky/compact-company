use std::{
    collections::HashMap,
    io::{Read, Write},
    path::PathBuf,
    process::Stdio,
    str::FromStr,
    sync::{Arc, LazyLock, OnceLock},
};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use rust_decimal::Decimal;
use rustix::process::{Resource, Rlimit, setrlimit};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Semaphore,
};
use typst::{
    Library, LibraryExt, World,
    diag::{FileError, FileResult, Severity, SourceDiagnostic},
    foundations::{Bytes, Datetime, Duration},
    layout::FrameItem,
    syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot, package::PackageSpec},
    text::{Font, FontBook},
    utils::LazyHash,
};
use typst_layout::PagedDocument;
use typst_pdf::{PdfOptions, PdfStandard, PdfStandards};

use crate::{
    api::customers::Language,
    documents::{Data, Kind},
};

/// The helper library every layout imports as `/cc.typ`.
pub const LIBRARY: &str = include_str!("../typst/cc.typ");
const MAIN: &str = include_str!("../typst/main.typ");
pub const BUILT_IN: &str = include_str!("../typst/builtin.typ");

static FONTS: LazyLock<Vec<Font>> = LazyLock::new(|| {
    typst_assets::fonts()
        .flat_map(|data| Font::iter(Bytes::new(data)))
        .collect()
});

static LIB: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));

/// A layout's Typst source with the files it may read: images under `/assets/`, its fonts, and
/// the approved packages it imports.
#[derive(Clone, Default)]
pub struct Layout {
    /// None for the built-in layout.
    pub name: Option<String>,
    pub source: String,
    pub assets: HashMap<String, Bytes>,
    pub fonts: Vec<Bytes>,
    pub packages: HashMap<PackageSpec, HashMap<String, Bytes>>,
}

impl Layout {
    pub fn built_in() -> Self {
        Self {
            source: BUILT_IN.to_owned(),
            ..Self::default()
        }
    }

    /// Reads `layout.typ` with the files next to it, as the upload takes them: fonts by their
    /// extension, everything else under `/assets/`.
    pub fn from_dir(dir: &std::path::Path) -> std::io::Result<Self> {
        let mut layout = Self {
            source: std::fs::read_to_string(dir.join("layout.typ"))?,
            ..Self::default()
        };
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !path.is_file() || name == "layout.typ" || name.ends_with(".md") {
                continue;
            }
            let bytes = Bytes::new(std::fs::read(&path)?);
            if is_font(&name) {
                layout.fonts.push(bytes);
            } else {
                layout.assets.insert(name, bytes);
            }
        }
        Ok(layout)
    }
}

/// Whether an uploaded file is a font, by its extension.
pub fn is_font(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".ttf", ".otf", ".ttc", ".otc"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// An attachment embedded in the PDF, such as the e-invoice XML.
pub struct Attachment {
    pub name: String,
    pub description: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}", .0.join("\n"))]
    Typst(Vec<String>),
    #[error("cannot serialize the data: {0}")]
    Data(#[from] serde_json::Error),
    #[error("the layout took longer than {} seconds", TIME_LIMIT.as_secs())]
    TimedOut,
    #[error("the layout stopped rendering, for example by using too much memory")]
    Stopped,
    #[error("cannot run the renderer: {0}")]
    Worker(#[from] std::io::Error),
}

struct DocWorld {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main: FileId,
    files: HashMap<FileId, Bytes>,
    today: Option<Datetime>,
}

fn project(path: &str) -> FileId {
    FileId::new(RootedPath::new(
        VirtualRoot::Project,
        VirtualPath::new(path).expect("app paths are valid"),
    ))
}

impl DocWorld {
    fn new(layout: &Layout, data: &Data, attachments: &[Attachment]) -> Result<Self, Error> {
        let mut files = HashMap::new();
        let mut text = |path: &str, text: String| {
            files.insert(project(path), Bytes::from_string(text));
        };
        text("/main.typ", MAIN.to_owned());
        text("/cc.typ", LIBRARY.to_owned());
        text("/layout.typ", layout.source.clone());
        text("/data.json", serde_json::to_string(data)?);
        let attached: Vec<_> = attachments
            .iter()
            .map(|a| serde_json::json!({ "name": a.name, "description": a.description }))
            .collect();
        text("/attachments.json", serde_json::to_string(&attached)?);
        for attachment in attachments {
            files.insert(
                project(&format!("/{}", attachment.name)),
                Bytes::new(attachment.bytes.clone()),
            );
        }
        for (name, bytes) in &layout.assets {
            if let Ok(path) = VirtualPath::new(format!("/assets/{name}")) {
                files.insert(
                    FileId::new(RootedPath::new(VirtualRoot::Project, path)),
                    bytes.clone(),
                );
            }
        }
        for (spec, package) in &layout.packages {
            for (name, bytes) in package {
                if let Ok(path) = VirtualPath::new(name) {
                    files.insert(
                        FileId::new(RootedPath::new(VirtualRoot::Package(spec.clone()), path)),
                        bytes.clone(),
                    );
                }
            }
        }
        let fonts: Vec<Font> = FONTS
            .iter()
            .cloned()
            .chain(
                layout
                    .fonts
                    .iter()
                    .flat_map(|data| Font::iter(data.clone())),
            )
            .collect();
        let today = data
            .issue_date
            .as_deref()
            .and_then(|d| d.parse::<jiff::civil::Date>().ok())
            .and_then(|d| {
                Datetime::from_ymd(
                    d.year().into(),
                    d.month().unsigned_abs(),
                    d.day().unsigned_abs(),
                )
            });
        Ok(Self {
            book: LazyHash::new(FontBook::from_fonts(&fonts)),
            fonts,
            main: project("/main.typ"),
            files,
            today,
        })
    }
}

impl DocWorld {
    /// A document of the app's own, such as the process documentation, from its data.
    fn report(source: &str, data: &serde_json::Value) -> Self {
        let files = HashMap::from([
            (project("/main.typ"), Bytes::from_string(source.to_owned())),
            (project("/data.json"), Bytes::from_string(data.to_string())),
        ]);
        let fonts = FONTS.clone();
        Self {
            book: LazyHash::new(FontBook::from_fonts(&fonts)),
            fonts,
            main: project("/main.typ"),
            files,
            today: None,
        }
    }
}

/// Lays out a document of the app's own; CPU-bound like [`render`].
pub fn report(source: &str, data: &serde_json::Value) -> Result<Rendered, Error> {
    compile(&DocWorld::report(source, data))
}

impl World for DocWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIB
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        let bytes = self.file(id)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| FileError::InvalidUtf8)?;
        Ok(Source::new(id, text.to_owned()))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.files
            .get(&id)
            .cloned()
            .ok_or_else(|| FileError::NotFound(id.get().vpath().get_with_slash().into()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        self.today
    }
}

/// A laid-out document as PDF/A-3b, with all its text without whitespace for checking what a
/// layout shows.
pub struct Rendered {
    pub pdf: Vec<u8>,
    pub text: String,
}

fn text(document: &PagedDocument) -> String {
    fn walk(frame: &typst::layout::Frame, out: &mut String) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(group) => walk(&group.frame, out),
                FrameItem::Text(text) => {
                    out.extend(text.text.chars().filter(|c| !c.is_whitespace()))
                }
                _ => {}
            }
        }
    }
    let mut out = String::new();
    for page in document.pages() {
        walk(&page.frame, &mut out);
    }
    out
}

/// PDF/A-3b, the standard e-invoices embed their XML in.
fn pdf(document: &PagedDocument, created: Datetime) -> Result<Vec<u8>, Error> {
    let options = PdfOptions {
        standards: PdfStandards::new(&[PdfStandard::A_3b])
            .map_err(|e| Error::Typst(vec![e.message().to_string()]))?,
        timestamp: Some(typst_pdf::Timestamp::new_utc(created)),
        ..PdfOptions::default()
    };
    typst_pdf::pdf(document, &options).map_err(messages)
}

fn messages(diagnostics: impl IntoIterator<Item = SourceDiagnostic>) -> Error {
    Error::Typst(
        diagnostics
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| {
                let hints: String = d
                    .hints
                    .iter()
                    .map(|h| format!(" (hint: {})", h.v))
                    .collect();
                format!("{}{hints}", d.message)
            })
            .collect(),
    )
}

/// Lays out `data` with `layout`; CPU-bound, so callers run it on a blocking thread.
pub fn render(layout: &Layout, data: &Data, attachments: &[Attachment]) -> Result<Rendered, Error> {
    compile(&DocWorld::new(layout, data, attachments)?)
}

fn compile(world: &DocWorld) -> Result<Rendered, Error> {
    let document = typst::compile::<PagedDocument>(world)
        .output
        .map_err(messages)?;
    let now = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::UTC);
    let created = Datetime::from_ymd_hms(
        now.year().into(),
        now.month().unsigned_abs(),
        now.day().unsigned_abs(),
        now.hour().unsigned_abs(),
        now.minute().unsigned_abs(),
        now.second().unsigned_abs(),
    )
    .expect("the clock gives a valid date");
    Ok(Rendered {
        pdf: pdf(&document, created)?,
        text: text(&document),
    })
}

/// What a document must show, by the field it comes from: § 14 Abs. 4 UStG for invoices and
/// § 35a GmbHG for every business letter of a UG or GmbH.
pub fn mandatory(data: &Data) -> Vec<(String, Vec<String>)> {
    let mut needles: Vec<(String, Vec<String>)> = Vec::new();
    let mut need = |key: &str, values: Vec<String>| {
        let values: Vec<String> = values
            .into_iter()
            .map(|v| v.chars().filter(|c| !c.is_whitespace()).collect::<String>())
            .filter(|v| !v.is_empty())
            .collect();
        if !values.is_empty() {
            needles.push((key.to_owned(), values));
        }
    };
    let b = &data.business;
    for (key, value) in [
        ("business.name", &b.name),
        ("business.street", &b.street),
        ("business.postcode", &b.postcode),
        ("business.city", &b.city),
        ("business.legal_form", &b.legal_form),
    ] {
        need(key, value.iter().cloned().collect());
    }
    if b.legal_form.is_some() {
        for (key, value) in [
            ("business.register_court", &b.register_court),
            ("business.register_number", &b.register_number),
            ("business.managing_directors", &b.managing_directors),
        ] {
            need(key, value.iter().cloned().collect());
        }
    }
    let c = &data.customer;
    need("customer.name", vec![c.name.clone()]);
    for (key, value) in [
        ("customer.street", &c.street),
        ("customer.postcode", &c.postcode),
        ("customer.city", &c.city),
    ] {
        need(key, value.iter().cloned().collect());
    }
    need("number", data.number.iter().cloned().collect());
    let lang = data.language;
    need(
        "issue_date",
        data.issue_date.iter().map(|d| date(d, lang)).collect(),
    );
    if let Some(dunning) = &data.dunning {
        need(
            "dunning.invoice_number",
            vec![dunning.invoice_number.clone()],
        );
        need("dunning.amount_due", vec![amount(dunning.amount_due, lang)]);
        need(
            "dunning.pay_until",
            dunning.pay_until.iter().map(|d| date(d, lang)).collect(),
        );
    }
    if !matches!(data.kind, Kind::Invoice | Kind::Cancellation) {
        return needles;
    }
    need(
        "business.tax_number",
        b.vat_id.iter().chain(&b.tax_number).cloned().collect(),
    );
    for (i, line) in data.lines.iter().enumerate() {
        let first = line.description.lines().next().unwrap_or_default();
        need(
            &format!("lines.{i}.description"),
            vec![first.chars().take(40).collect()],
        );
        need(
            &format!("lines.{i}.quantity"),
            vec![number(line.quantity, lang)],
        );
        // not a legal duty for a discount already in the net (UStAE 14.5 Abs. 19), but the
        // e-invoice carries it as an allowance and quantity × price must add up to the amount
        if let Some(discount) = &line.discount {
            need(
                &format!("lines.{i}.discount"),
                vec![amount(discount.amount.abs(), lang)],
            );
        }
    }
    if let Some(discount) = &data.discount {
        need("discount", vec![amount(discount.amount.abs(), lang)]);
        if discount.vat.len() > 1 && !b.small_business {
            for share in &discount.vat {
                need("discount.vat", vec![amount(share.amount.abs(), lang)]);
            }
        }
    }
    if let Some((from, to)) = data.service_from.as_deref().zip(data.service_to.as_deref()) {
        need("service_period", vec![date(from, lang)]);
        need("service_period", vec![date(to, lang)]);
    }
    if let Some(totals) = &data.totals {
        need("totals.net", vec![amount(totals.net, lang)]);
        need("totals.gross", vec![amount(totals.gross, lang)]);
        if let Some(due) = totals.due {
            need("totals.due", vec![amount(due, lang)]);
        }
    }
    // § 14 Abs. 5 UStG: each deducted partial invoice with its amounts and their VAT
    for (i, deduction) in data.deductions.iter().enumerate() {
        need(
            &format!("deductions.{i}.number"),
            vec![deduction.number.clone()],
        );
        for group in &deduction.vat {
            need(
                &format!("deductions.{i}.net"),
                vec![amount(group.net, lang)],
            );
            if !b.small_business {
                need(
                    &format!("deductions.{i}.tax"),
                    vec![amount(group.tax, lang)],
                );
            }
        }
    }
    if b.small_business {
        need("small_business", vec!["§ 19 UStG".to_owned()]);
    } else {
        for vat in &data.vat {
            need("vat.rate", vec![format!("{}%", number(vat.rate, lang))]);
            need("vat.tax", vec![amount(vat.tax, lang)]);
        }
    }
    needles
}

/// The fields of `data` that the rendered text does not show.
pub fn missing(data: &Data, rendered: &Rendered) -> Vec<String> {
    let text = &rendered.text;
    let mut missing: Vec<String> = mandatory(data)
        .into_iter()
        .filter(|(_, values)| !values.iter().any(|v| text.contains(v.as_str())))
        .map(|(key, _)| key)
        .collect();
    missing.dedup();
    missing
}

/// Formats like `cc.amount` in `cc.typ`: two decimals, grouped thousands.
pub fn amount(value: Decimal, lang: Language) -> String {
    let cents = (value * Decimal::ONE_HUNDRED).round();
    let negative = cents.is_sign_negative() && !cents.is_zero();
    let cents = cents.abs().to_string();
    let cents = format!("{cents:0>3}");
    let (whole, fraction) = cents.split_at(cents.len() - 2);
    let (group, point) = separators(lang);
    format!(
        "{}{}{point}{fraction}",
        if negative { "-" } else { "" },
        grouped(whole, group)
    )
}

/// Formats like `cc.number` in `cc.typ`: no trailing zeros, grouped thousands.
pub fn number(value: Decimal, lang: Language) -> String {
    let text = value.normalize().abs().to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let (group, point) = separators(lang);
    let sign = if value.is_sign_negative() && !value.is_zero() {
        "-"
    } else {
        ""
    };
    if fraction.is_empty() {
        format!("{sign}{}", grouped(whole, group))
    } else {
        format!("{sign}{}{point}{fraction}", grouped(whole, group))
    }
}

fn separators(lang: Language) -> (char, char) {
    match lang {
        Language::De => ('.', ','),
        Language::En => (',', '.'),
    }
}

fn grouped(digits: &str, separator: char) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(c);
    }
    out
}

/// Formats like `cc.date` in `cc.typ`: `31.12.2026` or `31 December 2026`.
pub fn date(iso: &str, lang: Language) -> String {
    let Ok(date) = iso.parse::<jiff::civil::Date>() else {
        return iso.to_owned();
    };
    match lang {
        Language::De => format!("{:02}.{:02}.{}", date.day(), date.month(), date.year()),
        Language::En => {
            const MONTHS: [&str; 12] = [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ];
            let month = MONTHS[usize::try_from(date.month() - 1).expect("months are 1 to 12")];
            format!("{} {month} {}", date.day(), date.year())
        }
    }
}

/// How long an uploaded layout may take; Typst cannot be interrupted, so the worker is killed.
const TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);
const CPU_SECONDS: u64 = 60;
const MEMORY_BYTES: u64 = 4 << 30;
const MAX_OUTPUT: u64 = 256 << 20;

static WORKER: OnceLock<PathBuf> = OnceLock::new();
static RENDERS: LazyLock<Semaphore> = LazyLock::new(|| {
    Semaphore::new(std::thread::available_parallelism().map_or(2, std::num::NonZero::get))
});

/// The program run as render worker, this one by default; the first call decides.
pub fn set_worker(path: PathBuf) {
    let _ = WORKER.set(path);
}

/// What the worker renders, with every file base64-encoded.
#[derive(Serialize, Deserialize)]
struct Job {
    source: String,
    assets: Vec<(String, String)>,
    fonts: Vec<String>,
    packages: Vec<(String, Vec<(String, String)>)>,
    data: Data,
    attachments: Vec<(String, String, String)>,
}

#[derive(Serialize, Deserialize)]
enum Outcome {
    Rendered { pdf: String, text: String },
    Failed(Vec<String>),
}

fn decode(text: &str) -> Result<Vec<u8>, Error> {
    BASE64
        .decode(text)
        .map_err(|e| Error::Worker(std::io::Error::other(e)))
}

/// Renders in a worker process that is killed past [`TIME_LIMIT`] and cannot outgrow its
/// memory and CPU limits, so an uploaded layout can neither hang nor exhaust the server.
pub async fn render_isolated(
    layout: Arc<Layout>,
    data: Data,
    attachments: Vec<Attachment>,
) -> Result<(Rendered, Data), Error> {
    let encode = |bytes: &[u8]| BASE64.encode(bytes);
    let job = Job {
        source: layout.source.clone(),
        assets: layout
            .assets
            .iter()
            .map(|(name, bytes)| (name.clone(), encode(bytes)))
            .collect(),
        fonts: layout.fonts.iter().map(|bytes| encode(bytes)).collect(),
        packages: layout
            .packages
            .iter()
            .map(|(spec, files)| {
                let files = files
                    .iter()
                    .map(|(name, bytes)| (name.clone(), encode(bytes)))
                    .collect();
                (spec.to_string(), files)
            })
            .collect(),
        data,
        attachments: attachments
            .iter()
            .map(|a| (a.name.clone(), a.description.clone(), encode(&a.bytes)))
            .collect(),
    };
    let input = serde_json::to_vec(&job)?;
    let _permit = RENDERS.acquire().await.expect("the semaphore stays open");
    let worker = match WORKER.get() {
        Some(path) => path.clone(),
        None => std::env::current_exe()?,
    };
    let mut child = tokio::process::Command::new(worker)
        .arg("render-worker")
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let run = async {
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        // a worker that dies early closes its pipe; its exit status tells why
        let _ = stdin.write_all(&input).await;
        drop(stdin);
        let mut output = Vec::new();
        stdout.take(MAX_OUTPUT + 1).read_to_end(&mut output).await?;
        if output.len() as u64 > MAX_OUTPUT {
            return Err(Error::Stopped);
        }
        if !child.wait().await?.success() {
            return Err(Error::Stopped);
        }
        Ok(output)
    };
    let output = match tokio::time::timeout(TIME_LIMIT, run).await {
        Ok(output) => output,
        Err(_) => Err(Error::TimedOut),
    };
    if output.is_err() {
        let _ = child.kill().await;
    }
    match serde_json::from_slice(&output?)? {
        Outcome::Rendered { pdf, text } => Ok((
            Rendered {
                pdf: decode(&pdf)?,
                text,
            },
            job.data,
        )),
        Outcome::Failed(messages) => Err(Error::Typst(messages)),
    }
}

/// The worker's side of [`render_isolated`]: limits itself, then reads a job from stdin and
/// writes the outcome to stdout.
pub fn work() -> Result<(), Box<dyn std::error::Error>> {
    setrlimit(
        Resource::As,
        Rlimit {
            current: Some(MEMORY_BYTES),
            maximum: Some(MEMORY_BYTES),
        },
    )?;
    setrlimit(
        Resource::Cpu,
        Rlimit {
            current: Some(CPU_SECONDS),
            maximum: Some(CPU_SECONDS),
        },
    )?;
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input)?;
    let job: Job = serde_json::from_slice(&input)?;
    let outcome = match job_layout(&job)
        .and_then(|(layout, attachments)| render(&layout, &job.data, &attachments))
    {
        Ok(rendered) => Outcome::Rendered {
            pdf: BASE64.encode(&rendered.pdf),
            text: rendered.text,
        },
        Err(Error::Typst(messages)) => Outcome::Failed(messages),
        Err(e) => Outcome::Failed(vec![e.to_string()]),
    };
    std::io::stdout().write_all(&serde_json::to_vec(&outcome)?)?;
    Ok(())
}

fn job_layout(job: &Job) -> Result<(Layout, Vec<Attachment>), Error> {
    let bytes = |text: &str| decode(text).map(Bytes::new);
    let mut packages = HashMap::new();
    for (spec, files) in &job.packages {
        let spec = PackageSpec::from_str(spec)
            .map_err(|e| Error::Worker(std::io::Error::other(e.to_string())))?;
        let files = files
            .iter()
            .map(|(name, text)| Ok((name.clone(), bytes(text)?)))
            .collect::<Result<_, Error>>()?;
        packages.insert(spec, files);
    }
    let layout = Layout {
        name: None,
        source: job.source.clone(),
        assets: job
            .assets
            .iter()
            .map(|(name, text)| Ok((name.clone(), bytes(text)?)))
            .collect::<Result<_, Error>>()?,
        fonts: job
            .fonts
            .iter()
            .map(|text| bytes(text))
            .collect::<Result<_, _>>()?,
        packages,
    };
    let attachments = job
        .attachments
        .iter()
        .map(|(name, description, text)| {
            Ok(Attachment {
                name: name.clone(),
                description: description.clone(),
                bytes: decode(text)?,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok((layout, attachments))
}
