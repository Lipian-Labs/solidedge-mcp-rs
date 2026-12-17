// SPDX-License-Identifier: MIT OR Apache-2.0
//! The database schema.
//!
//! Signatures (from [`Library`](crate::idl::Library) values) fill `libraries`, `types`,
//! `members`, `params`, `enum_values`, `coclass_interfaces` and `constants`. Help pages fill
//! `docs` and the tables hanging off it; `finish` links each doc to the signature row it
//! documents (`types.doc_id`, `members.doc_id`, `libraries.doc_id`) or flags it unmatched. The
//! table of contents, topics and samples have their own tables. `items` lists everything a search
//! can return, one row per logical object, and `search` is a contentless FTS5 index over it whose
//! rowid is the `items` id.

/// The `PRAGMA application_id` of an index file ("SEIX"); a file without it is not an index.
pub(crate) const APPLICATION_ID: i32 = 0x5345_4958;

/// The schema, run once on an empty database inside the build transaction.
pub(crate) const SCHEMA: &str = r"
CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE libraries (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL COLLATE NOCASE,
    uuid        TEXT,
    version     TEXT,
    help_string TEXT,
    imports     TEXT NOT NULL,
    help_label  TEXT COLLATE NOCASE,
    doc_id      INTEGER
);
CREATE INDEX libraries_name ON libraries(name);

-- kind: interface | dispinterface | coclass | enum | alias | struct | union | module.
-- group_id: the type that answers for this one (a dispinterface and its vtable twin share it;
-- a type without a twin is its own group). events = 1 for interfaces a coclass lists as source.
CREATE TABLE types (
    id           INTEGER PRIMARY KEY,
    library_id   INTEGER NOT NULL REFERENCES libraries(id),
    position     INTEGER NOT NULL,
    name         TEXT NOT NULL COLLATE NOCASE,
    kind         TEXT NOT NULL,
    uuid         TEXT,
    base         TEXT,
    help_string  TEXT,
    flags        INTEGER NOT NULL,
    alias_target TEXT,
    group_id     INTEGER,
    events       INTEGER NOT NULL DEFAULT 0,
    doc_id       INTEGER
);
CREATE INDEX types_name ON types(name);
CREATE INDEX types_group ON types(group_id);

-- One row per logical member: a property's get/put/putref accessors are merged into one row.
-- kind: method | property; access: read-only | read-write | write-only for properties.
-- accessors: the accessor kinds declared, e.g. 'get put'.
CREATE TABLE members (
    id          INTEGER PRIMARY KEY,
    type_id     INTEGER NOT NULL REFERENCES types(id),
    position    INTEGER NOT NULL,
    name        TEXT NOT NULL COLLATE NOCASE,
    kind        TEXT NOT NULL,
    access      TEXT,
    accessors   TEXT NOT NULL,
    dispid      INTEGER,
    return_type TEXT,
    flags       INTEGER NOT NULL,
    help_string TEXT,
    signature   TEXT NOT NULL,
    doc_id      INTEGER
);
CREATE INDEX members_type ON members(type_id, name);
CREATE INDEX members_name ON members(name);

CREATE TABLE params (
    member_id     INTEGER NOT NULL REFERENCES members(id),
    position      INTEGER NOT NULL,
    name          TEXT NOT NULL,
    type_text     TEXT NOT NULL,
    direction     TEXT NOT NULL,
    optional      INTEGER NOT NULL,
    default_value TEXT
);
CREATE INDEX params_owner ON params(member_id, position);

CREATE TABLE enum_values (
    id          INTEGER PRIMARY KEY,
    type_id     INTEGER NOT NULL REFERENCES types(id),
    position    INTEGER NOT NULL,
    name        TEXT NOT NULL COLLATE NOCASE,
    value       INTEGER NOT NULL,
    help_string TEXT,
    description TEXT
);
CREATE INDEX enum_values_type ON enum_values(type_id, position);
CREATE INDEX enum_values_name ON enum_values(name);
CREATE INDEX enum_values_value ON enum_values(value);

CREATE TABLE coclass_interfaces (
    type_id          INTEGER NOT NULL REFERENCES types(id),
    position         INTEGER NOT NULL,
    name             TEXT NOT NULL COLLATE NOCASE,
    is_dispinterface INTEGER NOT NULL,
    is_default       INTEGER NOT NULL,
    is_source        INTEGER NOT NULL,
    is_restricted    INTEGER NOT NULL,
    PRIMARY KEY (type_id, position)
) WITHOUT ROWID;

-- The constants of a `module` block.
CREATE TABLE constants (
    id        INTEGER PRIMARY KEY,
    type_id   INTEGER NOT NULL REFERENCES types(id),
    position  INTEGER NOT NULL,
    name      TEXT NOT NULL COLLATE NOCASE,
    type_text TEXT NOT NULL,
    value     TEXT NOT NULL
);
CREATE INDEX constants_type ON constants(type_id, name);

