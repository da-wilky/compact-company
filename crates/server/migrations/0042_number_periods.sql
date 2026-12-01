-- a counter runs per period of its format's smallest date part: 0, yyyy, yyyymm or yyyymmdd
ALTER TABLE number_range RENAME COLUMN year TO period;

-- customer numbers take an owner-set format like the document ranges
INSERT INTO number_range (name, period, last) SELECT name, 0, last FROM sequence WHERE name = 'customer';
DROP TABLE sequence;
