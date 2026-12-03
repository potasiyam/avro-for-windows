#!/usr/bin/env python3
"""Fetch the Bangla Academy lexicon headword index (accessibledictionary.gov.bd).

The #81 ruling (2026-11-10) found the junk-nominator's bn.wiktionary reference
misses medieval variant spellings — exactly the rows that look junk and
aren't (ভঅল, ভএল, বঅন, সঅল, …). CORRECTION (#88 re-run, 2026-11-14): the
alphabet index did not surface ভঅল/ভএল in any crawl snapshot observed — ভঅল/ভএল appear in zero
runs (both snapshots checked); the ?q= search endpoint DOES find them but
renders results in different markup (no separator spans). Index coverage
is incomplete for medieval variants; see the #88 joiner notes.

Output:
  data/ref/academy/words_<letter>.txt   one raw headword per line (resumable)
  data/ref/bangla-academy-headwords.txt concatenated, deduplicated; each
                                        headword is ALSO stored in its
                                        space-stripped form (আলেয়ার আলো →
                                        আলেয়ারআলো) so unspaced DB rows still
                                        match this membership oracle.

Usage (from the repo root):
    python tools/junk_nominator/fetch_academy.py [--delay 0.35] [--force]

Resumable: letters whose words_<letter>.txt already exists are skipped
(--force refetches). The letter set is parsed from the site's own alphabet
nav, never hardcoded. Be polite: fixed inter-request delay, single retry.
"""
from __future__ import annotations

import argparse
import html as html_mod
import re
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

BASE = "https://accessibledictionary.gov.bd/bengali-to-bengali/"
UA = "Mozilla/5.0 (compatible; avro-keyboard-rust-junk-nominator/0.1; repo-local research fetcher)"
OUT_DIR = Path("data/ref/academy")
OUT_ALL = Path("data/ref/bangla-academy-headwords.txt")
MAX_PAGES_PER_LETTER = 500  # safety cap; ক is the largest letter by far


def fetch(url: str) -> str:
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    last_err: Exception | None = None
    for _ in range(2):  # one retry on transient network errors
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                return resp.read().decode("utf-8")
        except Exception as e:  # noqa: BLE001 - retry once, then raise
            last_err = e
            time.sleep(1.5)
    raise RuntimeError(f"fetch failed: {url}: {last_err}") from last_err


def letters_from_nav(html: str) -> list[str]:
    found = re.findall(r'<li><a href="[^"]*\?alp=([^"&]+)"', html)
    seen: list[str] = []
    for raw in found:
        letter = urllib.parse.unquote(raw)
        if letter and letter not in seen:
            seen.append(letter)
    return seen


def clean_headword(raw: str, stats: dict | None = None) -> list[str]:
    """One separator span -> cleaned forms. Variant spellings share ONE span
    as a comma list ('কয়েদ , কএদ' — the ruling's জেল entry), so split on
    commas; each variant is its own oracle form."""
    text = html_mod.unescape(raw)
    text = re.sub(r"<[^>]+>", "", text)  # inner tags, if any
    text = text.strip()
    # A trailing gloss rides on the LAST variant of the span
    # ('গণইতে(ব্রজবুলি)', 'ভইন, ভইনী (মধ্যযুগীয় বাংলা)'); left in place the
    # stored form can never match the DB row. Cut it BEFORE the comma-split
    # (a gloss may itself contain a comma) and tolerate an unbalanced bracket.
    # The cut is END-ANCHORED: only a bracketed span running to the END of
    # the headword is a gloss. The old unanchored '.*$' form ate from the
    # FIRST '(' anywhere — '(মধ্যয়ুগীয়) ভইন' (gloss FIRST) lost the whole
    # headword, and 'কলসী (ফুল, পাত্র) অন্য' lost everything after the '('.
    was_gloss_cut = bool(re.search(r"[\(\[][^\(\)\[\]]*[\)\]]?\s*$", text))
    text = re.sub(r"\s*[\(\[][^()\[\]]*[\)\]]?\s*$", "", text)
    out: list[str] = []
    for piece in re.split(r"\s*,\s*", text):
        piece = piece.strip()
        piece = re.sub(r"^[?\s-]+", "", piece)  # leading suffix dash / noise
        piece = re.sub(r"[\u09E6-\u09EF\s]+$", "", piece)  # trailing homonym digits
        piece = piece.strip()
        if piece and piece != "?":
            out.append(piece)
    # #85 finding 3 / #88 addendum: a span that was NOTHING BUT gloss is
    # counted as cut-to-empty, distinct from parse misses — the crawl
    # summary separates the two.
    if stats is not None and was_gloss_cut and not out and raw.strip():
        stats["cut_to_empty"] = stats.get("cut_to_empty", 0) + 1
    return out


def headwords(html: str, stats: dict | None = None) -> list[str]:
    out: list[str] = []
    for raw in re.findall(r'<span class="separator">(.*?)</span>', html, re.S):
        out.extend(clean_headword(raw, stats))
    return out


