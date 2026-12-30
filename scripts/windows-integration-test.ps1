# windows-integration-test.ps1: installs a fresh build on a real Windows PC
# and checks that clickable "waiting for you" notifications are wired up,
# then uninstalls it again.
#
# WHAT IT DOES
#   1. Runs install.ps1 with FLOCKBAR_LOCAL_DIR, so it installs the build in
#      the folder you give instead of downloading a release.
#   2. Checks the registry entries install.ps1 adds for notifications:
#      Flockbar's notification identity (HKCU\...\AppUserModelId\
#      DCodeAus.Flockbar, display name "Flockbar") and the flockbar: link
#      type, whose command must start the installed flockbar-menu.exe.
#   3. Checks the Start menu shortcut exists and carries the same identity
#      (read back with the C# code from install.ps1 itself).
#   4. Shows a notification under that identity, and checks Windows
#      accepts it without an error.
#   5. Starts the tray app with a session link the way a click would:
#      a link to a session that doesn't exist must exit with code 1, and a
#      malformed link with code 2 (see src/bin/menu/main.rs).
#   6. Opens flockbar:session/999999 like any link, and checks Windows
#      started the installed tray app for it (seen in Windows' own log of
#      started programs, which this turns on).
#   7. Runs `flockbar uninstall --yes` and checks the programs, folder,
#      shortcut and all the registry entries are gone.
#   What it can't check: a person clicking a real notification on screen.
#   That last step still needs trying by hand.
#
# WHAT YOU NEED FIRST
#   Windows 10 or 11, a release build with the tray app
#   (`cargo build --release --features menubar`), and an admin PowerShell
#   (step 6 changes the audit settings and reads the Security log). Run it
#   on a test machine or CI runner: it installs and uninstalls Flockbar for
#   your user, replacing any copy in the usual place.
#
# HOW TO RUN IT
#   In Windows PowerShell (not pwsh: notifications need Windows PowerShell's
#   access to Windows' own notification classes):
#     powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows-integration-test.ps1 target\release
#
# WHAT IT ASKS / PRODUCES
#   Asks nothing. Prints a PASS or FAIL line for each check and exits with
#   1 if any failed. CI runs it from .github/workflows/windows-integration.yml.
#
# WHAT NEXT
#   If a check fails, its line says what was found. Run install.ps1 the same
#   way by hand and look at the registry key or shortcut it names.

param([Parameter(Mandatory = $true)][string]$BuildDir)

$ErrorActionPreference = 'Stop'
$BuildDir = (Resolve-Path -LiteralPath $BuildDir).Path
$Root = Split-Path -Parent $PSScriptRoot
$script:Failures = 0

# One result line per check; failures are counted for the exit code.
function Test-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) {
        Write-Output "PASS  $Name"
    } else {
        Write-Output "FAIL  $Name $(if ($Detail) { "($Detail)" })"
        $script:Failures++
    }
}

# Where install.ps1 puts things by default.
$Dir = Join-Path $env:LOCALAPPDATA 'Programs\flockbar'
$Tray = Join-Path $Dir 'flockbar-menu.exe'
$Cli = Join-Path $Dir 'flockbar.exe'
$Lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Flockbar.lnk'
$AppIdKey = 'HKCU:\Software\Classes\AppUserModelId\DCodeAus.Flockbar'
$Scheme = 'HKCU:\Software\Classes\flockbar'
$OpenKey = "$Scheme\shell\open\command"
$UninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\flockbar'

# ---- 1. Install the local build ------------------------------------------
$env:FLOCKBAR_LOCAL_DIR = $BuildDir
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root 'install.ps1')
Test-Check 'install.ps1 finished' ($LASTEXITCODE -eq 0) -Detail "exit code $LASTEXITCODE"
Test-Check 'programs installed' ((Test-Path -LiteralPath $Cli) -and (Test-Path -LiteralPath $Tray))

# ---- 2. Registry entries --------------------------------------------------
$name = if (Test-Path -LiteralPath $AppIdKey) { (Get-ItemProperty -LiteralPath $AppIdKey).DisplayName }
Test-Check 'notification identity registered' ($name -eq 'Flockbar') -Detail "DisplayName '$name'"
$isLink = (Test-Path -LiteralPath $Scheme) -and
    ($null -ne (Get-Item -LiteralPath $Scheme).GetValue('URL Protocol'))
Test-Check 'flockbar: is a link type' $isLink
$open = if (Test-Path -LiteralPath $OpenKey) { (Get-Item -LiteralPath $OpenKey).GetValue('') }
$want = "`"$Tray`" --open-session `"%1`""
Test-Check 'link command starts the installed tray app' ($open -eq $want) -Detail "found '$open', want '$want'"

