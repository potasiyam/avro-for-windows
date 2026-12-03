# Bundled Avro data (MPL-2.0 / OFL / GPL-3.0)

Files copied verbatim from upstream repos; licenses preserved alongside:

- `autodict.dct` — Avro phonetic auto-correct dictionary (MPL-2.0, from
  [Avro-Keyboard](https://github.com/mugli/Avro-Keyboard) `assets/autodict.dct`).
- `Database.db3` — Avro SQLite word database (~150k words, MPL-2.0, from
  `Unicode to ascii converter/Database.db3`).
- `fonts/kalpurush.ttf` + `fonts/Kalpurush-OFL.txt` — SIL OFL-1.1, from
  [potasiyam/Kalpurush](https://github.com/potasiyam/Kalpurush).
- `fonts/Siyamrupali.ttf` + `fonts/SiyamRupali-gpl.txt` — GNU GPL **v3**
  (as shipped upstream), from [potasiyam/Siyam-Rupali](https://github.com/potasiyam/Siyam-Rupali).

Header note in `autodict.dct` / `Database.db3` must stay intact. Do not rename
the license files; the WiX manifest refers to them by these names.

## `lm/` — n-gram blobs (prediction P0, built by `tools/build_lm`)

NOT committed (43 MB binaries) but **bundled in the MSI** since the
2026-11-06 full-installer directive: `tools/fetch-lm-pack.ps1` fetches the
sha256-pinned `lm-pack-v1` zip (pin: `tools/lm-pack-v1.pin`) whenever
`data\lm` is absent or fails manifest verification, so every MSI build
carries the pack and the DLL finds it at install location (1) below. Built
2026-09-11 from 2 TituLM parquet shards
(~40M words, `tools/build_lm/extract_corpus.py`, 95/5 train/eval split):

Shard provenance (verified by content inspection 2026-09-20): the two shards
(`data/lm-src/{0,1}.parquet`, 82,410 docs each, `document_id`+`text`
schema) are native-Bengali web text — local news, colloquial registers, i.e.
the TituLM **common_crawl-type split**. The `translated` (translationese)
and `romanized` (Latin script) splits were NOT used — per the 2026-09-20
external-review note, and the tokenizer would render romanized shards inert
anyway (it keeps only Bengali-block + ZWJ/ZWNJ runs). Wikipedia was
considered and rejected as the primary source (CC BY-SA share-alike + thin);
it remains usable as an independent eval supplement, not counts.

- vocab 187,918 = all 159,426 `Database.db3` words + 28,492 corpus words
  (count ≥ 50) — the dictionary is the base, corpus adds weight + context
- bigram pairs kept: 2,496,187; top-8 successor keys: 339,280
- blob sizes: `unigram.fst` 1.6 MB + `succ.fst` 7.7 MB + `bigram.fst` 33.7 MB
  = **~43 MB total** — bundled in every MSI (the 370 MB of corpus shards is
  dev-machine build input, never distributed)
- **G0 baseline (held-out eval, board bar to not regress): top-3
  next-word hit rate 17.3%** (526,625 / 3,039,580)

Attribution (CC-BY-4.0 obligation, active now): counts derived from
`hishab/titulm-bangla-corpus` (Hishab), CC-BY-4.0 —
https://huggingface.co/datasets/hishab/titulm-bangla-corpus — with
modifications (word-frequency and word-pair counts; pruned per
`tools/build_lm`).

Pack implementation (board #19, done 2026-09-21): the pack is the blob set
plus `manifest.txt` (`avro-lm-pack 1` / `variant=` / per-blob sha256+size)
plus `ATTRIBUTION.txt`. **Distribution = the FULL zip only** (user directive
2026-10-03: no lite zip, always full) — the `lm-pack-v1` release carries
`lm-pack-full.zip` only and remains the pinned source for MSI builds and
per-user installs on older copies; the lite asset was deleted. The loader
still *tolerates* a lite manifest for dev parity; build variants are
build-math history:

| variant | blobs | raw | zipped (download) | covers |
|---|---|---|---|---|
| **full** | unigram+bigram+succ | 41 MB | **19.3 MB** | everything incl. SmartRank's bigram context term |
| lite (build-only legacy, never distributed) | unigram+succ | 8.9 MB | ~~3.6 MB~~ | word completion, unigram-only SmartRank |

Build + verify (release `build_lm`):

```
build_lm --pack target\lm-pack-full --variant full --lm data\lm
build_lm --verify target\lm-pack-full        # full sha256 check
```

Install locations, probed in order by the DLL (`validate_lm_pack`, cheap
manifest+size gate — content hashing is `--verify`'s job, done at download
time): (1) `INSTALLFOLDER\data\lm` (**the MSI ships here since 2026-11-06**
— no user step), (2) `%APPDATA%\AvroKeyboard\lm` (per-user manual unzip —
older installs / dev machines), (3) the dev tree `repo\data\lm`. A
missing/invalid pack = classic typing, unchanged (`FstLm::open` → `None` →
`NoLm`); a lite pack (dev trees only) loads with `bigram=None`. The
`avro_debug.log` line `lm attached: <dir> variant=<full|lite>` shows what
loaded. Published as release `lm-pack-v1` (2026-09-21; full-only since
2026-10-03; MSI-bundled since 2026-11-06). A config-GUI downloader was
never built — the MSI bundle and manual unzip are the supported paths.

### License decision (research record)

- **Vocabulary** (unigram membership): every `Database.db3` word — MPL-2.0,
  same license as the rest of this folder. User directive 2026-09-11.
- **Counts/bigrams** (context data): the corpus choice decides the shipped
  license. Verified landscape (2026-09-11, primary cards fetched):
  - **`hishab/titulm-bangla-corpus` — CC-BY-4.0 — the pick.** No gating,
    20.14B tokens / 12.91B words (116 GB total; we stream a small subset
    of parquet shards — a few hundred MB is far more than the blob needs).
    Attribution-only: no share-alike, no non-commercial clause. Credit
    line goes here + About dialog when the blob ships. Sources are
    filtered Common Crawl + translated news, so the crawl-provenance
    caveat technically underlies it like every crawl corpus — but this is
    the strongest explicit license claim any sizeable Bangla corpus makes.
  - *mC4 `bn`* (allenai/c4 multilingual) — ODC-BY **plus** Common Crawl
    ToU binding; permissive but weaker provenance than TituLM's.
  - *Bengali Wikipedia* — CC BY-SA, cleanly licensed but thin.
  - *Bangla2B+* — request-gated, no open license.
  - *IndicCorp* — cc-by-nc-4.0: local-only, never ship.
  - MIT specifically: no sizeable Bengali text corpus uses it — MIT is a
    code license; CC-BY is the data-license equivalent (attribution only).
    Swept the awesome-bengali-ai list (2026-09-11) for corroboration: its
    only monolingual-corpus pointers are TituLM (→ our pick), OSCAR-based
    BanglaBERT, and gated/NC sets; everything else is task datasets
    (sentiment/NER/QA/paraphrase) — wrong shape for n-gram counts.

### MPL-2.0 ⇄ CC-BY-4.0 compatibility (verified against the CC deed 2026-09-11)

No conflict. MPL-2.0 is file-level copyleft for SOURCE CODE; it expressly
permits Larger Works combining independently-licensed files (precedent in
this very MSI: the GPL-3.0 and OFL fonts ship beside MPL code). CC-BY-4.0
(creativecommons.org/licenses/by/4.0) has NO share-alike: adaptations — our
derived frequency/bigram tables qualify — may carry any license, including
MPL-2.0, with three obligations:

1. **Attribution**: credit Hishab / TituLM bangla-corpus + link the dataset
   + link CC-BY-4.0 — carried by `data/lm/ATTRIBUTION.txt` (beside the
   blobs, ships in the MSI), the THIRD-PARTY-NOTICES.md bundled-data
   section, and the EULA (`LICENSE.md` § Language-model n-gram data).
   An About page does not exist yet (noted on #64).
2. **Indicate changes**: "derived word-frequency and word-pair counts."
3. **No additional restrictions** on the blob files themselves.

(Residual footnote: TituLM's CC portion derives from Common Crawl, whose
underlying pages carry their own rights — ecosystem-wide caveat, and
TituLM's grant is the strongest explicit claim of any sizeable Bangla
corpus. Final wording check belongs to release QA, board #15.)

Sources: csebuetnlp/banglabert (GitHub), ai4bharat/indicnlp_corpus (GitHub),
huggingface.co/datasets/oscar-corpus/oscar, commoncrawl.org/terms-of-use.
## Junk-row nomination (`tools/junk_nominator`, issue #81)

`Database.db3` is committed byte-identical to upstream, so it carries
upstream's data-quality tail — rows like `ভএল` that rank surprisingly high
for `valo` (#78; runtime demotion is already handled by SmartRank since
`caa2dd9`). **The 2026-11-10 #81 dictionary ruling settled the DATA half:
0 convictions, 57 keeps.** Every audited nominee is attested — `ভএল`/`ভঅল`
are medieval forms of `হলো`, `কএদ` = `জেল` (Bangla Academy lexicon),
`বঅন` = `বদন` (চণ্ডীদাস), `গণইতে` = Brajabuli অসমাপিকা (বিদ্যাপতি). No DB
edit is warranted on this evidence; the pruned-DB PR opened on the earlier
5-row conviction set was retracted (`data/prune-junk-rows`, closed
unmerged). The tool nominates; only a human convicts — and the human
verdict was keep.

Before any future data edit (option A of #78), candidate rows are
*nominated* by an offline tool — the tool never writes the DB:

```
cargo run -p avro-junk-nominator            # emits data/ref/junk-nomination.tsv (scratch)
```

It scans the #78 shape class (a standalone vowel sitting between two
consonants; 1352 canonicalized rows) and crosses three signals per row:

1. **corpus** — TituLM-derived unigram count (`data/lm` FST; the count, not
   a boolean — corpus 0 covers real words like `ভয়াল`, so this alone never
   decides);
2. **ref** — membership in BOTH reference lists (any `--ref` replaces the
   defaults; absent files loud-skip; lines are canonicalized on load — a
   decomposed-`য়` line silently misses precomposed rows, the ruling's
   probe trap, pinned by a unit test):
   - **bn.wiktionary ns0 titles** (CC BY-SA 4.0; fetched once, NOT
     committed:
     `curl -o data/ref/titles.gz https://dumps.wikimedia.org/bnwiktionary/latest/bnwiktionary-latest-all-titles-in-ns0.gz`
     then gunzip; the header line `page_title` is skipped) — carries modern
     compounds but MISSES medieval variant spellings;
   - **Bangla Academy lexicon headwords** (`accessibledictionary.gov.bd`
     bengali-to-bengali alphabet INDEX pages; NOT the `?q=` endpoint, which
     matches primary headwords only and misses variant entries like `ভঅল`
     under `ভওয়া` — ruling caveat):
     `python tools/junk_nominator/fetch_academy.py` (repo root; resumable
     per letter, ~0.5 s/page politeness) →
     `data/ref/bangla-academy-headwords.txt` (NOT committed). Comma-split
     variant spellings (`কয়েদ , কএদ` → two forms) and space-stripped
     oracle forms (the Academy writes `আলেয়ার আলো`, the DB `আলেয়ারআলো`)
     are added by the fetcher. A trailing **gloss** is cut from the span
     (`গণইতে(ব্রজবুলি)` → `গণইতে`; the cut runs BEFORE the comma-split, so
     a gloss containing a comma cannot split a variant) — left in place the
     stored form can never match a DB row, which silently blinded the
     nominator to real words (`গণইতে` is an Academy headword and a real
     word; the #81 adjudication ruled it KEEP). Pinned by the fetcher's
     self-test: `python tools/junk_nominator/fetch_academy.py --self-test`.

     This source carries exactly the medieval
     rows the wiktionary list lacks — the ruling's over-nomination root
     cause. Fallback when the gov site is unreachable from a network:
     onushilon.org's `ovidhan/<letter>/index/*.htm` pages (not scripted).
3. **split** — boundary-aware compound validation: does some standalone
   vowel split the row into two dictionary rows (prefix ≥ 2 chars)?
   `অতএব` = অত+এব validates; `ভএল` cannot.

Funnel (2026-11-10 PRE-ruling run, bnwiktionary ref only): 1352 shape rows
→ 508 KEEP corpus + 183 KEEP compound-split + 58 KEEP ref → **141 NOMINATE
core** + 462 NOMINATE tail — all 57 audited rows later ruled KEEP (above).

Funnel (2026-11-14 POST-fix re-run, both references, fixed gloss-cut
fetcher — the current best figures, with 2 documented joiner exceptions (below), #88): 1352 shape rows → 508 KEEP
corpus + 183 KEEP compound-split + 168 KEEP ref → **90 NOMINATE core** +
403 NOMINATE tail. The gloss-cut fix (+110 KEEP-ref) recovers exactly the
glued-gloss headwords the pre-fix crawl stored unusable. Invariants held:
KEEP-corpus/split exactly 508/183, KEEP-ref ≥ 162, core < 94. Two known
JOINERS (ভঅল, ভএল — ruled KEEP in the #81 audit) re-nominate because the
Academy alphabet-index crawl has never captured them in any run (the
ruling attested them by direct page inspection); the ref-source gap is
tracked in #88, and the KEEP ruling outranks the ref either way — no data
change. Cut-to-empty spans (pure gloss, #85 finding 3 counter): 0.
Reference counts for calibration: ভাল=19261, ভালো=64955,
ভয়াল=ভালও=ভএল=0.

### Search-side — the standalone-এ route of the `a` class (2026-11-11, #78)

The `a` search class no longer admits a bare এ, because the conversion
layer never spells এ from `a` (`a` ⇒ আ/া; `e` ⇒ এ). An `a`-typed input can
no longer surface a row whose এ belongs to an `e`-typed word — `ami` no
longer offers এমই, `ai` no longer offers এই, `ak` no longer offers এক, and
`valo`/`bhalo` no longer offer ভএল. The `e`-route is untouched: the same
rows stay reachable through their e-typed spelling (`emi` → এমই, `ei` →
এই, `ek` → এক, `voel`/`bhoel` → ভএল).

This is a **search-side guard, not a data change** — no row was removed from
`data/Database.db3` (the DB stays byte-identical to upstream). The rows the
audit examined are all real words and stay in the dictionary: ভএল/ভঅল are
Bangla Academy-documented medieval spellings of হলো, বঅন a medieval form of
বদন, কএদ = কয়েদ. See the #78 and #81 threads for the adjudication.

Search-side guard, not a data change: the `a` search class's standalone-৏
route is removed (`regexbuilder::english_to_regex_without_standalone_e`) —
classic's classes admit a bare ৏ for `a`, which surfaced ৏মই/৏ই/৏ক rows
for `a`-typed inputs (`ami`, `ai`, `ak`) they can never be spelled for. The
DB stays byte-identical to upstream; pinned by `a_route_removed`.
