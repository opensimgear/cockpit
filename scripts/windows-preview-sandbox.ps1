<# Smoke-test the actual portable ZIP and NSIS installer in Windows Sandbox.
   The host only stages the three output files and controls a dedicated VM.
   No optional driver, helper or live-output setup is invoked. #>
[CmdletBinding(DefaultParameterSetName='Host')]
param(
    [Parameter(Mandatory,ParameterSetName='Host')][string]$Artifacts,
    [Parameter(Mandatory,ParameterSetName='Host')][string]$Scratch,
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
        if ((Test-Path $root) -or (Test-Path $appData)) { throw 'Unclean guest' }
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
                $database = $appData
            } else {
                $dir = $portable
                $database = "$portable\cockpit.sqlite3"
            }
            $exe = "$dir\osg-cockpit.exe"
            if ((Get-FileHash $exe).Hash -ne $q.sha256) { throw "$mode executable changed" }
            foreach ($dep in $q.optionalDependenciesBundled) {
                if ((Get-FileHash (Join-Path "$dir\dependencies" $dep.filename)).Hash -ne $dep.sha256) { throw 'Bundled dependency mismatch' }
            }
            Confirm-Launch $exe $database
            Confirm-Launch $exe $database
            if ($mode -eq 'portable' -and (Test-Path $appData)) { throw 'Portable workspace leaked into installed storage' }
            if (Test-Path "$installed\cockpit.sqlite3") { throw 'Installed workspace used portable storage' }
        }
        Invoke-Package "$installed\uninstall.exe" @('/S')
        $until = [DateTime]::UtcNow.AddSeconds(15)
        while ((Test-Path $exe) -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Milliseconds 250 }
        if ((Test-Path $exe) -or !(Test-Path "$portable\cockpit.sqlite3")) { throw 'Unexpected uninstall state' }
        $result = @{run="$GuestRun";passed=$true;packages=$hashes;exe=$q.sha256;launches=4;uninstall=$true;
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
