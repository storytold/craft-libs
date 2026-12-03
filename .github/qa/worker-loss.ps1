$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Private queue test needs a disposable Windows runner' }
$out = New-Item -ItemType Directory evidence
$source = @(Get-ChildItem fixture -Recurse -Filter four-pages.pdf)
if ($source.Count -ne 1) { throw 'Expected one source PDF' }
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
foreach ($case in 'control','lost') {
    $queue = "Receipt-$case-$env:GITHUB_RUN_ID"
    $port = Join-Path $out.FullName "$case.pdf"
    $receiptPath = Join-Path $out.FullName "$case-receipt.json"
    $barrier = Join-Path $out.FullName 'ready-to-reply.pid'
    $exe = if ($case -eq 'control') { (Resolve-Path control/probe_receipt.exe).Path } else { (Resolve-Path probe-artifact/probe_receipt.exe).Path }
    Add-PrinterPort -Name $port
    Add-Printer -Name $queue -PortName $port -DriverName $driver -KeepPrintedJobs
    try {
        $p = Get-Printer -Name $queue -Full
        if ($p.Shared -or $p.DriverName -ne $driver -or $p.PortName -ne $port -or !$p.KeepPrintedJobs) { throw 'Unexpected queue settings' }
        Set-PrintConfiguration -PrinterName $queue -PaperSize Letter
        $wmi = Get-CimInstance Win32_Printer -Filter "Name='$queue'"
        $pause = Invoke-CimMethod -InputObject $wmi -MethodName Pause
        if ($pause.ReturnValue -ne 0) { throw "Cannot pause private queue ($($pause.ReturnValue))" }
        if ($case -eq 'lost') { $env:CRAFT_QA_PAUSE_BEFORE_RECEIPT = $barrier }
        $app = Start-Process -FilePath $exe -ArgumentList @($queue, ('"{0}"' -f $source[0].FullName), ('"{0}"' -f $receiptPath)) -WindowStyle Hidden -PassThru -RedirectStandardError "$out/$case-stderr.txt"
        $deadline = [datetime]::UtcNow.AddSeconds(115)
        do {
            $jobs = @(Get-PrintJob -PrinterName $queue)
            if ($jobs.Count -eq 1) { break }
            if ($jobs.Count -gt 1 -or $app.HasExited -or [datetime]::UtcNow -gt $deadline) { throw "Missing or duplicate job in $case, found $($jobs.Count)" }
            Start-Sleep -Milliseconds 150
        } while ($true)
        $jobId = $jobs[0].ID
        $jobs | Select-Object ID,JobStatus,TotalPages | ConvertTo-Json > "$out/$case-queue-before.json"
        if (Test-Path -LiteralPath $port) { throw 'Output appeared while the queue was paused' }
        $resume = Invoke-CimMethod -InputObject $wmi -MethodName Resume
        if ($resume.ReturnValue -ne 0) { throw "Cannot resume queue ($($resume.ReturnValue))" }
        if ($case -eq 'lost') {
            do {
                if ((Test-Path -LiteralPath $barrier) -and (Get-Item -LiteralPath $barrier).Length -gt 0) { break }
                if ($app.HasExited -or [datetime]::UtcNow -gt $deadline) { throw 'No acknowledgement barrier reached' }
                Start-Sleep -Milliseconds 100
            } while ($true)
            $childId = [int](Get-Content -Raw -LiteralPath $barrier)
            $childInfo = Get-CimInstance Win32_Process -Filter "ProcessId=$childId"
            if (!$childInfo -or $childInfo.ParentProcessId -ne $app.Id -or $childInfo.ExecutablePath -ne $exe -or $childInfo.CommandLine -notmatch '--craft-print-helper') { throw 'The worker does not belong to this probe' }
            $child = Get-Process -Id $childId
            [void]$child.Handle
            $child.Kill()
            if (!$child.WaitForExit(10000)) { throw 'Worker did not exit' }
            $exitCode = $child.ExitCode
            if ($exitCode -eq 0) { throw 'Expected an abnormal exit' }
        }
        if (!$app.WaitForExit(35000) -or $app.ExitCode -ne 0) { throw "No terminal outcome in $case" }
        $reply = Get-Content -Raw -LiteralPath $receiptPath | ConvertFrom-Json
        if ($case -eq 'lost') {
            $failure = $reply.Err.OutcomeUnknown
            if (!$failure -or $failure.receipt.job_id.Windows -ne $jobId -or $failure.status.ProcessExit -ne $exitCode) { throw 'Unknown outcome must retain the actual queue ID and worker exit code' }
        } elseif ($reply.Ok.job_id.Windows -ne $jobId) { throw 'Control receipt does not identify its job' }
        $deadline = [datetime]::UtcNow.AddSeconds(60)
        do {
            $final = @(Get-PrintJob -PrinterName $queue)
            if ($final.Count -ne 1 -or $final[0].ID -ne $jobId) { throw 'Queue changed jobs unexpectedly' }
            if ($final[0].TotalPages -eq 4 -and (Test-FinishedPdf $port)) { break }
            if ([datetime]::UtcNow -gt $deadline) { throw "Queue did not retain the completed job ($($final[0].JobStatus))" }
            Start-Sleep -Milliseconds 200
        } while ($true)
        $final | Select-Object ID,JobStatus,TotalPages | ConvertTo-Json > "$out/$case-queue-after.json"
    } finally {
        Remove-Item Env:CRAFT_QA_PAUSE_BEFORE_RECEIPT -ErrorAction SilentlyContinue
        Get-PrintJob -PrinterName $queue -ErrorAction SilentlyContinue | Remove-PrintJob -ErrorAction SilentlyContinue
        Remove-Printer -Name $queue
    }
}
