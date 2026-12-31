# Post-exit join using independent actual reference rectangles. Never emit the coordinates.
param([string]$Folder,[int]$Width,[int]$Height)
$ErrorActionPreference='Stop'
$units=@()
foreach ($line in [IO.File]::ReadAllLines("$Folder\units.dat")) {
    if ($line -cnotmatch '^[0-9]+ 50000( -?[0-9]+){4}$') { continue }
    $units+=,([int[]]$line.Split(' '))
}
$seen=@{}
$truth=$false
foreach ($line in [IO.File]::ReadAllLines("$Folder\truth.dat")) {
    if ($line -cmatch '^ORACLE( [0-9]+){8}$') { $line; $truth=$true; continue }
    if ($line -cnotmatch '^TAG( -?[0-9]+){8}$') { continue }
    $row=[int[]]$line.Substring(4).Split(' ')
    if ($row[0] -ne $Width -or $row[1] -ne $Height -or $seen.ContainsKey($row[2])) { continue }
    $seen[$row[2]]=$true
    $matchesFound=@()
    foreach ($n in $units) {
        $near=$true
        foreach ($i in 0..3) {
            if ([Math]::Abs($row[$i+4]-$n[$i+2]) -gt 2) { $near=$false }
        }
        if ($near) { $matchesFound+=$n[0] }
    }
    $id=if ($matchesFound.Count -eq 1) { $matchesFound[0] } else { -1 }
    'LAB LABEL {0} {1} {2} {3}' -f $row[2],$row[3],$id,$matchesFound.Count
}
if (!$truth -or !$seen.Count) { throw 'Missing independent reference' }
