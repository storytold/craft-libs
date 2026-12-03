$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Private queue test needs a disposable Windows runner' }
$out = New-Item -ItemType Directory evidence
$source = @(Get-ChildItem fixture -Recurse -Filter four-pages.pdf)
if ($source.Count -ne 1) { throw 'Expected the numbered fixture' }
$driver = 'Microsoft Print to PDF'
Start-Service Spooler
if (!(Get-PrinterDriver -Name $driver -ErrorAction SilentlyContinue)) { Add-PrinterDriver -Name $driver }
function Test-FinishedPdf([string]$Path) {
    if (!(Test-Path -LiteralPath $Path)) { return $false }
    try {
        $file = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::None)
    } catch [IO.IOException] {
        return $false
    }
    try {
        if ($file.Length -lt 128) { return $false }
        [void]$file.Seek(-128, [IO.SeekOrigin]::End)
        $tail = [byte[]]::new(128)
        $file.ReadExactly($tail, 0, $tail.Length)
        return [Text.Encoding]::ASCII.GetString($tail) -match '%%EOF\s*$'
    } finally { $file.Dispose() }
}
foreach ($case in 'normal','panic') {
    $queue = "Tracked-$case-$env:GITHUB_RUN_ID"
    $port = Join-Path $out.FullName "$case.pdf"
    $path = Join-Path $out.FullName "$case.json"
    Add-PrinterPort -Name $port
    Add-Printer -Name $queue -PortName $port -DriverName $driver -KeepPrintedJobs
    try {
        $p = Get-Printer -Name $queue -Full
        if ($p.Shared -or $p.PortName -ne $port -or $p.DriverName -ne $driver) { throw 'Unexpected printer' }
        Set-PrintConfiguration -PrinterName $queue -PaperSize Letter
        & ./probe-artifact/probe_receipt.exe $queue $source[0].FullName $path $case
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
        $r = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
        $deadline = [datetime]::UtcNow.AddSeconds(90)
        do {
            $entries = @(Get-PrintJob -PrinterName $queue)
            if ($entries.Count -ne 1 -or $entries[0].ID -ne $r.receipt.job_id.Windows) { throw 'Expected only the tracked job and its actual queue ID' }
            if ($entries[0].TotalPages -eq 4 -and (Test-FinishedPdf $port)) { break }
            if ([datetime]::UtcNow -gt $deadline) { throw 'Expected a complete PDF' }
            Start-Sleep -Milliseconds 200
        } while ($true)
        $entries | Select-Object ID,JobStatus,TotalPages | ConvertTo-Json > "$out/$case-queue.json"
    } finally {
        Get-PrintJob -PrinterName $queue -ErrorAction SilentlyContinue | Remove-PrintJob -ErrorAction SilentlyContinue
        Remove-Printer -Name $queue
    }
}
