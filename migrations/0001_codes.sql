CREATE TABLE codes (
  id TEXT PRIMARY KEY,
  game TEXT NOT NULL,
  title TEXT NOT NULL,
  author TEXT NOT NULL DEFAULT '',
  code TEXT NOT NULL UNIQUE,
  rules TEXT NOT NULL,             -- JSON, for showing: [{name, when, keys}]
  clicks INTEGER NOT NULL DEFAULT 0,
  search TEXT NOT NULL,            -- everything that can be searched, in lower case
  created INTEGER NOT NULL,
  hidden INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX codes_shown ON codes (hidden, created DESC);

-- Who saved or reported what today, to limit both. "who" is an IP address hashed with a random
-- salt that is thrown away after the day, so it can't be turned back into an address.
CREATE TABLE salts (day INTEGER PRIMARY KEY, salt TEXT NOT NULL);
CREATE TABLE hits (day INTEGER NOT NULL, who TEXT NOT NULL, what TEXT NOT NULL, ref TEXT NOT NULL, PRIMARY KEY (day, who, what, ref));
-- Reports are only counted, not tied to anyone
CREATE TABLE reports (code_id TEXT PRIMARY KEY, n INTEGER NOT NULL);
