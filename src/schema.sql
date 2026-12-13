PRAGMA application_id = 0x4f544147;
PRAGMA user_version = 1;
CREATE TABLE library(id TEXT PRIMARY KEY, actor TEXT NOT NULL);
CREATE TABLE documents(bucket INTEGER PRIMARY KEY CHECK(bucket BETWEEN 0 AND 16), image BLOB NOT NULL);

-- Local bindings never enter an Automerge document.
CREATE TABLE bindings(item TEXT PRIMARY KEY, kind TEXT NOT NULL, target TEXT NOT NULL,
    identity TEXT NOT NULL, UNIQUE(kind,target));

-- Everything below can be rebuilt from the documents.
CREATE TABLE labels(tag TEXT NOT NULL, label TEXT NOT NULL, lookup TEXT NOT NULL,
    current INTEGER NOT NULL, PRIMARY KEY(tag,label));
CREATE INDEX by_name ON labels(lookup);
CREATE TABLE items(id TEXT PRIMARY KEY, kind TEXT NOT NULL, bucket INTEGER NOT NULL);
CREATE INDEX by_bucket ON items(bucket);
CREATE TABLE links(token TEXT PRIMARY KEY, item TEXT NOT NULL, tag TEXT NOT NULL);
CREATE INDEX by_tag ON links(tag,item);
CREATE INDEX by_item ON links(item,tag);
