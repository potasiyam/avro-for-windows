"""Extract the EN/BN string tables from tools/strings.rs (the localization
source of truth — formerly crates/config-gpui/src/strings.rs, relocated here
when the GPUI UI was removed 2026-10-26) into Core/Strings.cs. Run from
anywhere; paths resolve relative to this file.

    python tools/extract_strings.py
"""
import json
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
SRC = HERE / "strings.rs"
OUT = HERE.parent / "Core" / "Strings.cs"

TABLE = re.compile(r'static (\w+): Strs = Strs \{(.*?)\n\};', re.S)
PAIR = re.compile(r'(\w+):\s*"((?:[^"\\]|\\.)*)"')

def unescape(v: str) -> str:
    return v.replace('\\"', '"').replace("\\\\", "\\").replace("\\n", "\n")

def main() -> None:
    src = SRC.read_text(encoding="utf-8")
    tables = {}
    for name, body in TABLE.findall(src):
        tables[name] = {k: unescape(v) for k, v in PAIR.findall(body)}
    en, bn = tables["EN"], tables["BN"]
    missing = set(en) ^ set(bn)
    if missing:
        raise SystemExit(f"tables diverge: {sorted(missing)}")

    lines = [
        "// GENERATED from crates/config-winui/tools/strings.rs by tools/extract_strings.py",
        "// — do not edit by hand; re-run the script after editing the Rust tables.",
        "",
        "namespace AvroKeyboardConfig.Core;",
        "",
        "public static class Strings",
        "{",
        "    public static Lang Current { get; private set; } = Persist.LoadUiLang();",
        "",
        "    /// Raised after SetLang — every wired surface re-applies its texts.",
        "    public static event Action? LangChanged;",
        "",
        "    public static string S(string key) =>",
        "        (Current == Lang.Bn ? Bn : En).TryGetValue(key, out var v) ? v : key;",
        "",
        "    public static void SetLang(Lang lang)",
        "    {",
        "        Current = lang;",
        "        Persist.SaveUiLang(lang);",
        "        LangChanged?.Invoke();",
        "    }",
        "",
    ]
    # internal: the catalog-parity test reads both tables directly.
    for ident, table in (("En", en), ("Bn", bn)):
        lines.append(f"    internal static readonly System.Collections.Generic.Dictionary<string, string> {ident} = new()")
        lines.append("    {")
        for k, v in table.items():
            lines.append(f'        {{ "{k}", {json.dumps(v, ensure_ascii=False)} }},')
        lines.append("    };")
        lines.append("")
    lines.append("}")
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(en)} strings x2 -> {OUT}")

if __name__ == "__main__":
    main()
