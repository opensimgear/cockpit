<# Smoke-test the actual portable ZIP and NSIS installer in Windows Sandbox.
   Optional -Receiver stages the repository's native_receiver.exe to check
   keyboard layouts and foreground handoff between two processes with the
   packaged worker inside this disconnected VM.
   -CheckWorkerRecovery also runs fault injection in that debug receiver's
   private worker. It never sets fault flags on the packaged executables.
   No driver installer or host input is invoked. #>
[CmdletBinding(DefaultParameterSetName='Host')]
param(
    [Parameter(Mandatory,ParameterSetName='Host')][string]$Artifacts,
    [Parameter(Mandatory,ParameterSetName='Host')][string]$Scratch,
    [Parameter(ParameterSetName='Host')][string]$Receiver,
    [Parameter(ParameterSetName='Host')][switch]$CheckWorkerRecovery,
    [Parameter(Mandatory,ParameterSetName='Guest')][guid]$GuestRun
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest

function Confirm-Files([string]$Folder) {
    $items = @(Get-Content -LiteralPath (Join-Path $Folder 'SHA256SUMS'))
    if ($items.Count -ne 2) { throw 'Expected exactly two release files' }
    $hashes = @{}
    foreach ($item in $items) {
        if ($item -cnotmatch '^([a-f0-9]{64})  (OpenSimGear-Cockpit_[0-9a-zA-Z.+-]+_windows_x64-(portable\.zip|setup\.exe))$') {
            throw 'Unexpected release checksum entry'
        }
        $file = Get-Item -LiteralPath (Join-Path $Folder $Matches[2])
        if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (Get-FileHash -LiteralPath $file.FullName).Hash -ne $Matches[1]) { throw "Invalid package $($file.Name)" }
        $hashes.Add($file.Name, $Matches[1])
    }
    $name = @($hashes.Keys | Where-Object { $_.EndsWith('-portable.zip') })
    if ($name.Count -ne 1 -or !$hashes.ContainsKey($name[0].Replace('-portable.zip','-setup.exe'))) { throw 'Package versions differ' }
    return $hashes
}

function Confirm-Launch($Exe, $Database) {
    $app = Start-Process -FilePath $Exe -WorkingDirectory (Split-Path $Exe) -PassThru
    $until = [DateTime]::UtcNow.AddSeconds(35)
    while ($true) {
        $app.Refresh()
        if ($app.HasExited) { throw "App exited before startup, code $($app.ExitCode)" }
        if ($app.MainWindowHandle -ne 0 -and $app.Responding -and (Test-Path -LiteralPath $Database)) {
            $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($app.Id) AND Name = 'msedgewebview2.exe'")
            if ($children.Count -gt 0) { break }
        }
        if ([DateTime]::UtcNow -gt $until) { throw "No responsive WebView and database for $Exe" }
        Start-Sleep -Milliseconds 300
    }
    if (!$app.CloseMainWindow() -or !$app.WaitForExit(15000) -or $app.ExitCode -ne 0) {
        throw 'Cockpit did not close normally'
    }
    $stream = [IO.File]::OpenRead($Database)
    try {
        $header = New-Object byte[] 16
        if ($stream.Read($header,0,16) -ne 16 -or [Text.Encoding]::ASCII.GetString($header,0,15) -cne 'SQLite format 3') {
            throw 'Unexpected database format'
        }
    } finally { $stream.Dispose() }
}

function Invoke-Package([string]$Path,[string[]]$Arguments) {
    $process = Start-Process -FilePath $Path -ArgumentList $Arguments -PassThru
    if (!$process.WaitForExit(60000) -or $process.ExitCode -ne 0) { throw "Installer or uninstall failed at $Path" }
}

function Invoke-ReceiverCheck($Info, [string]$Arguments) {
    $Info.Arguments = $Arguments
    $probe = [Diagnostics.Process]::Start($Info)
    try {
        if (!$probe.WaitForExit(31000)) { throw "Receiver timed out on $Arguments" }
        $probe.WaitForExit()
        if ($probe.ExitCode -ne 0) { throw "Receiver exit $($probe.ExitCode). $($probe.StandardError.ReadToEnd())" }
        return $probe.Id
    } finally {
        if (!$probe.HasExited) { $probe.Kill() }
        $probe.Dispose()
    }
}

