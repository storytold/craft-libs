$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Private queue test requires a hosted Windows worker' }
$out = New-Item -ItemType Directory evidence
$source = @(Get-ChildItem fixture -Recurse -Filter four-pages.pdf)
if ($source.Count -ne 1) { throw 'Missing numbered source' }
$exe = Join-Path $env:CARGO_TARGET_DIR 'debug/examples/probe_receipt.exe'
$driver = 'Microsoft Print to PDF'
Start-Service Spooler
if (!(Get-PrinterDriver -Name $driver -ErrorAction SilentlyContinue)) { Add-PrinterDriver -Name $driver }
foreach ($case in 'complete','remove') {
    $queue = "Receipt-$case-$env:GITHUB_RUN_ID"
    $port = Join-Path $out.FullName "$case.pdf"
    $path = Join-Path $out.FullName "$case-receipt.json"
    Add-PrinterPort -Name $port
    Add-Printer -Name $queue -PortName $port -DriverName $driver
    $registered = Get-Printer -Name $queue
    if ($registered.Shared -or $registered.DriverName -ne $driver -or $registered.PortName -ne $port) { throw 'Unexpected queue destination' }
    Set-PrintConfiguration -PrinterName $queue -PaperSize Letter
    $wmi = Get-CimInstance Win32_Printer -Filter "Name='$queue'"
    $pause = Invoke-CimMethod -InputObject $wmi -MethodName Pause
    if ($pause.ReturnValue -ne 0) { throw "Cannot pause private queue ($($pause.ReturnValue))" }
    $proc = Start-Process -FilePath $exe -ArgumentList @($queue, ('"{0}"' -f $source[0].FullName), ('"{0}"' -f $path)) -WindowStyle Hidden -PassThru -RedirectStandardError "$out/$case-stderr.txt"
    $deadline = [datetime]::UtcNow.AddSeconds(70)
    do {
        $jobs = @(Get-PrintJob -PrinterName $queue)
        if ($jobs.Count -gt 0) { break }
        if ($proc.HasExited) { throw "No native job seen before probe exit $($proc.ExitCode)" }
        Start-Sleep -Milliseconds 100
    } while ([datetime]::UtcNow -lt $deadline)
    if ($jobs.Count -ne 1) { throw "Expected one job on $queue, got $($jobs.Count)" }
    $job = $jobs[0]
    $job | Select-Object Id,PrinterName,DocumentName,JobStatus | ConvertTo-Json | Set-Content "$out/$case-queue.json"
    if ($case -eq 'remove') {
        Remove-PrintJob -PrinterName $queue -ID $job.ID
    }
    $resume = Invoke-CimMethod -InputObject $wmi -MethodName Resume
    if ($resume.ReturnValue -ne 0) { throw "Cannot resume private queue ($($resume.ReturnValue))" }
    if (!$proc.WaitForExit(165000) -or $proc.ExitCode -ne 0) { throw 'Print probe did not exit successfully' }
    $outcome = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
    $receipt = if ($null -ne $outcome.Ok) { $outcome.Ok } else { $outcome.Err.OutcomeUnknown.receipt }
    if ($case -eq 'complete') {
        $limit = [datetime]::UtcNow.AddSeconds(40)
        while (!(Test-Path -LiteralPath $port) -or (Get-PrintJob -PrinterName $queue)) {
            if ([datetime]::UtcNow -gt $limit) { throw 'Accepted job did not produce output' }
            Start-Sleep -Milliseconds 200
        }
    }
    $row = [ordered]@{
        case = $case; queue_job_id = $job.ID; receipt_job_id = $receipt.job_id.Windows
        succeeded = ($null -ne $outcome.Ok); captured_output = (Test-Path -LiteralPath $port)
        matches = ($null -ne $receipt -and $receipt.job_id.Windows -eq $job.ID)
    }
    [pscustomobject]$row | ConvertTo-Json | Tee-Object "$out/$case-check.json"
}
$success = Get-Content -Raw evidence/complete-check.json | ConvertFrom-Json
$removed = Get-Content -Raw evidence/remove-check.json | ConvertFrom-Json
if (!$success.matches -or !$success.succeeded -or !$success.captured_output -or !$removed.matches -or $removed.captured_output) {
    throw 'The receipt should identify each queued job; only the resumed job should print'
}
