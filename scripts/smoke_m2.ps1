param(
    [string]$Exe = "target\release\nib-app.exe",
    [ValidateSet("light", "dark")]
    [string]$Theme = "light",
    [switch]$KeepWork
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Missing $exePath. Build nib-app in release mode first."
}

Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class NibM2Input {
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint map);
    [DllImport("user32.dll")] public static extern short VkKeyScanW(char ch);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr hwnd, bool altTab);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint attach, uint attachTo, bool attachFlag);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lparam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hwnd, StringBuilder text, int count);
    [DllImport("kernel32.dll")] public static extern IntPtr GlobalAlloc(uint flags, UIntPtr bytes);
    [DllImport("kernel32.dll")] public static extern IntPtr GlobalLock(IntPtr memory);
    [DllImport("kernel32.dll")] public static extern bool GlobalUnlock(IntPtr memory);
    public delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lparam);
    public struct RECT { public int left, top, right, bottom; }

    public static IntPtr FindDialog(uint processId) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr hwnd, IntPtr lparam) {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner != processId) return true;
            var name = new StringBuilder(64);
            GetClassNameW(hwnd, name, name.Capacity);
            if (name.ToString() == "#32770") {
                found = hwnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static IntPtr MakeDropFiles(string path) {
        byte[] text = Encoding.Unicode.GetBytes(path + "\0\0");
        int size = 20 + text.Length;
        IntPtr memory = GlobalAlloc(0x0042, (UIntPtr)size);
        if (memory == IntPtr.Zero) throw new InvalidOperationException("GlobalAlloc failed");
        IntPtr pointer = GlobalLock(memory);
        for (int i = 0; i < 20; i++) Marshal.WriteByte(pointer, i, 0);
        Marshal.WriteInt32(pointer, 0, 20);
        Marshal.WriteInt32(pointer, 16, 1);
        Marshal.Copy(text, 0, pointer + 20, text.Length);
        GlobalUnlock(memory);
        return memory;
    }
}
'@

[NibM2Input]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

