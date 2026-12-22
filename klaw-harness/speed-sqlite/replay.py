#!/usr/bin/env python3
#VC: usage: replay.py STORE_DIRECTORY [--repeat 5] [--existing 0] [--only NAME ...]
#VC: replays every registration of a finished store with nix's own SQL, to compare lookups, indexes, pragmas and batching
#VC: this is a screening tool: it shows differences inside SQLite, not the time of a nix run
import argparse, functools, hashlib, pathlib, random, shutil, sqlite3, statistics, tempfile, time

parser = argparse.ArgumentParser()
parser.add_argument("store")
parser.add_argument("--repeat", type=int, default=5)
parser.add_argument("--existing", type=int, default=0, help="unrelated paths already registered, to imitate a used store")
parser.add_argument("--only", nargs="*")
arguments = parser.parse_args()
schema = (pathlib.Path(__file__).resolve().parents[2] / "src/libstore/schema.sql").read_text()

LOOKUP = "select id, hash, registrationTime, deriver, narSize, ultimate, sigs, ca from ValidPaths where path = ?;"
NARROW = "select id from ValidPaths where path = ?;"
INSERT = "insert into ValidPaths (path, hash, registrationTime, deriver, narSize, ultimate, sigs, ca) values (?, ?, ?, ?, ?, ?, ?, ?);"
REFERENCE = "insert or replace into Refs (referrer, reference) values (?, ?);"
OUTPUT = "insert or replace into DerivationOutputs (drv, id, path) values (?, ?, ?);"


#VC: read the finished store: one entry per path, in the order in which nix registered them
def load(store):
    database = sqlite3.connect(f"file:{store}/nix/var/nix/db/db.sqlite?mode=ro", uri=True)
    paths = dict(database.execute("select id, path from ValidPaths"))
    references, outputs = {}, {}
    for referrer, reference in database.execute("select referrer, reference from Refs"):
        references.setdefault(referrer, []).append(paths[reference])
    for derivation, name, path in database.execute("select drv, id, path from DerivationOutputs"):
        outputs.setdefault(derivation, []).append((name, path))
    rows = database.execute("select id, path, hash, registrationTime, deriver, narSize, ultimate, sigs, ca from ValidPaths order by id")
    return [(row[1:], sorted(references.get(row[0], [])), sorted(outputs.get(row[0], []))) for row in rows]


#VC: a finished database file with nix's schema; `existing` unrelated paths imitate a used store. Built once per schema and page size
@functools.cache
def template(schema_text, page_size, existing):
    directory = pathlib.Path(tempfile.mkdtemp(dir=arguments.store))
    database = sqlite3.connect(directory / "db.sqlite", isolation_level=None)
    database.execute(f"pragma page_size = {page_size}")
    database.execute("pragma journal_mode = wal")
    database.executescript(schema_text)
    generator = random.Random(1)
    database.execute("begin")
    for number in range(existing):
        row, references, outputs = entries[number % len(entries)]
        unique = lambda path: path[:11] + hashlib.sha256(f"{number}{path}".encode()).hexdigest()[:32] + path[43:]
        identifier = database.execute(INSERT, (unique(row[0]), *row[1:])).lastrowid
        for _ in references:
            database.execute(REFERENCE, (identifier, generator.randint(1, identifier)))
        for name, path in outputs:
            database.execute(OUTPUT, (identifier, name, unique(path)))
    database.execute("commit")
    database.execute("pragma wal_checkpoint(truncate)")
    database.close()
    return directory / "db.sqlite"


#VC: open a copy of the template with the pragmas that nix sets
def create(directory, options, existing):
    shutil.copy(template(options.get("schema", schema), options.get("page_size", 4096), existing), directory / "db.sqlite")
    database = sqlite3.connect(directory / "db.sqlite", isolation_level=None)
    database.execute("pragma foreign_keys = 1")
    database.execute("pragma synchronous = normal")
    database.execute("pragma journal_mode = wal")
    database.execute("pragma wal_autocheckpoint = 40000")
    if "cache_size" in options:
        database.execute(f"pragma cache_size = {options['cache_size']}")
    return database


#VC: the statements nix runs per path; the options switch single parts of that off
def register(database, entries, options):
    execute, batch = database.execute, options.get("batch", 1)
    known, lookup = {}, NARROW if options.get("narrow") else LOOKUP
    find = lambda path: execute(lookup, (path,)).fetchone()
    for start in range(0, len(entries), batch):
        group = entries[start:start + batch]
        for row, _, _ in group:
            for _ in range(options.get("checks", 3)):
                find(row[0])
        execute("begin")
        identifiers = {}
        for row, _, outputs in group:
            find(row[0])
            identifier = identifiers[row[0]] = execute(INSERT, row).lastrowid
            for name, path in outputs:
                execute(OUTPUT, (identifier, name, path))
        if options.get("remember"):
            known.update(identifiers)
        for row, references, _ in group:
            referrer = identifiers[row[0]] if options.get("reuse") else find(row[0])[0]
            for path in references:
                execute(REFERENCE, (referrer, known.get(path) or find(path)[0]))
        execute("commit")


entries = load(arguments.store)
print(f"{len(entries)} paths, {sum(len(entry[1]) for entry in entries)} references, "
      f"{sum(len(entry[2]) for entry in entries)} outputs, {arguments.existing} unrelated paths, sqlite {sqlite3.sqlite_version}")
without_rowid = schema.replace("on delete restrict\n);", "on delete restrict\n) without rowid;")
variants = {
    "nix today": {},
    "nix today again": {},
    "reuse id": {"reuse": True},
    "narrow lookup": {"narrow": True},
    "one check fewer": {"checks": 2},
    "reuse + narrow": {"reuse": True, "narrow": True},
    "reuse + narrow + one fewer": {"reuse": True, "narrow": True, "checks": 2},
    "remember all ids": {"reuse": True, "narrow": True, "checks": 2, "remember": True},
    "cache 16 MiB": {"cache_size": -16384},
    "cache 64 MiB": {"cache_size": -65536},
    "Refs without rowid": {"schema": without_rowid},
    "no IndexReference (not usable)": {"schema": schema.replace("create index if not exists IndexReference on Refs(reference);", "")},
    "page size 8192": {"page_size": 8192},
    "batch 16": {"batch": 16},
    "batch 64": {"batch": 64},
    "batch 1000": {"batch": 1000},
    "all in one": {"batch": 1 << 30},
}
assert without_rowid != schema
names = [name for name in variants if not arguments.only or name in arguments.only or name == "nix today"]
seconds = {name: [] for name in names}
frames = {}
for _ in range(arguments.repeat):
    for name in random.sample(names, len(names)):
        directory = pathlib.Path(tempfile.mkdtemp(dir=arguments.store))
        database = create(directory, variants[name], arguments.existing)
        start = time.process_time()
        register(database, entries, variants[name])
        seconds[name].append(time.process_time() - start)
        size = (directory / "db.sqlite-wal").stat().st_size
        frames[name] = size // (variants[name].get("page_size", 4096) + 24)
        database.close()
        shutil.rmtree(directory)
reference = statistics.median(seconds["nix today"])
for name in names:
    median = statistics.median(seconds[name])
    print(f"{name:32} cpu {median:7.3f}s  [{min(seconds[name]):.3f}, {max(seconds[name]):.3f}]  "
          f"saves {reference - median:+.3f}s  wal file {frames[name]:6} pages")
