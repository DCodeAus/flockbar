# install.ps1: downloads and installs flockbar on Windows.
#
# WHAT IT DOES
#   Works out which kind of Windows PC you have (normal 64-bit Intel/AMD, or
#   ARM such as a Surface Pro X / Snapdragon laptop), downloads the matching
#   ready-made flockbar program from this project's GitHub Releases
#   page, checks the download isn't corrupted, and installs it for your user
#   account only.
#
# WHAT YOU NEED FIRST
#   Windows 10 or 11 and an internet connection. You do NOT need Rust or
#   admin rights.
#
# HOW TO RUN IT
#   In PowerShell:
#     irm https://raw.githubusercontent.com/DCodeAus/flockbar/main/install.ps1 | iex
#   (You can read this file first; it's short and only does what's below.)
#
#   Options, set before running:
#     $env:FLOCKBAR_DIR = 'D:\Tools'      install somewhere else
#     $env:FLOCKBAR_VERSION = 'v0.1.0'    a specific version, not the latest
#     $env:FLOCKBAR_LOCAL_DIR = 'target\release'
#         install the flockbar.exe (and flockbar-menu.exe, if it's there)
#         already in that folder instead of downloading: for testing a build
#         you made yourself (the automated Windows test uses this). No checksum is
#         checked, as there's nothing published to check against.
#
# WHAT IT ASKS
#   Nothing.
#
# WHAT IT PRODUCES
#   Two programs in %LOCALAPPDATA%\Programs\flockbar (or your chosen
#   folder):
#     flockbar.exe       the command-line tool
#     flockbar-menu.exe  the system tray app (icon by the clock)
#   The folder is added to your user PATH so the command works in new
#   terminals, a "Flockbar" shortcut is added to the Start menu (carrying
#   Flockbar's notification identity, see below), the tray
#   app is started, and Flockbar is listed under Settings > Apps > Installed
#   apps. So that clicking a "waiting for you" notification jumps to that
#   session, it also registers, for your user only, Flockbar's notification
#   identity and a "flockbar:" link type that starts the tray app.
#
# WHAT NEXT
#   Look for the Flockbar icon by the clock (it may be in the ^ overflow
#   area; drag it out to keep it visible). For the command, open a NEW
#   terminal window and type: flockbar
#   To uninstall: run `flockbar uninstall`, or click Uninstall next to it in
#   Settings > Apps > Installed apps. Either removes both programs, the
#   shortcut, the folder, its PATH entry, its startup entry, the
#   notification entries and its Installed apps entry.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # the progress bar makes downloads very slow

$Repo = 'DCodeAus/flockbar'
$Dir = if ($env:FLOCKBAR_DIR) { $env:FLOCKBAR_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\flockbar' }
$Version = if ($env:FLOCKBAR_VERSION) { $env:FLOCKBAR_VERSION } else { 'latest' }
$LocalDir = $env:FLOCKBAR_LOCAL_DIR

# Older Windows PowerShell (5.1) may not use modern encryption by default,
# and GitHub refuses old versions. Turn TLS 1.2 on for this window.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

# 1. Pick the right download for this PC. Each kind of processor needs its
#    own build of the program. (We ask Windows itself, because a PowerShell
#    running in emulation on an ARM PC would otherwise claim to be Intel.)
$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
switch ($arch) {
    'X64'   { $Target = 'x86_64-pc-windows-msvc' }
    'Arm64' { $Target = 'aarch64-pc-windows-msvc' }
    default {
        throw "No ready-made build for $arch Windows. If you have Rust, install from source instead: cargo install --git https://github.com/$Repo"
    }
}

if ($Version -eq 'latest') {
    $Base = "https://github.com/$Repo/releases/latest/download"
} else {
    $Base = "https://github.com/$Repo/releases/download/$Version"
}
$File = "flockbar-$Target.zip"

# 2. Download into a temporary folder that is cleaned up afterwards.
#    ($Src is the folder the programs are copied from: the unpacked
#    download, or your own build folder with FLOCKBAR_LOCAL_DIR.)
$Tmp = Join-Path ([IO.Path]::GetTempPath()) ("flockbar-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $Tmp | Out-Null
try {
    if ($LocalDir) {
        $Src = (Resolve-Path -LiteralPath $LocalDir).Path
        if (-not (Test-Path -LiteralPath (Join-Path $Src 'flockbar.exe'))) {
            throw "No flockbar.exe in $Src (FLOCKBAR_LOCAL_DIR)"
        }
        Write-Host "Installing your own build from $Src (no download)..."
    } else {
        Write-Host "Downloading flockbar ($Version, $Target)..."
        Invoke-WebRequest -UseBasicParsing -Uri "$Base/$File" -OutFile (Join-Path $Tmp $File)
        Invoke-WebRequest -UseBasicParsing -Uri "$Base/$File.sha256" -OutFile (Join-Path $Tmp "$File.sha256")

        # 3. Check the download matches its published checksum (a fingerprint
        #    of the file), so a broken or tampered download is never installed.
        $Expected = ((Get-Content (Join-Path $Tmp "$File.sha256") -Raw).Trim() -split '\s+')[0].ToLower()
        $Actual = (Get-FileHash -Algorithm SHA256 (Join-Path $Tmp $File)).Hash.ToLower()
        if ($Expected -ne $Actual) {
            throw "Checksum mismatch, not installing (expected $Expected, got $Actual)"
        }
        Expand-Archive -Path (Join-Path $Tmp $File) -DestinationPath $Tmp -Force
        $Src = $Tmp
    }

    # 4. Copy the program into place.
    New-Item -ItemType Directory -Path $Dir -Force | Out-Null
    $Exe = Join-Path $Dir 'flockbar.exe'
    $TrayExe = Join-Path $Dir 'flockbar-menu.exe'
    # Older releases had no tray app; install it only if this one has it.
    $HasTray = Test-Path (Join-Path $Src 'flockbar-menu.exe')
    # If this folder's tray app is running, close it (and wait until it has
    # really exited) so its file can be replaced. Copies elsewhere are left.
    Get-Process -Name 'flockbar-menu' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -eq $TrayExe } |
        ForEach-Object { $_.Kill(); $_.WaitForExit(10000) | Out-Null }
    # The command-line tool can't be closed for you the same way (it may be
    # running in --watch mode in another window), and Windows can't replace
    # a running program's file. (install.sh swaps the file in place instead;
    # macOS and Linux allow that.) So if it's in use, say what to do rather
    # than stop with Windows' own error.
    try {
        Copy-Item (Join-Path $Src 'flockbar.exe') $Exe -Force
    } catch {
        throw "Couldn't replace $Exe; flockbar may be running in another window. Close it (Ctrl+C) and run this installer again. ($($_.Exception.Message))"
    }
    # Clear the "downloaded from the internet" flag so Windows doesn't block it.
    Unblock-File $Exe
    if ($HasTray) {
        Copy-Item (Join-Path $Src 'flockbar-menu.exe') $TrayExe -Force
        Unblock-File $TrayExe
    }
    Write-Host "Installed: $Exe$(if ($HasTray) { " and $TrayExe" })"
} finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}