function Send-Vk {
    param([int]$Vk, [int]$HoldMs = 25, [int]$GapMs = 35)
    $scan = [NibM2Input]::MapVirtualKeyW($Vk, 0)
    [NibM2Input]::keybd_event($Vk, $scan, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [NibM2Input]::keybd_event($Vk, $scan, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $GapMs
}

function Send-Combo {
    param([int[]]$Modifiers, [int]$Vk, [int]$GapMs = 120)
    $null = Focus-Nib
    foreach ($modifier in $Modifiers) {
        [NibM2Input]::keybd_event($modifier, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 15
    }
    Send-Vk -Vk $Vk -GapMs 30
    for ($index = $Modifiers.Count - 1; $index -ge 0; $index--) {
        [NibM2Input]::keybd_event($Modifiers[$index], 0, 2, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 15
    }
    Start-Sleep -Milliseconds $GapMs
}

function Send-Text {
    param([string]$Text)
    foreach ($character in $Text.ToCharArray()) {
        [NibM2Input]::PostMessageW($script:TargetHwnd, 0x0102, [IntPtr][int]$character, [IntPtr]::Zero) | Out-Null
        Start-Sleep -Milliseconds 18
    }
}

function Send-Char {
    param([IntPtr]$Hwnd, [char]$Character)
    [NibM2Input]::PostMessageW($Hwnd, 0x0102, [IntPtr][int]$Character, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 40
}

function Send-Mouse {
    param([IntPtr]$Hwnd, [uint32]$Message, [int]$X, [int]$Y)
    $packed = ($X -band 0xFFFF) -bor (($Y -band 0xFFFF) -shl 16)
    [NibM2Input]::PostMessageW($Hwnd, $Message, [IntPtr]1, [IntPtr]$packed) | Out-Null
    Start-Sleep -Milliseconds 60
}

function Save-Snapshot {
    param([IntPtr]$Hwnd, [string]$Path)
    $null = Focus-Nib
    $source = $env:NIB_SPIKE_SNAPSHOT
    Remove-Item -LiteralPath $source -ErrorAction SilentlyContinue
    Send-Vk -Vk 0x7B -HoldMs 30 -GapMs 60
    $deadline = (Get-Date).AddSeconds(5)
    while (-not (Test-Path -LiteralPath $source) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 100
    }
    if (-not (Test-Path -LiteralPath $source)) {
        throw "snapshot was not written: $Path"
    }
    Copy-Item -LiteralPath $source -Destination $Path -Force
}

function Focus-Nib {
    if ($null -eq $script:ProcessId) {
        return $true
    }
    $shell = New-Object -ComObject WScript.Shell
    for ($attempt = 0; $attempt -lt 6; $attempt++) {
        $shell.AppActivate($script:ProcessId) | Out-Null
        [NibM2Input]::ShowWindow($script:TargetHwnd, 9) | Out-Null
        [NibM2Input]::BringWindowToTop($script:TargetHwnd) | Out-Null
        $foreground = [NibM2Input]::GetForegroundWindow()
        $ignored = 0
        $foregroundThread = [NibM2Input]::GetWindowThreadProcessId($foreground, [ref]$ignored)
        $targetThread = [NibM2Input]::GetWindowThreadProcessId($script:TargetHwnd, [ref]$ignored)
        if ($foregroundThread -ne $targetThread) {
            [NibM2Input]::AttachThreadInput($foregroundThread, $targetThread, $true) | Out-Null
        }
        [NibM2Input]::SetForegroundWindow($script:TargetHwnd) | Out-Null
        [NibM2Input]::SwitchToThisWindow($script:TargetHwnd, $true)
        if ($foregroundThread -ne $targetThread) {
            [NibM2Input]::AttachThreadInput($foregroundThread, $targetThread, $false) | Out-Null
        }
        Start-Sleep -Milliseconds 120
        if ([NibM2Input]::GetForegroundWindow() -eq $script:TargetHwnd) {
            return $true
        }
    }
    return $false
}

function Click-Tab {
    param([IntPtr]$Hwnd, [int]$Index, [int]$Count = 4)
    $null = Focus-Nib
    $editorX = 44.0 + 248.0
    $available = 1280.0 - $editorX - 44.0
    $tabWidth = [Math]::Max(96.0, [Math]::Min(160.0, ($available - 4.0) / $Count - 4.0))
    $x = [int][Math]::Round(($editorX + 4.0 + $Index * ($tabWidth + 4.0) + 28.0) * $script:Scale)
    $y = [int][Math]::Round((36.0 + 4.0 + 14.0) * $script:Scale)
    Send-Mouse $Hwnd 0x0201 $x $y
    Send-Mouse $Hwnd 0x0202 $x $y
}

function Wait-Window {
    param($Process, [int]$Seconds = 10)
    $deadline = (Get-Date).AddSeconds($Seconds)
    do {
        Start-Sleep -Milliseconds 150
        $Process.Refresh()
    } while ($Process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
    if ($Process.MainWindowHandle -eq 0) {
        throw "window did not appear"
    }
    $script:TargetHwnd = $Process.MainWindowHandle
    $script:ProcessId = $Process.Id
    if (-not (Focus-Nib)) {
        throw "foreground window is not Nib"
    }
    Start-Sleep -Milliseconds 700
    return $Process.MainWindowHandle
}

function Stop-Nib {
    param($Process)
    if (-not $Process.HasExited) {
        [NibM2Input]::PostMessageW($Process.MainWindowHandle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        if (-not $Process.WaitForExit(5000)) {
            $Process.Kill()
            $Process.WaitForExit()
        }
    }
}

$work = Join-Path $root "target\m2-smoke"
if (Test-Path -LiteralPath $work) {
    Remove-Item -LiteralPath $work -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $work | Out-Null
$appData = Join-Path $work "appdata"
New-Item -ItemType Directory -Force -Path $appData | Out-Null

$alpha = Join-Path $work "alpha.txt"
$tabs = Join-Path $work "tabs.txt"
$column = Join-Path $work "column.txt"
$regex = Join-Path $work "regex.txt"
$dropped = Join-Path $work "dropped.txt"
$external = Join-Path $work "external.txt"
Set-Content -LiteralPath $alpha -Value "alpha beta alpha`nsecond alpha here`nthird line`n" -NoNewline -Encoding utf8
Set-Content -LiteralPath $tabs -Value "tabs one`ntabs two`n" -NoNewline -Encoding utf8
Set-Content -LiteralPath $column -Value "abcXXX`nabcYYY`nabcZZZ`n" -NoNewline -Encoding utf8
Set-Content -LiteralPath $regex -Value "user42@example.com`nuser7@test.org`n" -NoNewline -Encoding utf8
Set-Content -LiteralPath $dropped -Value "dropped content`n" -NoNewline -Encoding utf8
Set-Content -LiteralPath $external -Value "original`n" -NoNewline -Encoding utf8

$oldAppData = $env:APPDATA
$env:APPDATA = $appData
$env:NIB_SPIKE_SNAPSHOT = Join-Path $work "window.png"
$env:NIB_SNAPSHOT_MS = "900000"
$process = $null
$results = [ordered]@{
    theme = $Theme
    started_at = (Get-Date).ToString("o")
}

try {
    $process = Start-Process -FilePath $exePath `
        -ArgumentList @($alpha, $tabs, $column, $regex, "--english", "--theme=$Theme") `
        -PassThru
    $hwnd = Wait-Window $process
    $dpi = [NibM2Input]::GetDpiForWindow($hwnd)
    $scale = $dpi / 96.0
    $clientWidth = 1280.0
    $codeX = 44.0 + 248.0 + 48.0 + 8.0
    $editorTop = 36.0 + 36.0
    $lineHeight = 22.0
    $mono = 7.8
    $results.dpi = $dpi
    $results.scale = $scale
    $script:Scale = $scale
    $clientRect = New-Object NibM2Input+RECT
    [NibM2Input]::GetClientRect($hwnd, [ref]$clientRect) | Out-Null
    $clientWidth = ($clientRect.right - $clientRect.left) / $scale

    # Replace all (literal).
    Send-Combo @(0x11) 0x48 -GapMs 250
    Send-Text "alpha"
    Send-Vk -Vk 0x09 -GapMs 200
    Send-Text "omega"
    $findLeft = $clientWidth - 480.0 - 12.0
    $replaceAllX = [int][Math]::Round(($findLeft + 389.0) * $scale)
    $replaceAllY = [int][Math]::Round(($editorTop + 12.0 + 44.0 + 20.0) * $scale)
    Save-Snapshot $hwnd (Join-Path $work "find-$Theme.png")
    Send-Mouse $hwnd 0x0201 $replaceAllX $replaceAllY
    Send-Mouse $hwnd 0x0202 $replaceAllX $replaceAllY
    Start-Sleep -Milliseconds 400
    Send-Vk -Vk 0x1B -GapMs 250
    Send-Combo @(0x11) 0x53 -GapMs 350
    $results.replace_all_text = [System.IO.File]::ReadAllText($alpha)

    # Open a clean scratch tab, capture tabs, then close it again.
    Send-Combo @(0x11) 0x54 -GapMs 300
    Save-Snapshot $hwnd (Join-Path $work "tabs-$Theme.png")
    Send-Combo @(0x11) 0x57 -GapMs 350

    # Multi-cursor insert then one undo transaction.
    Click-Tab $hwnd 0
    Send-Combo @(0x11) 0x24 -GapMs 200
    foreach ($line in @(1, 2)) {
        [NibM2Input]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 50
        $x = [int][Math]::Round(($codeX + 3 * $mono) * $scale)
        $y = [int][Math]::Round(($editorTop + $line * $lineHeight + 10) * $scale)
        Send-Mouse $hwnd 0x0201 $x $y
        Send-Mouse $hwnd 0x0202 $x $y
        [NibM2Input]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 60
    }
    Send-Char $hwnd 'X'
    Save-Snapshot $hwnd (Join-Path $work "multicursor-$Theme.png")
    Send-Combo @(0x11) 0x53 -GapMs 350
    $results.multicursor_text = [System.IO.File]::ReadAllText($alpha)
    Send-Combo @(0x11) 0x5A -GapMs 300
    Send-Combo @(0x11) 0x53 -GapMs 350
    $results.multicursor_undo_text = [System.IO.File]::ReadAllText($alpha)
    Send-Combo @(0x11) 0x59 -GapMs 300
    Send-Combo @(0x11) 0x53 -GapMs 350

    # Column selection over three lines.
    Click-Tab $hwnd 2
    Send-Combo @(0x11) 0x24 -GapMs 200
    [NibM2Input]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 50
    $x1 = [int][Math]::Round($codeX * $scale)
    $y1 = [int][Math]::Round(($editorTop + 10) * $scale)
    $x2 = [int][Math]::Round(($codeX + 3 * $mono) * $scale)
    $y2 = [int][Math]::Round(($editorTop + 2 * $lineHeight + 10) * $scale)
    Send-Mouse $hwnd 0x0201 $x1 $y1
    Send-Mouse $hwnd 0x0200 $x2 $y2
    [NibM2Input]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
    Send-Mouse $hwnd 0x0202 $x2 $y2
    Send-Char $hwnd 'Q'
    Send-Combo @(0x11) 0x53 -GapMs 350
    $results.column_text = [System.IO.File]::ReadAllText($column)
    Save-Snapshot $hwnd (Join-Path $work "column-$Theme.png")

    # Bracket matching screenshot: place the caret next to a parenthesis.
    Click-Tab $hwnd 1
    Send-Combo @(0x11) 0x24 -GapMs 200
    Send-Text "fn main() {"
    Send-Vk -Vk 0x0D -GapMs 150
    Send-Text "    let value = (1 + 2);"
    Send-Vk -Vk 0x0D -GapMs 150
    Send-Combo @(0x11) 0x53 -GapMs 300
    Send-Combo @(0x11) 0x24 -GapMs 150
    for ($index = 0; $index -lt 8; $index++) { Send-Vk -Vk 0x27 -HoldMs 10 -GapMs 10 }
    Save-Snapshot $hwnd (Join-Path $work "brackets-$Theme.png")

    # Regex replace with capture groups.
    Click-Tab $hwnd 3
    Send-Combo @(0x11) 0x48 -GapMs 300
    for ($index = 0; $index -lt 24; $index++) { Send-Vk -Vk 0x08 -HoldMs 8 -GapMs 8 }
    Send-Text 'user(\d+)@(\w+)\.(\w+)'
    $findLeft = $clientWidth - 480.0 - 12.0
    $toggleX = [int][Math]::Round(($findLeft + 380.0) * $scale)
    $toggleY = [int][Math]::Round(($editorTop + 12.0 + 22.0) * $scale)
    Send-Mouse $hwnd 0x0201 $toggleX $toggleY
    Send-Mouse $hwnd 0x0202 $toggleX $toggleY
    Send-Vk -Vk 0x09 -GapMs 200
    for ($index = 0; $index -lt 24; $index++) { Send-Vk -Vk 0x08 -HoldMs 8 -GapMs 8 }
    Send-Text 'mail:$1@$2.$3'
    Save-Snapshot $hwnd (Join-Path $work "find-regex-$Theme.png")
    $replaceAllX = [int][Math]::Round(($findLeft + 389.0) * $scale)
    $replaceAllY = [int][Math]::Round(($editorTop + 12.0 + 44.0 + 20.0) * $scale)
    Send-Mouse $hwnd 0x0201 $replaceAllX $replaceAllY
    Send-Mouse $hwnd 0x0202 $replaceAllX $replaceAllY
    Start-Sleep -Milliseconds 400
    Send-Vk -Vk 0x1B -GapMs 250
    Send-Combo @(0x11) 0x53 -GapMs 350
    $results.regex_text = [System.IO.File]::ReadAllText($regex)

    # Drag and drop.
    Click-Tab $hwnd 1
    $drop = [NibM2Input]::MakeDropFiles($dropped)
    [NibM2Input]::PostMessageW($hwnd, 0x0233, $drop, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 600
    Save-Snapshot $hwnd (Join-Path $work "drop-$Theme.png")
    $results.dropped_tab = $true

    # External modification prompt and reload.
    Set-Content -LiteralPath $external -Value "changed outside`n" -NoNewline -Encoding utf8
    $externalDrop = [NibM2Input]::MakeDropFiles($external)
    [NibM2Input]::PostMessageW($hwnd, 0x0233, $externalDrop, [IntPtr]::Zero) | Out-Null
    Start-Sleep -Milliseconds 500
    Set-Content -LiteralPath $external -Value "changed again`n" -NoNewline -Encoding utf8
    Start-Sleep -Milliseconds 2200
    $dialog = [NibM2Input]::FindDialog([uint32]$process.Id)
    $results.external_dialog = $dialog -ne [IntPtr]::Zero
    if ($dialog -ne [IntPtr]::Zero) {
        [NibM2Input]::PostMessageW($dialog, 0x0100, [IntPtr]0x0D, [IntPtr]::Zero) | Out-Null
        Start-Sleep -Milliseconds 700
    }

    # Save all clean tabs, close, and restore the session.
    Send-Combo @(0x11) 0x53 -GapMs 300
    Stop-Nib $process
    $sessionPath = Join-Path $appData "Nib\session.toml"
    $results.session_exists = Test-Path -LiteralPath $sessionPath
    if ($results.session_exists) {
        $results.session_contains_alpha = ([System.IO.File]::ReadAllText($sessionPath)).Contains("alpha.txt")
    }

    $process = Start-Process -FilePath $exePath -ArgumentList @("--english", "--theme=$Theme") -PassThru
    $hwnd = Wait-Window $process
    Save-Snapshot $hwnd (Join-Path $work "restored-$Theme.png")
    $results.restored = $true
    Stop-Nib $process

    $results.finished_at = (Get-Date).ToString("o")
    $json = $results | ConvertTo-Json -Depth 5
    $json | Set-Content -LiteralPath (Join-Path $work "summary.json") -Encoding utf8
    $json
} finally {
    if ($null -ne $process) {
        Stop-Nib $process
    }
    $env:APPDATA = $oldAppData
    Remove-Item Env:\NIB_SPIKE_SNAPSHOT -ErrorAction SilentlyContinue
    Remove-Item Env:\NIB_SNAPSHOT_MS -ErrorAction SilentlyContinue
    if (-not $KeepWork) {
        # Keep artifacts by default: the caller can rerun with -KeepWork.
    }
}
