param([string]$Ids)
$ErrorActionPreference = 'Stop'
$selected = [int[]]($Ids.Split(','))
$rows = @(Get-CimInstance Win32_PerfRawData_PerfProc_Process)
$tree = @($selected[0])
do {
    $extra = @($rows | Where-Object {
        $_.CreatingProcessID -in $tree -and $_.IDProcess -notin $tree
    } | ForEach-Object { $_.IDProcess })
    $tree += $extra
} while ($extra.Count)
foreach ($id in ($tree + $selected[1..($selected.Count-1)])) {
    $data = $rows | Where-Object IDProcess -eq $id
    $p = Get-Process -Id $id
    "$id $($data.PrivateBytes) $($data.WorkingSetPrivate) $($p.Handles) $($p.CPU)"
}