# ---- 3. Start menu shortcut and its identity ------------------------------
Test-Check 'Start menu shortcut exists' (Test-Path -LiteralPath $Lnk)
# The same C# install.ps1 uses, taken from install.ps1 itself so the two
# can't drift apart.
$ast = [System.Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $Root 'install.ps1'), [ref]$null, [ref]$null)
$assign = $ast.Find({
        param($n)
        $n -is [System.Management.Automation.Language.AssignmentStatementAst] -and
        $n.Left.VariablePath.UserPath -eq 'ShortcutCode'
    }, $true)
$appId = $null
try {
    Add-Type -TypeDefinition $assign.Right.Expression.Value -Language CSharp
    $appId = [FlockbarShortcut]::GetAppId($Lnk)
} catch {
    $appId = "error: $($_.Exception.Message)"
}
Test-Check 'shortcut carries the identity' ($appId -eq 'DCodeAus.Flockbar') -Detail "found '$appId'"

# ---- 4. A notification under that identity --------------------------------
$toastError = ''
try {
    [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
    $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent(
        [Windows.UI.Notifications.ToastTemplateType]::ToastText02)
    $lines = $xml.GetElementsByTagName('text')
    $lines.Item(0).AppendChild($xml.CreateTextNode('Flockbar test')) | Out-Null
    $lines.Item(1).AppendChild($xml.CreateTextNode('Automated Windows test')) | Out-Null
    $xml.DocumentElement.SetAttribute('launch', 'flockbar:session/999999')
    $xml.DocumentElement.SetAttribute('activationType', 'protocol')
    $toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('DCodeAus.Flockbar').Show($toast)
} catch {
    $toastError = $_.Exception.Message
}
Test-Check 'notification shown under DCodeAus.Flockbar' (-not $toastError) -Detail $toastError

# ---- 5. The tray app's answer to session links ----------------------------
function Get-OpenSessionCode([string]$Link) {
    $p = Start-Process -FilePath $Tray -ArgumentList '--open-session', $Link -Wait -PassThru
    $p.ExitCode
}
$code = Get-OpenSessionCode 'flockbar:session/999999'
Test-Check 'link to a missing session: exit code 1' ($code -eq 1) -Detail "exit code $code"
$code = Get-OpenSessionCode 'flockbar:session/abc'
Test-Check 'malformed link refused: exit code 2' ($code -eq 2) -Detail "exit code $code"

# ---- 6. Opening the link the way a click does -----------------------------
# Windows' log of started programs (Security event 4688) shows whether the
# link really started the tray app, however briefly it ran. Turn it on,
# with command lines, for this check.
& auditpol /set /subcategory:'{0CCE922B-69AE-11D9-BED3-505054503030}' /success:enable | Out-Null
$auditKey = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Policies\System\Audit'
New-Item -Path $auditKey -Force | Out-Null
Set-ItemProperty -Path $auditKey -Name ProcessCreationIncludeCmdLine_Enabled -Value 1 -Type DWord
$since = (Get-Date).AddSeconds(-1)
Start-Process 'flockbar:session/999999'
$seen = $null
for ($i = 0; $i -lt 30 -and -not $seen; $i++) {
    Start-Sleep -Seconds 1
    $events = Get-WinEvent -FilterHashtable @{ LogName = 'Security'; Id = 4688; StartTime = $since } -ErrorAction SilentlyContinue
    foreach ($e in $events) {
        $data = @{}
        foreach ($d in ([xml]$e.ToXml()).Event.EventData.Data) { $data[$d.Name] = $d.'#text' }
        if ($data['NewProcessName'] -eq $Tray -and "$($data['CommandLine'])" -like '*--open-session*flockbar:session/999999*') {
            $seen = $data['CommandLine']
        }
    }
}
Test-Check 'opening the link started the tray app' ([bool]$seen) -Detail 'no matching start in the Security log'

# ---- 7. Uninstall ---------------------------------------------------------
& $Cli uninstall --yes
Test-Check 'uninstall started' ($LASTEXITCODE -eq 0) -Detail "exit code $LASTEXITCODE"
# The removal finishes in a helper after flockbar exits; give it time.
for ($i = 0; $i -lt 60 -and (Test-Path -LiteralPath $UninstallKey); $i++) { Start-Sleep -Seconds 1 }
Test-Check 'programs and folder removed' (-not (Test-Path -LiteralPath $Dir))
Test-Check 'Start menu shortcut removed' (-not (Test-Path -LiteralPath $Lnk))
Test-Check 'notification identity removed' (-not (Test-Path -LiteralPath $AppIdKey))
Test-Check 'link type removed' (-not (Test-Path -LiteralPath $Scheme))
Test-Check 'Installed apps entry removed' (-not (Test-Path -LiteralPath $UninstallKey))

if ($script:Failures) {
    Write-Output "$($script:Failures) check(s) failed"
    exit 1
}
Write-Output 'windows integration test passed'
