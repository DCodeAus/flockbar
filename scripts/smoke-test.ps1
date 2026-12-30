# smoke-test.ps1: checks flockbar end to end, on a real Windows PC.
# (The Windows twin of smoke-test.sh; keep the two doing the same checks.)
#
# WHAT IT DOES
#   Starts a harmless stand-in program called "claude.exe" (a copy of
#   Windows' own ping, which just waits), gives it a status file like Claude
#   Code would, then runs flockbar and checks that:
#     1. the stand-in shows up, with the name from its status file
#     2. a leftover status file for a process that no longer exists is
#        ignored
#     3. the plain table and --help work
#     4. a second AI tool (a stand-in named "codex.exe") is found too, and
#        `--agent` picks out just that tool
#     5. `doctor` reports the stand-in and the leftover file, prints no
#        colour codes when captured, and `doctor --redact` hides the
#        session's name and folder
#     6. `uninstall` refuses without confirmation, then removes a copy of
#        the program, a tray app beside it, and the now-empty folder when
#        told --yes, without touching another install's Start menu shortcut
#   CI runs this on Windows for every pull request.
#
# WHAT YOU NEED FIRST
#   A built copy of flockbar (`cargo build --release`).
#
# HOW TO RUN IT
#   pwsh -File scripts/smoke-test.ps1 target\release\flockbar.exe
#
# WHAT IT ASKS / PRODUCES
#   Asks nothing. Prints "smoke test passed" or says what went wrong.
#   It uses a throwaway folder, so your real Claude sessions aren't touched.
#
# WHAT NEXT
#   If it fails, the message says which check broke; run the tool by hand
#   with $env:CLAUDE_CONFIG_DIR pointed at a test folder to look closer.

param([Parameter(Mandatory = $true)][string]$Bin)

$ErrorActionPreference = 'Stop'
$Bin = (Resolve-Path $Bin).Path

function Fail([string]$Message) {
    throw "smoke test FAILED: $Message"
}

