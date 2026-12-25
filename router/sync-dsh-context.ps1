# Keep DSH's strata context window in step with the router's --max-context (qwen4) or --ctx (nemochonk).
# Called from run-strata-router.bat before the router starts. Under SYSTEM the bat points
# USERPROFILE at the Strata user's profile, so the path below is that desktop profile in both cases.
# DSH resolves its profile per request, so a change here needs no DSH restart.
param(
    [string]$ConfigPath = (Join-Path $PSScriptRoot 'strata-router.json'),
    [string]$PatchPath = (Join-Path $env:USERPROFILE '.dsh\profiles\desktop\cordis.patch.yml')
)
$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $ConfigPath)) { Write-Output "dsh-context: no router config at $ConfigPath"; exit 0 }
if (-not (Test-Path -LiteralPath $PatchPath)) { Write-Output "dsh-context: no DSH desktop profile at $PatchPath (nothing to sync)"; exit 0 }

try { $cfg = Get-Content -Raw -LiteralPath $ConfigPath -Encoding UTF8 | ConvertFrom-Json } catch { Write-Output "dsh-context: bad router config: $($_.Exception.Message)"; exit 1 }
$a = @($cfg.args)
$i = [Array]::IndexOf($a, '--max-context')
$tokens = 0
if ($i -lt 0 -or $i + 1 -ge $a.Count -or -not [int]::TryParse([string]$a[$i + 1], [ref]$tokens) -or $tokens -le 0) {
    # nemochonk configs carry their window in --ctx (elastic KV), not --max-context.
    $i = [Array]::IndexOf($a, '--ctx')
    $tokens = 0
    if ($i -lt 0 -or $i + 1 -ge $a.Count -or -not [int]::TryParse([string]$a[$i + 1], [ref]$tokens) -or $tokens -le 0) {
        Write-Output 'dsh-context: no valid --max-context/--ctx in router config (nothing changed)'
        exit 1
    }
}

$text = [IO.File]::ReadAllText($PatchPath, [Text.Encoding]::UTF8)
$nl = if ($text.Contains("`r`n")) { "`r`n" } else { "`n" }
$lines = @($text -split "`r?`n")

# Locate the "strata:" provider key under llm-pi-ai providers, then its block by indentation.
$start = -1
$indent = 0
for ($j = 0; $j -lt $lines.Count; $j++) {
    if ($lines[$j] -cmatch '^(\s*)strata:\s*(#.*)?$') { $start = $j; $indent = $Matches[1].Length; break }
}
if ($start -lt 0) { Write-Output 'dsh-context: no strata provider in DSH profile (nothing changed)'; exit 0 }
$end = $lines.Count
for ($j = $start + 1; $j -lt $lines.Count; $j++) {
    $l = $lines[$j]
    if ($l -match '^\s*$' -or $l -match '^\s*#') { continue }
    $ind = ($l -replace '^(\s*).*$', '$1').Length
    if ($ind -le $indent) { $end = $j; break }
}

$changed = 0
for ($j = $start + 1; $j -lt $end; $j++) {
    if ($lines[$j] -match '^(\s*)contextWindow:\s*\d+\s*(#.*)?$') {
        $lines[$j] = "$($Matches[1])contextWindow: $tokens"
        $changed++
    }
}
if ($changed -eq 0) { Write-Output 'dsh-context: no contextWindow under the strata provider (nothing changed)'; exit 0 }

$new = ($lines -join $nl)
if ($new -ne $text) {
    [IO.File]::WriteAllText($PatchPath, $new, (New-Object System.Text.UTF8Encoding($false)))
    Write-Output "dsh-context: strata contextWindow -> $tokens ($changed model(s))"
} else {
    Write-Output "dsh-context: strata contextWindow already $tokens ($changed model(s))"
}
