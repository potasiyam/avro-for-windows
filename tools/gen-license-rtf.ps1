# Generate crates\installer\wix\License.rtf from LICENSE.md.
# The RTF is a pure build artifact of this script — never hand-edit it.
# Encoding discipline (AGENTS.md §ps51): .NET ReadAllText/WriteAllText only,
# never Get-Content/Set-Content pipelines; every non-ASCII char is emitted as
# an explicit \uNNNN? escape so no cp1252 layer can ever corrupt the output.
#
# Supported Markdown (all LICENSE.md uses): #/##/### headings, **bold**,
# `code`, <URL> autolinks, ``` fenced blocks, "- " lists with indented
# continuations, pipe tables. Everything else is emitted as plain paragraphs.
#
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\gen-license-rtf.ps1
#        [-MdPath LICENSE.md] [-RtfPath crates\installer\wix\License.rtf]

param(
    [string]$MdPath = (Join-Path $PSScriptRoot '..\LICENSE.md'),
    [string]$RtfPath = (Join-Path $PSScriptRoot '..\crates\installer\wix\License.rtf')
)
$ErrorActionPreference = 'Stop'

$text = [System.IO.File]::ReadAllText($MdPath, [System.Text.UTF8Encoding]::new($false))
$lines = $text -split "`r?`n"

# Escape-count QA bookkeeping: source non-ASCII chars must each produce exactly
# one \uN? escape (thresholds must MATCH: this counter uses -ge 128 below).
$srcNonAscii = @($text.ToCharArray() | Where-Object { [int]$_ -ge 128 }).Count
$script:rtfEscapes = 0