# 5. List it under Settings > Apps > Installed apps, so it can be removed
#    with the Uninstall button like any other app. This is your own user's
#    list (HKCU), so it needs no admin rights. The button runs the
#    program's own `uninstall` command.
$Key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\flockbar'
$InstalledVersion = ((& $Exe --version) -split ' ')[-1]
New-Item -Path $Key -Force | Out-Null
$Entry = @{
    DisplayName          = 'flockbar'
    DisplayVersion       = $InstalledVersion
    Publisher            = 'DCodeAus'
    InstallLocation      = $Dir
    DisplayIcon          = $Exe
    URLInfoAbout         = "https://github.com/$Repo"
    UninstallString      = "`"$Exe`" uninstall --yes"
    QuietUninstallString = "`"$Exe`" uninstall --yes"
}
foreach ($Name in $Entry.Keys) { Set-ItemProperty -Path $Key -Name $Name -Value $Entry[$Name] }
# No "Modify" or "Repair" buttons: there's nothing to modify.
Set-ItemProperty -Path $Key -Name NoModify -Value 1 -Type DWord
Set-ItemProperty -Path $Key -Name NoRepair -Value 1 -Type DWord

# The C# used in step 6 to give the Start menu shortcut Flockbar's
# notification identity, its AppUserModelID (the property
# System.AppUserModel.ID). Windows' shortcut object (ShellLink, the same one
# behind IShellLinkW) opens the .lnk file through IPersistFile, and its
# IPropertyStore sets or reads the property. The shortcut path and the ID
# are passed in as arguments, never pasted into this text. The automated
# Windows test reads the property back with this same code.
$ShortcutCode = @'
using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;

public static class FlockbarShortcut
{
    // Windows' shortcut object.
    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    private class ShellLink { }

    // Names one property: System.AppUserModel.ID is
    // {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, number 5.
    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    private struct PropertyKey
    {
        public Guid Format;
        public uint Id;
    }

    // A property's value. Only the text kind (VT_LPWSTR) is used here; the
    // extra field makes it the full size Windows expects on 64-bit.
    [StructLayout(LayoutKind.Explicit)]
    private struct PropVariant
    {
        [FieldOffset(0)] public ushort Type;
        [FieldOffset(8)] public IntPtr Text;
        [FieldOffset(16)] public IntPtr Unused;
    }

    // Windows' IPropertyStore, its methods in the order Windows defines them.
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IPropertyStore
    {
        void GetCount(out uint count);
        void GetAt(uint index, out PropertyKey key);
        void GetValue(ref PropertyKey key, out PropVariant value);
        void SetValue(ref PropertyKey key, ref PropVariant value);
        void Commit();
    }

    [DllImport("ole32.dll")]
    private static extern int PropVariantClear(ref PropVariant value);

    private const ushort VT_LPWSTR = 31;
    private const int STGM_READ = 0;
    private const int STGM_READWRITE = 2;

    private static PropertyKey AppIdKey()
    {
        PropertyKey key;
        key.Format = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3");
        key.Id = 5;
        return key;
    }

