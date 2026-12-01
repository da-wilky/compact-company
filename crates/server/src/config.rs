use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use url::Url;

use crate::settings::Business;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    /// The address browsers use; passkeys are bound to its host.
    #[serde(default = "default_public_url")]
    pub public_url: Url,
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default)]
    pub storage: Storage,
    #[serde(default)]
    pub business: Business,
    pub oidc: Option<Oidc>,
    /// Reverse proxies whose X-Forwarded-For names the real client, e.g. `["127.0.0.1"]`.
    #[serde(default)]
    pub trusted_proxies: Vec<std::net::IpAddr>,
    /// Outgoing mail for sending documents; documents cannot be sent without it.
    pub smtp: Option<Smtp>,
    /// Where approved Typst packages are downloaded from.
    #[serde(default = "default_typst_packages")]
    pub typst_packages: Url,
    #[serde(default)]
    pub mirror: Mirror,
    pub backup: Option<Backup>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    pub s3: S3,
    /// Key prefix inside the bucket.
    #[serde(default)]
    pub prefix: String,
    /// The age public key backups are encrypted to (`age1…`); its identity is only needed to
    /// restore and belongs off this server.
    pub recipient: String,
    /// Time of day in the business's timezone.
    #[serde(default = "default_backup_time")]
    pub time: jiff::civil::Time,
    /// The newest snapshot of each of this many days is kept.
    #[serde(default = "default_keep_daily")]
    pub keep_daily: usize,
    /// The newest snapshot of each of this many months is kept.
    #[serde(default = "default_keep_monthly")]
    pub keep_monthly: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mirror {
    /// A readable copy of every stored document, such as a Nextcloud folder.
    pub webdav: Option<Webdav>,
    /// The language of folder and file names; the business language when unset.
    pub language: Option<crate::api::customers::Language>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Webdav {
    /// For Nextcloud `https://<host>/remote.php/dav/files/<user>/<folder>`.
    pub url: Url,
    pub username: String,
    /// For Nextcloud an app password.
    password_file: PathBuf,
    #[serde(skip)]
    pub password: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Oidc {
    pub issuer: Url,
    pub client_id: String,
    client_secret_file: PathBuf,
    #[serde(skip)]
    pub client_secret: String,
    /// Label of the sign-in button.
    #[serde(default = "default_oidc_name")]
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Smtp {
    pub host: String,
    #[serde(default = "default_smtp_port")]
    pub port: u16,
    #[serde(default)]
    pub security: SmtpSecurity,
    pub username: Option<String>,
    password_file: Option<PathBuf>,
    #[serde(skip)]
    pub password: Option<String>,
    /// Sender, such as `Example GmbH <rechnung@example.com>`.
    pub from: String,
    /// Gets a blind copy of every document sent, for the business's own records.
    pub bcc: Option<String>,
    /// Where replies go, if not to `from`.
    pub reply_to: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SmtpSecurity {
    /// TLS from the first byte, usually port 465.
    Tls,
    /// Upgraded with STARTTLS, usually port 587.
    #[default]
    Starttls,
    /// Plain text, only for a relay on the same host.
    None,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    pub s3: Option<S3>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3 {
    pub bucket: String,
    pub region: String,
    pub endpoint: Option<String>,
    pub access_key_id: String,
    secret_access_key_file: PathBuf,
    #[serde(skip)]
    pub secret_access_key: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot read {0}: {1}")]
    Read(PathBuf, std::io::Error),
    #[error("invalid config {0}: {1}")]
    Parse(PathBuf, toml::de::Error),
    #[error("public_url must be an origin such as https://cc.example.com, not {0}")]
    PublicUrl(Url),
    #[error("invalid number format in [business]: {}", .0.join(", "))]
    NumberFormats(Vec<&'static str>),
}

impl Default for Config {
    fn default() -> Self {
        toml::from_str("").expect("every config key has a default")
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = read(path)?;
        let mut config: Self =
            toml::from_str(&text).map_err(|e| Error::Parse(path.to_owned(), e))?;
        let url = &config.public_url;
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(Error::PublicUrl(url.clone()));
        }
        let invalid = config.business.invalid_number_formats();
        if !invalid.is_empty() {
            return Err(Error::NumberFormats(invalid));
        }
        if let Some(backup) = &mut config.backup {
            backup.s3.secret_access_key = read(&backup.s3.secret_access_key_file)?
                .trim_end()
                .to_owned();
        }
        if let Some(s3) = &mut config.storage.s3 {
            s3.secret_access_key = read(&s3.secret_access_key_file)?.trim_end().to_owned();
        }
        if let Some(smtp) = &mut config.smtp
            && let Some(file) = &smtp.password_file
        {
            smtp.password = Some(read(file)?.trim_end().to_owned());
        }
        if let Some(webdav) = &mut config.mirror.webdav {
            webdav.password = read(&webdav.password_file)?.trim_end().to_owned();
        }
        if let Some(oidc) = &mut config.oidc {
            oidc.client_secret = read(&oidc.client_secret_file)?.trim_end().to_owned();
        }
        Ok(config)
    }
}

fn read(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path).map_err(|e| Error::Read(path.to_owned(), e))
}

fn default_listen() -> SocketAddr {
    ([127, 0, 0, 1], 9440).into()
}

fn default_public_url() -> Url {
    "http://localhost:9440".parse().expect("valid URL")
}

fn default_data_dir() -> PathBuf {
    "data".into()
}

fn default_oidc_name() -> String {
    "Single sign-on".into()
}

fn default_typst_packages() -> Url {
    "https://packages.typst.org/".parse().expect("valid URL")
}

fn default_smtp_port() -> u16 {
    587
}

fn default_backup_time() -> jiff::civil::Time {
    jiff::civil::time(3, 0, 0, 0)
}

fn default_keep_daily() -> usize {
    7
}

fn default_keep_monthly() -> usize {
    12
}
