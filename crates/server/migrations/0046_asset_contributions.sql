-- no-transaction
-- the life moves to months and its CHECK changes, which SQLite only allows by rebuilding the
-- table; foreign keys and the renaming checks are off while it is replaced
PRAGMA foreign_keys = OFF;
PRAGMA legacy_alter_table = ON;
BEGIN;

CREATE TABLE asset_new (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    -- the group of the Anlage AVEÜR it is listed in
    kind TEXT NOT NULL CHECK (kind IN ('intangible', 'vehicle', 'office', 'other')),
    -- the fixed-asset account it is carried on
    account_id INTEGER NOT NULL REFERENCES ledger_account (id),
    receipt_line_id INTEGER UNIQUE REFERENCES receipt_line (id),
    -- ISO date; for a contribution, the day it was contributed
    acquired TEXT NOT NULL,
    -- EUR cents it cost, VAT included where it can't be deducted; for a contribution its Einlagewert
    cost INTEGER NOT NULL CHECK (cost > 0),
    -- EUR cents without VAT, which the low-value limit is tested on
    net INTEGER NOT NULL CHECK (net > 0),
    method TEXT NOT NULL CHECK (method IN ('straight_line', 'low_value')),
    -- months, for straight-line depreciation; for a contribution the remaining life
    life_months INTEGER CHECK (life_months BETWEEN 1 AND 600),
    -- contributed after the books started, booked against Privateinlagen
    contributed INTEGER NOT NULL DEFAULT 0 CHECK (contributed IN (0, 1)),
    -- the private item it was until it was contributed
    private_item_id INTEGER UNIQUE REFERENCES private_item (id),
    -- ISO date; written off on that day
    disposed TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK ((method = 'straight_line') = (life_months IS NOT NULL)),
    CHECK (contributed OR private_item_id IS NULL),
    CHECK (NOT contributed OR receipt_line_id IS NULL)
) STRICT;

INSERT INTO asset_new (id, name, kind, account_id, receipt_line_id, acquired, cost, net, method,
    life_months, disposed, created_at, updated_at)
SELECT id, name, kind, account_id, receipt_line_id, acquired, cost, net, method, life_years * 12,
    disposed, created_at, updated_at FROM asset;

DROP TABLE asset;
ALTER TABLE asset_new RENAME TO asset;

COMMIT;
PRAGMA legacy_alter_table = OFF;
PRAGMA foreign_keys = ON;
