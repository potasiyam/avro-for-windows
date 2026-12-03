# Windows collation order of the bhalo candidate set (en-US user locale),
# built from codepoints to survive any script-encoding mangling.
# Items: bohal, bhe_l, bhal, bhalo, bhoal, bohalo, bhalo_splice
$B  = 0x09AC; $BH = 0x09AD; $H = 0x09B9; $L = 0x09B2; $AA = 0x09BE
$E  = 0x098F; $Y  = 0x09DF; $OK = 0x09CB; $O = 0x0993
function S([int[]]$cps) { -join ($cps | ForEach-Object { [char]$_ }) }
$items = @(
    (S @($B, $BH, $AA, $L)),        # বহাল
    (S @($BH, $E, $L)),             # ভএল
    (S @($BH, $AA, $L)),            # ভাল
    (S @($BH, $AA, $L, $OK)),       # ভালো
    (S @($BH, $Y, $AA, $L)),        # ভয়াল
    (S @($B, $BH, $AA, $L, $OK)),   # বহালও
    (S @($BH, $AA, $L, $O))         # ভালও
)
Write-Output ("culture: " + [cultureinfo]::CurrentCulture.Name)
$sorted = $items | Sort-Object -Culture ([cultureinfo]::CurrentCulture)
Write-Output "--- collated order ---"
foreach ($w in $sorted) {
    $cps = ($w.ToCharArray() | ForEach-Object { "U+{0:X4}" -f [int]$_ }) -join " "
    Write-Output ("  $w   [$cps]")
}