def fetch_letter(letter: str, delay: float, stats: dict | None = None) -> list[str]:
    """Walk the letter's index pages until the listing ends.

    Termination (in order): empty page after one retry (2 s backoff — the
    server soft-throttles bursty crawls into truncated or empty pages, which
    is NOT the same as end-of-letter); echo of the previous page's content
    (out-of-range pages repeat the last real listing); 500-page safety cap.
    A full-but-final page is caught by the empty/echo of page N+1.
    """
    words: list[str] = []
    prev: list[str] = []
    q = urllib.parse.quote(letter)
    for page in range(1, MAX_PAGES_PER_LETTER + 1):
        html = fetch(f"{BASE}/?alp={q}&page={page}")
        got = headwords(html, stats)
        if not got and page > 1:
            time.sleep(2.0)
            got = headwords(fetch(f"{BASE}/?alp={q}&page={page}"), stats)
        if not got or got == prev:
            break
        words.extend(got)
        prev = got
        time.sleep(delay)
    return words


def main() -> int:
    # Windows consoles default to a legacy codepage; Bengali letter names in
    # the progress lines would crash every print() (cp1252 can't map them).
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    ap = argparse.ArgumentParser()
    ap.add_argument("--delay", type=float, default=0.5)
    ap.add_argument("--force", action="store_true", help="refetch letters already on disk")
    args = ap.parse_args()

    stats: dict = {}

    OUT_DIR.mkdir(parents=True, exist_ok=True)

    landing = fetch(f"{BASE}/")
    letters = letters_from_nav(landing)
    if not letters:
        print("ERROR: alphabet nav not found on landing page — site markup changed?", file=sys.stderr)
        return 1
    print(f"{len(letters)} letters from nav: {' '.join(letters)}")

    for i, letter in enumerate(letters, 1):
        per = OUT_DIR / f"words_{letter}.txt"
        if per.exists() and per.stat().st_size > 0 and not args.force:
            print(f"[{i}/{len(letters)}] {letter}: cached ({per.stat().st_size} bytes)")
            continue
        try:
            words = fetch_letter(letter, args.delay, stats)
        except RuntimeError as e:
            print(f"[{i}/{len(letters)}] {letter}: FAILED — {e}", file=sys.stderr)
            continue
        per.write_text("\n".join(words) + ("\n" if words else ""), encoding="utf-8")
        print(f"[{i}/{len(letters)}] {letter}: {len(words)} headwords")
        time.sleep(args.delay)

    # Concatenate + dedup + space-stripped variants (see module docstring).
    seen: set[str] = set()
    lines: list[str] = []
    for per in OUT_DIR.glob("words_*.txt"):
        for w in per.read_text(encoding="utf-8").splitlines():
            w = w.strip()
            if not w:
                continue
            for form in (w, w.replace(" ", "")):
                if form not in seen:
                    seen.add(form)
                    lines.append(form)
    OUT_ALL.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"total: {len(lines)} reference forms -> {OUT_ALL}")

    
    print(f"cut-to-empty spans (pure-gloss, #85 finding 3): {stats.get('cut_to_empty', 0)}")
    return 0


def self_test() -> int:
    """Pin the headword cleaning — the traps this fetcher has already hit.

    Run: python tools/junk_nominator/fetch_academy.py --self-test
    """
    cases = [
        # (raw span, expected forms)
        # A trailing gloss rides on the LAST variant: kept glued, the stored
        # form can never match the DB row (গণইতে is an Academy headword and
        # a real word — the #81 adjudication ruled it KEEP).
        ("গণইতে(ব্রজবুলি)", ["গণইতে"]),
        ("ভইন, ভইনী (মধ্যযুগীয় বাংলা)", ["ভইন", "ভইনী"]),
        # Variant spellings share one span as a comma list (the কয়েদ/কএদ entry).
        ("কয়েদ , কএদ", ["কয়েদ", "কএদ"]),
        # A gloss containing a comma must not split the variants.
        ("কুসুম, কলসী (ফুল, পাত্র)", ["কুসুম", "কলসী"]),
        # Trailing homonym digits and leading noise are dropped.
        ("অক্ষর ১", ["অক্ষর"]),
        ("?ক্ষর", ["ক্ষর"]),
        # An unbalanced bracket must not crash the cut.
        ("বাক্য (", ["বাক্য"]),
        # A gloss BEFORE the headword (or with a trailing token after it) is
        # NOT a trailing gloss — the end-anchored cut keeps the headword.
        ("(মধ্যয়ুগীয়) ভইন", ["(মধ্যয়ুগীয়) ভইন"]),
        ("কলসী (ফুল, পাত্র) অন্য", ["কলসী (ফুল", "পাত্র) অন্য"]),
    ]
    failed = 0
    for raw, want in cases:
        got = clean_headword(raw)
        if got != want:
            failed += 1
            print(f"FAIL {raw!r}: expected {want!r}, got {got!r}", file=sys.stderr)
    # The letter set comes from the site's own nav, never hardcoded.
    nav = '<li><a href="?alp=%E0%A6%95">ক</a></li><li><a href="?alp=%E0%A6%97">গ</a></li>'
    if letters_from_nav(nav) != ["ক", "গ"]:
        failed += 1
        print(f"FAIL letters_from_nav: {letters_from_nav(nav)!r}", file=sys.stderr)
    if failed:
        print(f"self-test: {failed} failure(s)", file=sys.stderr)
        return 1
    print("self-test: OK")
    return 0


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        sys.exit(self_test())
    sys.exit(main())