# Escape RTF specials, then every non-ASCII char as \u<signed16>?.
function Convert-Escaped([string]$s) {
    $s = $s.Replace('\', '\\').Replace('{', '\{').Replace('}', '\}')
    $sb = [System.Text.StringBuilder]::new()
    foreach ($ch in $s.ToCharArray()) {
        $code = [int]$ch
        if ($code -ge 128) {
            if ($code -gt 32767) { $code -= 65536 }   # RTF \u takes signed 16-bit
            $script:rtfEscapes++
            [void]$sb.Append(('\u' + $code + '?'))
        } else {
            [void]$sb.Append($ch)
        }
    }
    return $sb.ToString()
}

# Inline markdown → RTF (input is already escaped; the markup itself is ASCII).
function Convert-Inline([string]$s) {
    $s = [regex]::Replace($s, '\*\*(.+?)\*\*', '{\b $1}')
    $s = [regex]::Replace($s, '``([^`]+)``', '{\f1\fs20 $1}')   # double-backtick spans first
    $s = [regex]::Replace($s, '`([^`]+)`', '{\f1\fs20 $1}')
    return $s
}

$parts = [System.Collections.Generic.List[string]]::new()
[void]$parts.Add('{\rtf1\ansi\deff0{\fonttbl{\f0\fnil\fcharset0 Calibri;}{\f1\fnil\fcharset0 Consolas;}}\f0\fs22')

$i = 0
while ($i -lt $lines.Count) {
    $line = $lines[$i]

    if ($line -match '^\s*$') { $i++; continue }                      # blank separator
    if ($line -match '^(```+)') {                                     # fenced block
        $i++
        while ($i -lt $lines.Count -and $lines[$i] -notmatch '^```') {
            [void]$parts.Add(('{\f1\fs20 ' + (Convert-Escaped $lines[$i]) + '\par}'))
            $i++
        }
        $i++                                                          # closing fence
        continue
    }
    if ($line -match '^(#{1,6})\s+(.*)$') {                           # heading
        $level = $Matches[1].Length
        $size = if ($level -eq 1) { 30 } elseif ($level -eq 2) { 26 } else { 24 }
        [void]$parts.Add(('{\b\fs' + $size + ' ' + (Convert-Inline (Convert-Escaped $Matches[2])) + '\par}'))
        $i++
        continue
    }
    if ($line -match '^\|') {                                         # pipe table
        while ($i -lt $lines.Count -and $lines[$i] -match '^\|') {
            if ($lines[$i] -notmatch '^\|[\s:|-]+\|$') {              # skip the |---| separator
                [void]$parts.Add(('{\f1\fs20 ' + (Convert-Escaped $lines[$i]) + '\par}'))
            }
            $i++
        }
        continue
    }
    if ($line -match '^\s*-\s') {                                     # list item (+ continuations)
        $item = $line -replace '^\s*-\s+', ''
        $i++
        while ($i -lt $lines.Count -and $lines[$i] -match '^\s{2,}\S' -and $lines[$i] -notmatch '^\s*-\s') {
            $item += ' ' + $lines[$i].Trim()
            $i++
        }
        [void]$parts.Add(('\u8226?  ' + (Convert-Inline (Convert-Escaped $item)) + '\par'))
        continue
    }
    # Plain paragraph: unwrap continuation lines into one flowing paragraph.
    $para = $line
    $i++
    while ($i -lt $lines.Count -and $lines[$i] -notmatch '^\s*$' -and
           $lines[$i] -notmatch '^(#{1,6}\s|```|\||\s*-\s)') {
        $para += ' ' + $lines[$i].Trim()
        $i++
    }
    [void]$parts.Add((Convert-Inline (Convert-Escaped $para)) + '\par\par')
}

[void]$parts.Add('}')
[System.IO.File]::WriteAllText($RtfPath, ($parts -join "`r`n"), [System.Text.Encoding]::ASCII)

# --- fail-closed QA on the artifact (never trust the write alone) ---
# Ported from the round-1 generator (f364065, 41-F1) so the EULA's claims are
# enforced at build time, not remembered: the artifact must be RTF, must claim
# GPL v3 (never the stale v2+ the hand-made RTF carried), must be balanced and
# pure ASCII, and every non-ASCII source char must have become a numeric \uN?
# escape (no bare \u control word — the "$code?"-interpolation trap renders as
# nothing in WordPad). The byte scan reads RAW bytes: decoding as ASCII would
# silently map non-ASCII bytes to '?' and make the check vacuous.
$out = [System.IO.File]::ReadAllText($RtfPath, [System.Text.Encoding]::ASCII)
if ($out -notmatch '^\{\\rtf1') { throw 'generated RTF missing header' }
if ($out.Contains('v2+')) { throw 'generated RTF still claims GPL v2+' }
if ($out -notmatch 'GPL v3') { throw 'generated RTF missing the GPL v3 claim' }
$opens = ([regex]::Matches($out, '\{')).Count
$closes = ([regex]::Matches($out, '\}')).Count
if ($opens -ne $closes) { throw "unbalanced RTF braces: $opens vs $closes" }
$nonAscii = @([System.IO.File]::ReadAllBytes($RtfPath) | Where-Object { $_ -gt 127 })
if ($nonAscii.Count -gt 0) { throw "non-ASCII byte survived: $($nonAscii[0])" }
# A bare \u is "backslash + u" NOT preceded by a literal backslash (that is
# RTF's \\ escape) and NOT followed by the -[0-9] of a valid negative signed-16
# wrap (\u-19679? is legal RTF for chars above U+7FFF).
if ($out -match '(?<!\\)\\u(?!-?[0-9])') { throw 'bare \u control word in RTF: escape emission broken' }
if ($script:rtfEscapes -ne $srcNonAscii) { throw "\u escape count $($script:rtfEscapes) != source non-ASCII count $srcNonAscii" }
Write-Host ("wrote {0} ({1} blocks, {2} bytes, braces {3}/{4}, \u escapes {5}) from {6}" -f $RtfPath, $parts.Count, (Get-Item $RtfPath).Length, $opens, $closes, $script:rtfEscapes, $MdPath)
