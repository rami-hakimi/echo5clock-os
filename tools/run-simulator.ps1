# Starts the simulator with this PC's time zone, including its daylight-saving rule.
# Extra arguments are passed on, for example: --state my-clock.txt
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$program = Join-Path $root 'target\release\e5-sim.exe'
if (-not (Test-Path $program)) {
    Write-Error "Build it first: cargo build --release -p e5-sim   (see docs/simulator.md)"
}

function Format-Offset([TimeSpan]$offset, [switch]$Name) {
    # POSIX offsets have the opposite sign to the usual one.
    $sign = if ($offset -lt [TimeSpan]::Zero) { '-' } else { '+' }
    if ($Name) { return '<{0}{1}>' -f $sign, $offset.ToString('hhmm') }
    '{0}{1}' -f $(if ($sign -eq '+') { '-' } else { '+' }), $offset.ToString('hh\:mm')
}
function Format-Change($change) {
    if ($change.IsFixedDateRule) { return $null }
    $time = $change.TimeOfDay.ToString('HH\:mm\:ss')
    'M{0}.{1}.{2}/{3}' -f $change.Month, $change.Week, [int]$change.DayOfWeek, $time
}

$local = [TimeZoneInfo]::Local
$now = Get-Date
$rule = $local.GetAdjustmentRules() | Where-Object { $_.DateStart -le $now.Date -and $_.DateEnd -ge $now.Date } |
    Select-Object -First 1
$start = $end = $null
if ($rule -and $rule.DaylightDelta -ne [TimeSpan]::Zero) {
    $start = Format-Change $rule.DaylightTransitionStart
    $end = Format-Change $rule.DaylightTransitionEnd
}
if ($start -and $end) {
    $standard = $local.BaseUtcOffset
    $summer = $standard + $rule.DaylightDelta
    $zone = (Format-Offset $standard -Name) + (Format-Offset $standard) +
        (Format-Offset $summer -Name) + (Format-Offset $summer) + ",$start,$end"
} else {
    # No yearly rule that can be expressed: today's offset is right until the next change.
    $offset = $local.GetUtcOffset($now)
    $zone = (Format-Offset $offset -Name) + (Format-Offset $offset)
}
Write-Host "Time zone: $zone"
& $program --zone $zone @args
exit $LASTEXITCODE