-- One parsed help page of the API kinds. page_kind: library | type | members | member.
-- label/type_name/member_name: from the file name. matched: 1 when linked to a signature row,
-- else match_note says why not.
CREATE TABLE docs (
    id           INTEGER PRIMARY KEY,
    file_name    TEXT NOT NULL,
    page_kind    TEXT NOT NULL,
    api_kind     TEXT NOT NULL,
    label        TEXT NOT NULL COLLATE NOCASE,
    type_name    TEXT COLLATE NOCASE,
    member_name  TEXT COLLATE NOCASE,
    title        TEXT NOT NULL,
    kind_line    TEXT,
    access       TEXT,
    description  TEXT,
    returns      TEXT,
    remarks      TEXT,
    example_text TEXT,
    matched      INTEGER NOT NULL DEFAULT 0,
    match_note   TEXT
);
CREATE INDEX docs_name ON docs(type_name, member_name);
CREATE INDEX docs_file ON docs(file_name);

CREATE TABLE doc_params (
    doc_id      INTEGER NOT NULL REFERENCES docs(id),
    position    INTEGER NOT NULL,
    name        TEXT NOT NULL COLLATE NOCASE,
    description TEXT
);
CREATE INDEX doc_params_owner ON doc_params(doc_id, position);

-- section: syntax | example.
CREATE TABLE doc_code (
    doc_id   INTEGER NOT NULL REFERENCES docs(id),
    section  TEXT NOT NULL,
    position INTEGER NOT NULL,
    language TEXT NOT NULL,
    code     TEXT NOT NULL
);
CREATE INDEX doc_code_owner ON doc_code(doc_id, section, position);

CREATE TABLE doc_links (
    doc_id   INTEGER NOT NULL REFERENCES docs(id),
    position INTEGER NOT NULL,
    text     TEXT NOT NULL,
    href     TEXT NOT NULL,
    target   TEXT
);
CREATE INDEX doc_links_owner ON doc_links(doc_id, position);

CREATE TABLE doc_constants (
    doc_id      INTEGER NOT NULL REFERENCES docs(id),
    position    INTEGER NOT NULL,
    name        TEXT NOT NULL COLLATE NOCASE,
    value       TEXT,
    description TEXT
);
CREATE INDEX doc_constants_owner ON doc_constants(doc_id, position);

CREATE TABLE topics (
    id        INTEGER PRIMARY KEY,
    topic_id  TEXT NOT NULL COLLATE NOCASE,
    file_name TEXT NOT NULL,
    title     TEXT NOT NULL COLLATE NOCASE,
    body      TEXT NOT NULL
);
CREATE INDEX topics_topic_id ON topics(topic_id);
CREATE INDEX topics_title ON topics(title);

CREATE TABLE topic_links (
    topic_id INTEGER NOT NULL REFERENCES topics(id),
    position INTEGER NOT NULL,
    text     TEXT NOT NULL,
    href     TEXT NOT NULL,
    target   TEXT
);
CREATE INDEX topic_links_owner ON topic_links(topic_id, position);

-- The table of contents in document order; id is the entry's index, parent an id or NULL.
CREATE TABLE toc (
    id     INTEGER PRIMARY KEY,
    title  TEXT NOT NULL COLLATE NOCASE,
    local  TEXT COLLATE NOCASE,
    depth  INTEGER NOT NULL,
    parent INTEGER
);
CREATE INDEX toc_parent ON toc(parent);
CREATE INDEX toc_title ON toc(title);
CREATE INDEX toc_local ON toc(local);

-- sample_id: '<cs|vb>/<project>/<relative path>' for an API sample,
-- 'programs/<project>/<relative path>' for a sample program. language: cs, vb, cpp or vb6.
CREATE TABLE samples (
    id        INTEGER PRIMARY KEY,
    sample_id TEXT NOT NULL UNIQUE COLLATE NOCASE,
    language  TEXT NOT NULL,
    project   TEXT NOT NULL COLLATE NOCASE,
    path      TEXT NOT NULL,
    source    TEXT NOT NULL
);

-- Everything a search returns. kind: 0 type, 1 member, 2 enum, 3 enum value, 4 topic, 5 sample.
-- ref_id: the row in types / members / enum_values / topics / samples, or in docs when
-- help_only = 1. name_keys: ' key1 key2 ' of every name the item answers to (twins included),
-- qual_key: 'owner.name'; exact and prefix matches compare the query with them.
CREATE TABLE items (
    id         INTEGER PRIMARY KEY,
    kind       INTEGER NOT NULL,
    ref_id     INTEGER NOT NULL,
    help_only  INTEGER NOT NULL,
    library_id INTEGER,
    library    TEXT,
    name       TEXT NOT NULL,
    qualified  TEXT NOT NULL,
    name_keys  TEXT NOT NULL,
    qual_key   TEXT NOT NULL,
    signature  TEXT,
    summary    TEXT
);

-- Contentless: the text lives in the tables above; the rowid is items.id. Columns, by weight in
-- the ranking: the names (identifier and twin names), their words split at case changes, the
-- owning type, and prose (descriptions, remarks, topic text, sample source).
CREATE VIRTUAL TABLE search USING fts5(
    name, words, owner, prose,
    content = '',
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '2 3'
);
";
