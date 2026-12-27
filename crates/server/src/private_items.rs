use std::collections::BTreeSet;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use utoipa::ToSchema;

use crate::{
    books::{self, Line, NewPosting, Source},
    rules::{Error, role, round},
};

/// The highest business share a private item may have; above it, it is Betriebsvermögen
/// (R 4.2 Abs. 1 Satz 4 EStR).
pub const MAX_PERCENT: i16 = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct Share {
    /// YYYY-MM, from which the percentage holds until the next share.
    pub month: String,
    pub percent: i16,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct PrivateItem {
    pub id: i64,
    pub name: String,
    /// ISO date.
    pub acquired: String,
    /// EUR cents.
    pub cost: i64,
    pub life_years: i16,
    #[serde(skip)]
    pub file: Option<String>,
    pub file_name: Option<String>,
    #[serde(skip)]
    pub file_type: Option<String>,
    /// ISO date it was contributed as a fixed asset; its Nutzungseinlage ends the month before.
    pub contributed: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Oldest first.
    #[sqlx(skip)]
    pub shares: Vec<Share>,
}

/// A month counted from year 0, so that months compare and subtract.
pub fn month_index(value: &str) -> Option<i32> {
    let (year, month) = value.get(..7)?.split_once('-')?;
    let (year, month): (i32, i32) = (year.parse().ok()?, month.parse().ok()?);
    (year.to_string().len() == 4 && (1..=12).contains(&month)).then_some(year * 12 + month - 1)
}

impl PrivateItem {
    fn first_month(&self) -> i32 {
        month_index(&self.acquired).expect("dates are stored as ISO dates")
    }

    fn life_months(&self) -> i32 {
        i32::from(self.life_years) * 12
    }

    /// The last month of its life or before it was contributed, the month of purchase counting in
    /// full (§ 7 Abs. 1 Satz 4 EStG).
    fn last_month(&self) -> i32 {
        let end = self.first_month() + self.life_months() - 1;
        self.contributed
            .as_deref()
            .and_then(month_index)
            .map_or(end, |c| end.min(c - 1))
    }

    fn percent(&self, month: i32) -> i64 {
        self.shares
            .iter()
            .rev()
            .find(|s| month_index(&s.month).is_some_and(|m| m <= month))
            .map_or(0, |s| i64::from(s.percent))
    }

    fn months(&self, year: i16) -> std::ops::RangeInclusive<i32> {
        let year = i32::from(year);
        (year * 12).max(self.first_month())..=(year * 12 + 11).min(self.last_month())
    }

    /// Its whole depreciation in `year`, as if it were a fixed asset.
    pub fn depreciation(&self, year: i16) -> i64 {
        let through = |year: i16| {
            let months =
                (i32::from(year) * 12 + 11).min(self.last_month()) - self.first_month() + 1;
            round(
                Decimal::from(self.cost) * Decimal::from(months.max(0))
                    / Decimal::from(self.life_months()),
            )
        };
        through(year) - through(year - 1)
    }

    /// The business share of its depreciation in `year`: the Nutzungseinlage booked.
    pub fn business(&self, year: i16) -> i64 {
        let percent: i64 = self.months(year).map(|m| self.percent(m)).sum();
        round(
            Decimal::from(self.cost) * Decimal::from(percent)
                / Decimal::from(self.life_months() * 100),
        )
    }

    /// The years of its life, first to last.
    pub fn life(&self) -> std::ops::RangeInclusive<i16> {
        let year = |m: i32| i16::try_from(m / 12).expect("years fit");
        year(self.first_month())..=year(self.last_month())
    }

    /// The years with a Nutzungseinlage to book.
    pub fn years(&self) -> Vec<i16> {
        self.life().filter(|y| self.business(*y) != 0).collect()
    }

    /// Contributed on `date`: its cost less the depreciation of the months before, which caps the
    /// Einlagewert within three years of the purchase (§ 6 Abs. 1 Nr. 5 Sätze 1 and 2 EStG), and
    /// the months of its life left.
    pub fn contribution(&self, date: &str) -> (i64, i16) {
        let month = month_index(date).expect("dates are checked first");
        let elapsed = (month - self.first_month()).clamp(0, self.life_months());
        let written_off = round(
            Decimal::from(self.cost) * Decimal::from(elapsed) / Decimal::from(self.life_months()),
        );
        let left = i16::try_from(self.life_months() - elapsed).expect("lives fit");
        (self.cost - written_off, left)
    }
}

async fn load(
    db: &mut SqliteConnection,
    mut items: Vec<PrivateItem>,
) -> Result<Vec<PrivateItem>, sqlx::Error> {
    for item in &mut items {
        item.shares = sqlx::query_as(
            "SELECT month, percent FROM private_item_share WHERE private_item_id = ? ORDER BY month",
        )
        .bind(item.id)
        .fetch_all(&mut *db)
        .await?;
    }
    Ok(items)
}

pub async fn all(db: &mut SqliteConnection) -> Result<Vec<PrivateItem>, sqlx::Error> {
    let items = sqlx::query_as(
        "SELECT i.*, (SELECT a.acquired FROM asset a WHERE a.private_item_id = i.id) AS contributed
         FROM private_item i ORDER BY i.acquired, i.id",
    )
    .fetch_all(&mut *db)
    .await?;
    load(db, items).await
}

pub async fn find(db: &mut SqliteConnection, id: i64) -> Result<Option<PrivateItem>, sqlx::Error> {
    let item = sqlx::query_as(
        "SELECT i.*, (SELECT a.acquired FROM asset a WHERE a.private_item_id = i.id) AS contributed
         FROM private_item i WHERE i.id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    Ok(load(db, item.into_iter().collect()).await?.pop())
}

/// The years a Nutzungseinlage of the item is booked in and not reversed.
pub async fn booked_years(
    db: &mut SqliteConnection,
    id: i64,
) -> Result<BTreeSet<i16>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT DISTINCT CAST(substr(date, 1, 4) AS INTEGER) FROM posting p
         WHERE private_item_id = ? AND reverses_id IS NULL
           AND NOT EXISTS (SELECT 1 FROM posting r WHERE r.reverses_id = p.id)",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .map(|years| years.into_iter().collect())
}

/// The years from `from` through `through` in which the item has a Nutzungseinlage unbooked.
pub async fn due(
    db: &mut SqliteConnection,
    item: &PrivateItem,
    from: i16,
    through: i16,
) -> Result<Vec<i16>, sqlx::Error> {
    let booked = booked_years(db, item.id).await?;
    Ok(item
        .years()
        .into_iter()
        .filter(|y| (from..=through).contains(y) && !booked.contains(y))
        .collect())
}

/// Books the item's Nutzungseinlage of `year` on 31.12.: expense against Privateinlagen.
pub async fn book(
    tx: &mut SqliteConnection,
    user_id: i64,
    item: &PrivateItem,
    year: i16,
) -> Result<(), Error> {
    let amount = item.business(year);
    let expense = role(tx, "expenses").await?;
    let deposits = role(tx, "private_deposits").await?;
    books::book(
        tx,
        user_id,
        NewPosting {
            date: format!("{year}-12-31"),
            description: format!("Nutzungseinlage {year} {}", item.name),
            lines: vec![
                Line {
                    account_id: expense,
                    amount,
                },
                Line {
                    account_id: deposits,
                    amount: -amount,
                },
            ],
            source: Source {
                private_item_id: Some(item.id),
                ..Source::default()
            },
        },
        None,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(acquired: &str, cost: i64, life_years: i16, shares: &[(&str, i16)]) -> PrivateItem {
        PrivateItem {
            id: 1,
            name: "Laptop".to_owned(),
            acquired: acquired.to_owned(),
            cost,
            life_years,
            file: None,
            file_name: None,
            file_type: None,
            contributed: None,
            created_at: 0,
            updated_at: 0,
            shares: shares
                .iter()
                .map(|(month, percent)| Share {
                    month: (*month).to_owned(),
                    percent: *percent,
                })
                .collect(),
        }
    }

    #[test]
    fn the_business_share_follows_the_months_it_holds_in() {
        let laptop = item(
            "2026-03-17",
            144_000,
            3,
            &[("2026-08", 30), ("2027-04", 45)],
        );
        assert_eq!(laptop.years(), vec![2026, 2027, 2028, 2029]);
        assert_eq!(laptop.depreciation(2026), 40_000);
        assert_eq!(laptop.business(2026), 6_000);
        assert_eq!(laptop.business(2027), 19_800);
        assert_eq!(laptop.business(2028), 21_600);
        assert_eq!(laptop.business(2029), 3_600);
        assert_eq!(laptop.business(2030), 0);
    }

    #[test]
    fn each_year_is_rounded_on_its_own() {
        let phone = item(
            "2026-06-09",
            125_000,
            3,
            &[("2026-09", 35), ("2027-03", 50)],
        );
        assert_eq!(phone.business(2026), 4_861);
        assert_eq!(phone.business(2027), 19_792);
        assert_eq!(phone.business(2028), 20_833);
        assert_eq!(phone.business(2029), 8_681);
        let whole: i64 = phone.life().map(|y| phone.depreciation(y)).sum();
        assert_eq!(whole, 125_000);
    }

    #[test]
    fn a_contribution_ends_the_nutzungseinlage_with_the_month_before() {
        let mut laptop = item(
            "2026-03-17",
            144_000,
            3,
            &[("2026-08", 30), ("2027-04", 45)],
        );
        assert_eq!(laptop.contribution("2027-07-01"), (80_000, 20));
        laptop.contributed = Some("2027-07-01".to_owned());
        assert_eq!(laptop.years(), vec![2026, 2027]);
        assert_eq!(laptop.business(2027), 3 * 1_200 + 3 * 1_800);
        assert_eq!(laptop.depreciation(2027), 6 * 4_000);
    }

    #[test]
    fn without_a_share_nothing_is_booked() {
        let tablet = item("2026-01-10", 50_000, 2, &[]);
        assert!(tablet.years().is_empty());
    }

    #[test]
    fn months_parse_as_year_and_month() {
        assert_eq!(month_index("2026-01"), Some(2026 * 12));
        assert_eq!(month_index("2026-12-31"), Some(2026 * 12 + 11));
        assert_eq!(month_index("2026-13"), None);
        assert_eq!(month_index("26-01"), None);
    }
}