    // Set the shortcut's AppUserModelID and save the shortcut.
    public static void SetAppId(string shortcut, string appId)
    {
        object link = new ShellLink();
        try
        {
            IPersistFile file = (IPersistFile)link;
            file.Load(shortcut, STGM_READWRITE);
            IPropertyStore store = (IPropertyStore)link;
            PropertyKey key = AppIdKey();
            PropVariant value = new PropVariant();
            value.Type = VT_LPWSTR;
            value.Text = Marshal.StringToCoTaskMemUni(appId);
            try
            {
                store.SetValue(ref key, ref value);
                store.Commit();
            }
            finally
            {
                PropVariantClear(ref value);
            }
            file.Save(shortcut, true);
        }
        finally
        {
            Marshal.ReleaseComObject(link);
        }
    }

    // The shortcut's AppUserModelID, or null if it has none.
    public static string GetAppId(string shortcut)
    {
        object link = new ShellLink();
        try
        {
            ((IPersistFile)link).Load(shortcut, STGM_READ);
            IPropertyStore store = (IPropertyStore)link;
            PropertyKey key = AppIdKey();
            PropVariant value;
            store.GetValue(ref key, out value);
            try
            {
                return value.Type == VT_LPWSTR ? Marshal.PtrToStringUni(value.Text) : null;
            }
            finally
            {
                PropVariantClear(ref value);
            }
        }
        finally
        {
            Marshal.ReleaseComObject(link);
        }
    }
}
'@

# 6. A "Flockbar" shortcut in the Start menu (your own Start menu, no admin
#    rights needed), so the tray app can be found and started like any app.
if ($HasTray) {
    $StartMenu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Flockbar.lnk'
    $Shell = New-Object -ComObject WScript.Shell
    $Shortcut = $Shell.CreateShortcut($StartMenu)
    $Shortcut.TargetPath = $TrayExe
    $Shortcut.WorkingDirectory = $Dir
    $Shortcut.Description = 'Flockbar: your AI coding sessions, in the system tray'
    $Shortcut.Save()
    # Give the shortcut Flockbar's notification identity (AppUserModelID).
    # This is Windows' documented way for an ordinary (not Store) app to own
    # its notifications. WScript.Shell can't set it, so a few lines of C#
    # do (see $ShortcutCode just above step 6). The ID goes in as
    # an argument, never into the code text.
    # (Only compiled once per PowerShell window, in case this is run again.)
    if (-not ('FlockbarShortcut' -as [type])) {
        Add-Type -TypeDefinition $ShortcutCode -Language CSharp
    }
    [FlockbarShortcut]::SetAppId($StartMenu, 'DCodeAus.Flockbar')
    Write-Host "Added Flockbar to the Start menu."

    # 6b. Make "waiting for you" notifications clickable. Two entries in
    #     your own part of the registry (HKCU, no admin rights needed):
    #     - Flockbar's notification identity (its AppUserModelID), so
    #       notifications show as "Flockbar" rather than "Windows PowerShell";
    #     - a "flockbar:" link type. Each notification carries a link like
    #       flockbar:session/1234; clicking it starts the tray app with that
    #       link, which brings session 1234's window to the front and exits.
    #       That is all such a link can do (see SECURITY.md).
    #     (The Start menu shortcut above carries the same identity; the
    #     registry entry is the newer way, the shortcut the older one, and
    #     having both covers every Windows 10 and 11 version.)
    #     Without these, notifications still appear, just not clickable.
    $AppIdKey = 'HKCU:\Software\Classes\AppUserModelId\DCodeAus.Flockbar'
    New-Item -Path $AppIdKey -Force | Out-Null
    Set-ItemProperty -Path $AppIdKey -Name DisplayName -Value 'Flockbar'
    $Scheme = 'HKCU:\Software\Classes\flockbar'
    New-Item -Path "$Scheme\shell\open\command" -Force | Out-Null
    Set-Item -Path $Scheme -Value 'URL:Flockbar session link'
    Set-ItemProperty -Path $Scheme -Name 'URL Protocol' -Value ''
    Set-Item -Path "$Scheme\shell\open\command" -Value "`"$TrayExe`" --open-session `"%1`""
}

# 7. Make sure terminals can find it: add the folder to your user PATH (the
#    list of places Windows looks for commands) if it isn't there already.
$UserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$Parts = @($UserPath -split ';' | Where-Object { $_ })
if ($Parts -notcontains $Dir) {
    [Environment]::SetEnvironmentVariable('Path', (($Parts + $Dir) -join ';'), 'User')
    $env:Path = "$env:Path;$Dir"
    Write-Host "Added $Dir to your PATH."
    Write-Host "Done. Open a NEW terminal window and run: flockbar"
} else {
    Write-Host "Done. Run: flockbar"
}

# 8. Start the tray app now. (Tick "Open at login" in its menu to have it
#    start by itself after a restart.)
if ($HasTray) {
    Start-Process -FilePath $TrayExe
    Write-Host "Flockbar is running: look for its icon by the clock."
}
