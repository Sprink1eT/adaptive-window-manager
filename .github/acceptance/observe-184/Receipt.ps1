function Test-ContrastEvent($Event, [string] $Repository, [string] $Branch, [string] $Sha) {
    return $Event.repository.full_name -ceq $Repository -and $Event.repository.private -eq $false -and
        $Event.created -eq $true -and $Event.deleted -eq $false -and
        $Event.before -ceq ('0' * 40) -and $Event.after -ceq $Sha -and $Event.ref -ceq $Branch
}

function Convert-ContrastReceipt {
    param([byte[]] $Output, [byte[]] $ErrorOutput, [uint32] $ExitCode)
    if ($ExitCode -ne 0 -or $null -eq $ErrorOutput -or $ErrorOutput.Length -ne 0 -or
        $null -eq $Output -or $Output.Length -gt 16384) { return $null }
    $text = [Text.UTF8Encoding]::new($false, $true).GetString($Output)
    $lines = [regex]::Split($text, '\r?\n')
    if ($lines.Length -lt 6 -or $lines.Length -gt 131 -or $lines[-1] -cne '' -or
        $lines[-2] -cne 'VM184 contrast_audit disabled=true fit=0 undo=0 history=0') { return $null }
    $rect = [regex]::Match($lines[0], '\AVM184 contrast_snapshot role=target generation=2 outer=\((-?[0-9]{1,10}),(-?[0-9]{1,10}),([0-9]{1,10}),([0-9]{1,10})\)\z')
    if (!$rect.Success) { return $null }
    $outer = @(foreach ($index in 1..4) {
        $value = 0
        if (![int]::TryParse($rect.Groups[$index].Value, [ref]$value)) { return $null }
        $value
    })
    if ($outer.Length -ne 4 -or $outer[2] -le 0 -or $outer[3] -le 0) { return $null }
    $events = [Collections.Generic.List[object]]::new()
    $last = 0
    $showing = $false
    for ($i = 1; $i -lt ($lines.Length - 2); $i++) {
        $match = [regex]::Match($lines[$i], '\AVM184 contrast role=target generation=2 elapsed_ms=([0-9]{1,5}) message=(Created|Showing|Hiding|FocusGained|FocusLost|PositionChanged|Destroyed)\z')
        if (!$match.Success) { return $null }
        $elapsed = [int]$match.Groups[1].Value
        $kind = $match.Groups[2].Value
        if ($elapsed -lt $last -or $elapsed -gt 85000 -or
            (($kind -ceq 'Created') -ne ($i -eq 1)) -or
            (($kind -ceq 'Destroyed') -ne ($i -eq $lines.Length - 3))) { return $null }
        if ($kind -ceq 'Showing') { $showing = $true }
        $events.Add([ordered]@{ elapsed_ms = $elapsed; message = $kind })
        $last = $elapsed
    }
    if (!$showing) { return $null }
    return [ordered]@{ role = 'target'; generation = 2; outer = $outer; events = $events;
                       audit = [ordered]@{ disabled = $true; fit = 0; undo = 0; history = 0 } }
}

function Test-ContrastCompletion($Result, $Sample, [long]$ElapsedMs) {
    return $null -ne $Result -and $Result.Stage -ceq 'complete' -and
        $Result.ProcessExited -and $Result.TreeEmpty -and !$Result.ForcedStop -and
        $Result.ExitCode -eq 0 -and $null -ne $Sample -and $ElapsedMs -lt 105000
}