function Get-NsisExecutableHash([string]$PortableExe) {
    # Tauri patches the bundle type for NSIS. Derive the exact expected bytes
    # in memory from the verified portable binary before launching either app.
    $bytes = [IO.File]::ReadAllBytes($PortableExe)
    $marker = '__TAURI_BUNDLE_TYPE_VAR_UNK'
    $ascii = [Text.Encoding]::ASCII.GetString($bytes)
    $offset = $ascii.IndexOf($marker, [StringComparison]::Ordinal)
    if ($offset -lt 0 -or $offset -ne $ascii.LastIndexOf($marker, [StringComparison]::Ordinal)) {
        throw 'Expected a unique Tauri bundle type marker'
    }
    [Text.Encoding]::ASCII.GetBytes('NSS').CopyTo($bytes, $offset + $marker.Length - 3)
    $sha = [Security.Cryptography.SHA256]::Create()
    try { [BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-', '') }
    finally { $sha.Dispose() }
}

function Confirm-DriverAbsence {
    foreach ($driver in 'vjoy','HidHide') {
        if ((Test-Path -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\$driver") -or
            (Test-Path -LiteralPath "$env:SystemRoot\System32\drivers\$driver.sys")) {
            throw "Optional driver $driver is present in the clean-install guest"
        }
    }
}

function Confirm-Worker([string]$Exe) {
    # Check the shipped worker without sending an activation or input frame.
    # Each fresh process must acquire and release the same session lock.
    $work = Split-Path $Exe
    $stdinFile = Join-Path $work 'worker-stdin'
    $stdoutFile = Join-Path $work 'worker-stdout'
    $stderrFile = Join-Path $work 'worker-stderr'
    [IO.File]::WriteAllBytes($stdinFile, [byte[]]@())
    # Give the worker a real zero-byte file. Windows PowerShell 5's text
    # redirection can add a preamble or lose the exit code of a fast process.
    $start = New-Object Diagnostics.ProcessStartInfo
    $start.FileName = "$env:SystemRoot\System32\cmd.exe"
    $start.WorkingDirectory = $work
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.Arguments = '/d /c .\osg-cockpit.exe --osg-desktop-input-worker <worker-stdin >worker-stdout 2>worker-stderr'
    foreach ($cycle in 1..3) {
        $worker = [Diagnostics.Process]::Start($start)
        try {
            if (!$worker.WaitForExit(5000)) { throw "Worker $cycle missed the EOF deadline" }
            $worker.WaitForExit()
            $raw = [IO.File]::ReadAllText($stdoutFile)
            $err = [IO.File]::ReadAllText($stderrFile)
            if ($worker.ExitCode -ne 0 -or $err.Length -ne 0 -or
                [Text.Encoding]::UTF8.GetByteCount($raw) -gt 1024 -or $raw.Trim() -match '[\r\n]') {
                $info = ($raw.Trim() + ' ' + $err.Trim()).Trim()
                throw "Worker $cycle exited $($worker.ExitCode) with invalid output $($info.Substring(0,[Math]::Min(300,$info.Length)))"
            }
            $hello = $raw | ConvertFrom-Json
            if ((@($hello.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'backend,ok,protocol' -or
                $hello.protocol -ne 1 -or $hello.backend -cne 'desktop-input' -or $hello.ok -ne $true) {
                throw "Worker $cycle handshake failed"
            }
        } finally {
            if (!$worker.HasExited) { $worker.Kill() }
            $worker.Dispose()
        }
    }
}

if ($PSCmdlet.ParameterSetName -eq 'Guest') {
    $inputRoot = 'C:\CockpitPreview'
    $output = 'C:\CockpitResult'
    if ($env:USERNAME -ne 'WDAGUtilityAccount' -or $PSCommandPath -ne "$inputRoot\guest.ps1" -or
        $env:OSG_SQLITE_DATABASE -or [guid](Get-Content "$inputRoot\run.txt" -Raw) -ne $GuestRun) {
        throw 'Dedicated Windows Sandbox required'
    }
    try {
        $hashes = Confirm-Files $inputRoot
        $archive = @($hashes.Keys | Where-Object { $_.EndsWith('.zip') })[0]
        $installer = $archive.Replace('-portable.zip','-setup.exe')
        $root = Join-Path 'C:\' "Cockpit-$GuestRun"
        $installed = "$root\installed"
        $portable = "$root\OpenSimGear-Cockpit"
        $appData = "$env:APPDATA\OpenSimGear\Cockpit\cockpit.sqlite3"
        $layoutChecks = @()
        $handoff = $null
        $workerRecovery = $false
        if ((Test-Path $root) -or (Test-Path $appData)) { throw 'Unclean guest' }
        Confirm-DriverAbsence
        Expand-Archive -LiteralPath "$inputRoot\$archive" -DestinationPath $root
        $q = Get-Content "$portable\qualification.json" -Raw | ConvertFrom-Json
        if ($q.qualified -ne $false -or $q.buildKind -ne 'development' -or
            !(Test-Path "$portable\cockpit.portable" -PathType Leaf) -or (Test-Path "$portable\cockpit.sqlite3")) {
            throw 'Expected a fresh development portable package'
        }
        foreach ($mode in @('portable','installed')) {
            if ($mode -eq 'installed') {
                Invoke-Package "$inputRoot\$installer" @('/S',"/D=$installed")
                if ((Test-Path "$installed\cockpit.portable") -or (Test-Path $appData)) { throw 'Unexpected installed state' }
                $dir = $installed
                $expected = $installedHash
            } else {
                $dir = $portable
                $expected = $q.sha256
            }
            $exe = "$dir\osg-cockpit.exe"
            if ((Get-FileHash $exe).Hash -ne $expected) { throw "$mode executable changed" }
            if ($mode -eq 'portable') { $installedHash = Get-NsisExecutableHash $exe }
            foreach ($dep in $q.optionalDependenciesBundled) {
                if ((Get-FileHash (Join-Path "$dir\dependencies" $dep.filename)).Hash -ne $dep.sha256) { throw 'Bundled dependency mismatch' }
            }
            Confirm-DriverAbsence
            Confirm-Worker $exe
        }
        if (Test-Path "$inputRoot\receiver.exe") {
            $receiverHash = (Get-Content "$inputRoot\receiver.sha256" -Raw).Trim()
            if ((Get-FileHash "$inputRoot\receiver.exe").Hash -ne $receiverHash) { throw 'Receiver changed' }
            $info = New-Object Diagnostics.ProcessStartInfo
            $info.FileName = "$inputRoot\receiver.exe"
            $info.WorkingDirectory = $root
            $info.UseShellExecute = $false
            $info.RedirectStandardError = $true
            $info.CreateNoWindow = $true
            $firstReceiver = Invoke-ReceiverCheck $info '--accept-sandbox-layouts both'
            $handoff = Get-Content "$output\handoff.json" -Raw | ConvertFrom-Json
            if ($handoff.from -ne $firstReceiver -or $handoff.to -le 0 -or $handoff.to -eq $firstReceiver -or
                $handoff.previousIneligible -ne $true) {
                throw 'Expected an independent foreground receiver and rejection of the old application scope'
            }
            foreach ($mode in @('portable','installed')) {
                foreach ($prefix in @('', 'second-')) {
                    $receiverPid = if ($prefix) { $handoff.to } else { $handoff.from }
                    $proof = Get-Content "$output\$prefix$mode-layouts.json" -Raw | ConvertFrom-Json
                    if ($proof.receiver -ne $receiverPid -or $proof.mode -ne $mode -or
                        ($proof.layouts.layout -join ',') -ne '00000409,00000407' -or
                        ($proof.layouts[0].characters -join ',') -ne '121' -or
                        ($proof.layouts[1].characters -join ',') -ne '122,64' -or
                        !$proof.releaseOnPipeClose -or !$proof.releaseOnLeaseExpiry -or !$proof.expiredRenewalRejected) {
                        throw "Missing $prefix$mode layout or interrupted hold evidence"
                    }
                }
                $layoutChecks += $mode
            }
            if (Test-Path "$inputRoot\check-recovery" -PathType Leaf) {
                $null = Invoke-ReceiverCheck $info "--accept-worker-lifecycle $output\lifecycle.json"
                $null = Invoke-ReceiverCheck $info "--accept-worker-input $output\interrupted.json"
                $cycles = Get-Content "$output\lifecycle.json" -Raw | ConvertFrom-Json
                $loss = Get-Content "$output\interrupted.json" -Raw | ConvertFrom-Json
                $death = @($loss.checks | Where-Object { $_.case -eq 'actual-worker-death-after-sendinput-before-ack' })
                $parent = @($loss.checks | Where-Object { $_.case -eq 'actual-parent-exit-worker-cleanup' })
                $focus = @($loss.checks | Where-Object { $_.case -eq 'real-focus-loss-and-neutral-rearm' })
                if ($cycles.checks.Count -ne 3 -or $cycles.nativeInputSubmitted -ne $false -or
                    $focus.Count -ne 1 -or !$focus[0].receiverPairObserved -or $focus[0].resumedWithoutArm -ne $false -or
                    $parent.Count -ne 1 -or $parent[0].receiverDownCount -ne 1 -or $parent[0].parentExitCode -ne 87 -or
                    $death.Count -ne 1 -or !$death[0].replayBlocked -or !$death[0].possibleHeldPreserved -or
                    $death[0].receiverDownCount -ne 1 -or $death[0].receiverReleaseBeforeRecovery -ne 0 -or
                    !$death[0].receiverReleaseAfterRecovery -or !$parent[0].restartBlocked -or
                    !$parent[0].receiverReleaseObserved -or $loss.productionQualified -ne $false) {
                    throw 'Missing interrupted worker or recovery evidence'
                }
                $workerRecovery = $true
            }
        }
        if ((Test-Path $appData) -or (Test-Path "$portable\cockpit.sqlite3") -or
            (Test-Path "$installed\cockpit.sqlite3")) { throw "Private worker opened a workspace" }
        # Verify the private workers before starting any WebView processes.
        foreach ($mode in @('portable','installed')) {
            $dir = if ($mode -eq 'portable') { $portable } else { $installed }
            $database = if ($mode -eq 'portable') { "$portable\cockpit.sqlite3" } else { $appData }
            $exe = "$dir\osg-cockpit.exe"
            $expected = if ($mode -eq 'portable') { $q.sha256 } else { $installedHash }
            if ((Get-FileHash $exe).Hash -ne $expected) { throw "$mode executable changed" }
            Confirm-Launch $exe $database
            Confirm-Launch $exe $database
            Confirm-DriverAbsence
            if ($mode -eq 'portable' -and (Test-Path $appData)) { throw 'Portable workspace leaked into installed storage' }
            if (Test-Path "$installed\cockpit.sqlite3") { throw 'Installed workspace used portable storage' }
        }
        Invoke-Package "$installed\uninstall.exe" @('/S')
        $until = [DateTime]::UtcNow.AddSeconds(15)
        while ((Test-Path $exe) -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Milliseconds 250 }
        if ((Test-Path $exe) -or !(Test-Path "$portable\cockpit.sqlite3")) { throw 'Unexpected uninstall state' }
        $result = @{run="$GuestRun";passed=$true;packages=$hashes;exe=$q.sha256;installedExe=$installedHash;launches=4;uninstall=$true;
                    workerHandshakes=6;layoutChecks=$layoutChecks;foregroundHandoff=$handoff;debugWorkerRecovery=$workerRecovery;
                    optionalDriversAbsent=$true;
                    os=[Environment]::OSVersion.VersionString;qualified=$false}
    } catch {
        $result = @{run="$GuestRun";passed=$false;error=$_.Exception.Message;line=$_.InvocationInfo.ScriptLineNumber}
    }
    $result | ConvertTo-Json | Set-Content "$output\result.tmp"
    Move-Item "$output\result.tmp" "$output\result.json"
    return
}

function Get-Sessions {
    $sessions = @(& wsb.exe list)
    if ($LASTEXITCODE) { throw 'Windows Sandbox is unavailable' }
    foreach ($entry in $sessions) { if ($entry.Trim()) { [guid]::Parse($entry.Trim()) } }
}
if ($CheckWorkerRecovery -and !$Receiver) { throw '-CheckWorkerRecovery requires a debug -Receiver' }
if (@(Get-Sessions).Count) { throw 'Existing Sandbox session. Use an idle test host.' }
$hashes = Confirm-Files $Artifacts
$session = [guid]::NewGuid()
$base = (Get-Item -LiteralPath $Scratch).FullName
if ($base -notmatch '^[A-Za-z]:\\(?:.*\\)?\.research(?:\\|$)') { throw 'Use an existing .research folder on a local disk' }
$dir = Join-Path $base "preview-$session"
$inputs = "$dir\inputs"
$results = "$dir\results"
New-Item -ItemType Directory -Path $dir,$inputs,$results | Out-Null
foreach ($file in @($hashes.Keys) + 'SHA256SUMS') {
    Copy-Item -LiteralPath (Join-Path $Artifacts $file) -Destination $inputs
}
Copy-Item -LiteralPath $PSCommandPath -Destination "$inputs\guest.ps1"
if ($Receiver) {
    $probe = Get-Item -LiteralPath $Receiver
    if ($probe.Name -ne 'native_receiver.exe' -or ($probe.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Use the native_receiver.exe built from the desktop-output example'
    }
    (Get-FileHash -LiteralPath $probe.FullName).Hash | Set-Content "$inputs\receiver.sha256" -Encoding ascii
    Copy-Item -LiteralPath $probe.FullName -Destination "$inputs\receiver.exe"
    if ($CheckWorkerRecovery) { New-Item -ItemType File -Path "$inputs\check-recovery" | Out-Null }
    # The Rust example uses the dynamic MSVC runtime. Keep it alongside
    # the receiver only. The two Cockpit packages must start independently.
    Copy-Item -LiteralPath "$env:SystemRoot\System32\vcruntime140.dll" -Destination $inputs
}
$session.ToString() | Set-Content "$inputs\run.txt" -Encoding ascii
$config = @"
<Configuration>
<Networking>Disable</Networking><ClipboardRedirection>Disable</ClipboardRedirection>
<PrinterRedirection>Disable</PrinterRedirection><AudioInput>Disable</AudioInput><VideoInput>Disable</VideoInput>
<MappedFolders>
<MappedFolder><HostFolder>$([Security.SecurityElement]::Escape($inputs))</HostFolder><SandboxFolder>C:\CockpitPreview</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
<MappedFolder><HostFolder>$([Security.SecurityElement]::Escape($results))</HostFolder><SandboxFolder>C:\CockpitResult</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
</MappedFolders>
<LogonCommand><Command>powershell.exe -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File C:\CockpitPreview\guest.ps1 -GuestRun $session</Command></LogonCommand>
</Configuration>
"@
$config | Set-Content "$dir\test.wsb"
Write-Output "Guest evidence in $results"
$started = $false
try {
    & wsb.exe start --config $config --id $session
    if ($LASTEXITCODE) { throw 'Sandbox launch failed' }
    $started = $true
    $current = @(Get-Sessions)
    if ($current.Count -ne 1 -or $current[0] -ne $session) { throw 'No exclusive matching session' }
    & wsb.exe connect --id $session
    if ($LASTEXITCODE) { throw 'Sandbox connection failed' }
    $until = [DateTime]::UtcNow.AddSeconds(370)
    while (!(Test-Path "$results\result.json") -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Seconds 2 }
    $receipt = Get-Content "$results\result.json" -Raw | ConvertFrom-Json
    if ($receipt.run -ne "$session" -or $receipt.passed -ne $true) { throw ($receipt | ConvertTo-Json) }
    if ($Receiver -and (($receipt.layoutChecks -join ',') -ne 'portable,installed' -or
        $receipt.foregroundHandoff.previousIneligible -ne $true)) { throw 'Missing packaged receiver checks' }
    if ($CheckWorkerRecovery -and $receipt.debugWorkerRecovery -ne $true) { throw 'Missing debug worker checks' }
    foreach ($file in $hashes.Keys) {
        if ($receipt.packages.$file -ne $hashes[$file]) { throw 'Receipt package hash mismatch' }
    }
    $receipt | ConvertTo-Json
} finally {
    if ($started -and @(Get-Sessions) -contains $session) {
        & wsb.exe stop --id $session
        if ($LASTEXITCODE -or @(Get-Sessions) -contains $session) { throw 'Sandbox cleanup failed' }
    }
}
