#!/usr/bin/env python3
"""Generate crates/parser/src/rvals_generated.rs from the real Delphi sources.

Reads `Phonetic_RegExp_Constants.pas` (the r_* table) and `BanglaChars.pas`
(the b_* char constants) from the sibling Avro-Keyboard repo and expands every
`r_X := '..' + b_X + r_Y + ...` expression into its final regex string. The
expansion is mechanical (a mini Pascal string-concatenation evaluator), so the
generated table is byte-for-byte what the Delphi `Initialize_RVals` builds —
no hand transcription, hence no transcription bugs.

FASTSEARCH handling: the constants unit defaults to the FastSearch-ON branch
(`{ .$DEFINE FASTSEARCH_OFF }` is a comment), so the `{$ELSE}` block of the
single-char section is the one emitted.
"""

import os
import re

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DELPHI = r"I:\projects\Avro-Keyboard\Keyboard and Spell checker"
OUT = os.path.join(ROOT, "crates", "parser", "src", "rvals_generated.rs")

ASSIGN = re.compile(r"^[ \t]*(r_[A-Za-z0-9_]+)[ \t]*:=(.*)$")
TOKEN = re.compile(r"'([^']*)'|([A-Za-z_][A-Za-z0-9_]*)|([^+ ])" )
BANGLA = re.compile(r"^[ \t]*([A-Za-z_][A-Za-z0-9_]*)[ \t]*:[ \t]*Char[ \t]*=[ \t]*#\$([0-9A-Fa-f]+)[ \t]*;")

def load_bangla():
    values = {}
    with open(os.path.join(DELPHI, "Units", "BanglaChars.pas"), encoding="utf-8") as fh:
        for line in fh:
            m = BANGLA.match(line)
            if m:
                values[m.group(1)] = int(m.group(2), 16)
    return values


def expand_rhs(rhs, table, bangla):
    """Evaluate a Pascal `'..' + b_X + r_Y + ...` expression to a string."""
    out = []
    for m in TOKEN.finditer(rhs):
        if m.group(1) is not None:      # quoted literal
            out.append(m.group(1))
            continue
        ident = m.group(2)
        if ident in bangla:
            out.append(chr(bangla[ident]))
            continue
        if ident.startswith("r_"):
            if ident not in table:
                raise KeyError(f"r_{ident[2:]} referenced before it is assigned: {rhs.strip()}; table=[{','.join(table.keys())}]")
            out.append(table[ident])
            continue
        if m.group(3):
            raise KeyError(f"unexpected character {m.group(3)!r} in: {rhs.strip()}")
        raise KeyError(f"unknown identifier {ident!r} in: {rhs.strip()}")
    return "".join(out)


def main():
    bangla = load_bangla()
    table = {}
    in_off = None
    name = None
    rhs_buf = []
    with open(os.path.join(DELPHI, "Units", "Phonetic_RegExp_Constants.pas"), encoding="utf-8") as fh:
        for line in fh:
            s = line.strip()
            low = s.lower()
            if "{$ifdef fastsearch_off}" in low:
                in_off = True
                continue
            if s == "{$ELSE}":
                in_off = False
                continue
            if "{$endif}" in low:
                in_off = None
                continue
            if in_off:
                continue
            if name is None:
                m = ASSIGN.match(line)
                if not m:
                    continue
                name = m.group(1)
                rhs_buf = [m.group(2)]
            else:
                rhs_buf.append(s)
            if s.rstrip().endswith(";"):
                rhs = " ".join(rhs_buf).rstrip()[:-1]
                table[name] = expand_rhs(rhs, table, bangla)
                name = None
                rhs_buf = []
    assert name is None, f"unterminated assignment {name}"

    entries = sorted(table.items())
    with open(OUT, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("// GENERATED FILE — do not hand-edit.\n")
        fh.write("// Regenerate with `python tools\\gen_rvals.py` (reads the sibling\n")
        fh.write("// Avro-Keyboard repo's Phonetic_RegExp_Constants.pas + BanglaChars.pas).\n")
        fh.write("// Table of (name, expanded regex string).\n\n")
        fh.write("pub(crate) const RVALS: &[(&str, &str)] = &[\n")
        for name, value in entries:
            value = value.replace("\u200d", "\\u{200d}").replace("\u200c", "\\u{200c}")
            fh.write(f'    ("{name}", "{value}"),\n')
        fh.write("];\n")
    print(f"wrote {len(entries)} r_* constants to {OUT}")


if __name__ == "__main__":
    main()