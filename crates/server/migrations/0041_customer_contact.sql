CREATE TABLE customer_contact (
    id INTEGER PRIMARY KEY,
    customer_id INTEGER NOT NULL REFERENCES customer (id),
    salutation TEXT CHECK (salutation IN ('mr', 'ms')),
    title TEXT,
    first_name TEXT,
    last_name TEXT NOT NULL,
    role TEXT,
    email TEXT,
    phone TEXT,
    mobile TEXT,
    note TEXT
) STRICT;

CREATE INDEX customer_contact_customer ON customer_contact (customer_id);
