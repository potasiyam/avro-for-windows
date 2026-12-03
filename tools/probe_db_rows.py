# Round 2: classic 5.6 live DB + suffix tables + autodict
import sqlite3, os

WORDS = ["সোনার", "সনার", "তোমাকে", "তমাকে", "ভালবাসি", "ভালবাশি", "ভালোবাসি",
         "কথা", "কোথা", "কোঠা", "কোঁথা", "ভাল", "ভালো", "ভালও", "ভয়াল",
         "সন", "আম", "আমার", "তম"]

def probe(path, label):
    if not os.path.exists(path):
        print(f"== {label}: MISSING")
        return None
    con = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    tables = [r[0] for r in con.execute(
        "select name from sqlite_master where type='table' and name not like 'sqlite_%'")]
    print(f"== {label}: {os.path.getsize(path):,} bytes, tables: {tables}")
    wcol = "Words"
    present, absent = [], []
    for w in WORDS:
        hits = sum(con.execute(f"select count(*) from '{t}' where \"{wcol}\"=?", (w,)).fetchone()[0] for t in tables)
        (present if hits else absent).append(w)
    print("   present:", ", ".join(present))
    print("   absent :", ", ".join(absent))
    # suffix table
    for t in tables:
        if t.lower().startswith("suffix"):
            rows = list(con.execute(f"select * from '{t}'"))
            print(f"   {t}: {len(rows)} rows -> {rows}")
    con.close()

probe(r"C:\ProgramData\Avro Keyboard\Database.db3", "classic 5.6 LIVE (ProgramData)")
probe(r"C:\ProgramData\Avro Keyboard\backup\Database.db3", "classic 5.6 backup")
probe(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "data", "Database.db3"), "ours (== 5.7 assets)")

# autodict.dct — the autocorrect phrase data
for p in [r"C:\ProgramData\Avro Keyboard\autodict.dct", r"C:\ProgramData\Avro Keyboard\CustomSpellingDictionary.dat"]:
    if os.path.exists(p):
        data = open(p, "rb").read()
        print(f"== {p}: {len(data):,} bytes")
        for needle in [b"sonar", b"tomake", b"bhalobashi"]:
            print(f"   contains {needle}: {needle in data}")