# A throwaway folder for the stand-in program and its fake config, removed
# again when the script ends (even if a check fails).
$Work = Join-Path ([IO.Path]::GetTempPath()) ("cs-smoke-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path (Join-Path $Work 'config\sessions') -Force | Out-Null
$Fake = $null
$Codex = $null
$OldConfig = $env:CLAUDE_CONFIG_DIR
$OldLocal = $env:LOCALAPPDATA

try {
    # 1. Make the stand-in. The tool recognises Claude by the program's name,
    #    so any real program renamed to claude.exe will do; ping simply waits.
    $FakeExe = Join-Path $Work 'claude.exe'
    Copy-Item (Join-Path $env:SystemRoot 'System32\PING.EXE') $FakeExe

    # 2. Start it in the background and note its process id.
    $Fake = Start-Process -FilePath $FakeExe -ArgumentList '-n', '30', '127.0.0.1' -WindowStyle Hidden -PassThru
    # The same stand-in under another tool's name.
    $CodexExe = Join-Path $Work 'codex.exe'
    Copy-Item $FakeExe $CodexExe
    $Codex = Start-Process -FilePath $CodexExe -ArgumentList '-n', '30', '127.0.0.1' -WindowStyle Hidden -PassThru
    Start-Sleep -Seconds 1

    # 3. Write status files the way Claude Code does: one for our stand-in
    #    (with the right start time), and one for a process id that isn't
    #    running. WriteAllText writes plain UTF-8, as Claude Code does.
    $NowMs = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    [IO.File]::WriteAllText((Join-Path $Work "config\sessions\$($Fake.Id).json"),
        "{`"pid`":$($Fake.Id),`"name`":`"smoke test`",`"cwd`":`"/smoke-secret-folder`",`"status`":`"idle`",`"startedAt`":$NowMs,`"version`":`"0.0.0`"}")
    [IO.File]::WriteAllText((Join-Path $Work 'config\sessions\999999.json'),
        '{"pid":999999,"name":"stale file","status":"busy","startedAt":1}')

    # 4. Run the tool against the fake config and check what it reports.
    $env:CLAUDE_CONFIG_DIR = Join-Path $Work 'config'
    $Json = (& $Bin --json) -join "`n"
    if ($LASTEXITCODE -ne 0) { Fail "--json exited with $LASTEXITCODE" }
    $Sessions = @($Json | ConvertFrom-Json)

    $Mine = $Sessions | Where-Object { $_.pid -eq $Fake.Id }
    if (-not $Mine) { Fail "stand-in process (pid $($Fake.Id)) not listed" }
    if ($Mine.name -ne 'smoke test') { Fail 'status file name not read' }
    if ($Sessions | Where-Object { $_.name -eq 'stale file' }) { Fail 'leftover status file was not ignored' }

    # The table and help should also work. Captured output must carry no
    # colour codes.
    $Table = (& $Bin) -join "`n"
    if ($Table -notmatch 'smoke test') { Fail 'table missing the stand-in' }
    if ($Table.Contains([char]27)) { Fail 'colour codes in captured output' }
    & $Bin --help | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail '--help failed' }

    # Another AI tool: listed as Codex CLI, and --agent filters to it alone.
    if (-not ($Sessions | Where-Object { $_.pid -eq $Codex.Id -and $_.agent -eq 'codex' })) { Fail 'codex stand-in not listed' }
    $Only = @(((& $Bin --json --agent codex) -join "`n") | ConvertFrom-Json)
    if (-not ($Only | Where-Object { $_.agent -eq 'codex' })) { Fail '--agent codex found nothing' }
    if ($Only | Where-Object { $_.agent -eq 'claude' }) { Fail '--agent codex still listed Claude' }

    # 5. The doctor report: it should see the stand-in and explain the
    #    leftover file, print plain text when captured, and with --redact
    #    leave out the session's name and folder.
    $Doc = (& $Bin doctor) -join "`n"
    if ($LASTEXITCODE -ne 0) { Fail "doctor exited with $LASTEXITCODE" }
    if (-not $Doc.Contains('"smoke test"')) { Fail 'doctor missing the stand-in' }
    if (-not $Doc.Contains('smoke-secret-folder')) { Fail "doctor missing the stand-in's folder" }
    if (-not $Doc.Contains('sessions that have ended')) { Fail "doctor didn't explain the leftover file" }
    if ($Doc.Contains([char]27)) { Fail 'colour codes in captured doctor output' }
    $Red = (& $Bin doctor --redact) -join "`n"
    if ($LASTEXITCODE -ne 0) { Fail "doctor --redact exited with $LASTEXITCODE" }
    if ($Red.Contains('smoke test')) { Fail 'doctor --redact showed the session name' }
    if ($Red.Contains('smoke-secret-folder')) { Fail 'doctor --redact showed the session folder' }
    if (-not $Red.Contains('[session 1]')) { Fail 'doctor --redact has no placeholder' }

    # 6. Uninstall, on a throwaway copy so the real build is left alone.
    #    On Windows the removal finishes a moment after the program exits
    #    (and the very first PowerShell run on a fresh machine can spend a
    #    while preparing modules), so wait up to 60 seconds.
    #    The data folder points into the throwaway folder too, so it can
    #    never touch your real timeline (see src/timeline.rs).
    $env:LOCALAPPDATA = (New-Item -ItemType Directory -Path (Join-Path $Work 'localappdata')).FullName
    $CopyDir = Join-Path $Work 'bin'
    New-Item -ItemType Directory -Path $CopyDir | Out-Null
    $Copy = Join-Path $CopyDir 'flockbar.exe'
    Copy-Item $Bin $Copy
    # A stand-in tray app beside it: uninstall must remove that too, or the
    # folder isn't empty and stays behind.
    Set-Content -LiteralPath (Join-Path $CopyDir 'flockbar-menu.exe') -Value 'stand-in'
    # The real install's Start menu shortcut, if this PC has one, must be
    # left alone (it points elsewhere).
    $Lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Flockbar.lnk'
    $HadLnk = Test-Path -LiteralPath $Lnk
    $null | & $Copy uninstall 2>&1 | Out-Null
    if ($LASTEXITCODE -eq 0) { Fail 'uninstall ran without confirmation' }
    if (-not (Test-Path $Copy)) { Fail 'uninstall removed the file without confirmation' }
    & $Copy uninstall --yes | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail 'uninstall --yes failed' }
    $Deadline = (Get-Date).AddSeconds(60)
    while ((Test-Path $CopyDir) -and (Get-Date) -lt $Deadline) { Start-Sleep -Milliseconds 250 }
    if (Test-Path $CopyDir) {
        $Left = (Get-ChildItem -LiteralPath $CopyDir -Force | ForEach-Object Name) -join ', '
        Fail "uninstall --yes left the program folder behind (still in it: $Left)"
    }
    if ($HadLnk -and -not (Test-Path -LiteralPath $Lnk)) { Fail "uninstall removed another install's Start menu shortcut" }

    Write-Output 'smoke test passed'
} finally {
    $env:CLAUDE_CONFIG_DIR = $OldConfig
    $env:LOCALAPPDATA = $OldLocal
    foreach ($P in @($Fake, $Codex)) {
        if ($P -and -not $P.HasExited) { Stop-Process -Id $P.Id -Force -ErrorAction SilentlyContinue }
    }
    Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}
