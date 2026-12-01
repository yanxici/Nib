param(
    [string]$Exe = "target\release\nib-app.exe",
    [ValidateSet("light", "dark", "both")]
    [string]$Theme = "both"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$exePath = [System.IO.Path]::GetFullPath((Join-Path $root $Exe))
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "Missing $exePath"
}

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class NibM3Shot {
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
}
'@

$work = Join-Path $root "target\m3-langs"
if (Test-Path -LiteralPath $work) {
    Remove-Item -LiteralPath $work -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $work | Out-Null

$samples = [ordered]@{
    rust = @'
pub struct Widget {
    value: i32,
}

impl Widget {
    pub fn score(&self) -> f64 {
        let label = "nib";
        // syntax sample
        self.value as f64 * 1.5
    }
}
'@
    javascript = @'
function score(value) {
  const label = "nib";
  // syntax sample
  return value * 1.5;
}
'@
    typescript = @'
function score(value: number): string {
  const label: string = "nib";
  // syntax sample
  return `${label}:${value * 1.5}`;
}
'@
    tsx = @'
const view = <div title="nib">{42 + 1.5}</div>;
// syntax sample
export default view;
'@
    python = @'
def score(value: int) -> float:
    label = "nib"
    # syntax sample
    return value * 1.5
'@
    json = @'
{
  "name": "nib",
  "enabled": true,
  "count": 42,
  "ratio": 1.5
}
'@
    toml = @'
name = "nib"
enabled = true
count = 42
# syntax sample
'@
    markdown = @'
# Nib

Syntax sample with `inline code`, **bold**, and [a link](https://example.com).

```rust
fn main() { println!("nib"); }
```
'@
    c = @'
#include <stdio.h>

int main(void) {
    const char *name = "nib";
    // syntax sample
    return 42;
}
'@
    cpp = @'
#include <string>

class Widget {
public:
    int score() const {
        std::string name = "nib";
        // syntax sample
        return 42;
    }
};
'@
}
$extensions = @{
    rust = "rs"
    javascript = "js"
    typescript = "ts"
    tsx = "tsx"
    python = "py"
    json = "json"
    toml = "toml"
    markdown = "md"
    c = "c"
    cpp = "cpp"
}
$themes = if ($Theme -eq "both") { @("light", "dark") } else { @($Theme) }
$results = @()

foreach ($language in $samples.Keys) {
    $file = Join-Path $work ("sample." + $extensions[$language])
    Set-Content -LiteralPath $file -Value $samples[$language] -NoNewline -Encoding utf8
    foreach ($currentTheme in $themes) {
        $snapshot = Join-Path $work "$language-$currentTheme.png"
        $summary = Join-Path $work "$language-$currentTheme.json"
        $env:NIB_SPIKE_SNAPSHOT = $snapshot
        $env:NIB_PROBE_SUMMARY = $summary
        $env:NIB_SNAPSHOT_MS = "900000"
        $process = Start-Process -FilePath $exePath `
            -ArgumentList @($file, "--english", "--theme=$currentTheme", "--seconds=3") `
            -PassThru
        $deadline = (Get-Date).AddSeconds(10)
        do {
            Start-Sleep -Milliseconds 100
            $process.Refresh()
        } while ($process.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline)
        if ($process.MainWindowHandle -eq 0) {
            throw "window did not appear for $language"
        }
        Start-Sleep -Milliseconds 1200
        [NibM3Shot]::PostMessageW($process.MainWindowHandle, 0x0100, [IntPtr]0x7B, [IntPtr]::Zero) | Out-Null
        $snapshotDeadline = (Get-Date).AddSeconds(5)
        while (-not (Test-Path -LiteralPath $snapshot) -and (Get-Date) -lt $snapshotDeadline) {
            Start-Sleep -Milliseconds 100
        }
        if (-not (Test-Path -LiteralPath $snapshot)) {
            throw "snapshot missing for $language/$currentTheme"
        }
        if (-not $process.WaitForExit(8000)) {
            [NibM3Shot]::PostMessageW($process.MainWindowHandle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
            $process.WaitForExit(3000) | Out-Null
        }
        $probe = if (Test-Path -LiteralPath $summary) {
            Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json
        } else {
            $null
        }
        $destination = Join-Path $root "docs\ui\m3-lang-$language-$currentTheme.png"
        Copy-Item -LiteralPath $snapshot -Destination $destination -Force
        $results += [pscustomobject]@{
            language = $language
            theme = $currentTheme
            screenshot = $destination
            startup_ms = if ($null -ne $probe) { $probe.startup_ms } else { $null }
            extra = if ($null -ne $probe) { $probe.extra } else { $null }
        }
        Remove-Item Env:\NIB_SPIKE_SNAPSHOT -ErrorAction SilentlyContinue
        Remove-Item Env:\NIB_PROBE_SUMMARY -ErrorAction SilentlyContinue
        Remove-Item Env:\NIB_SNAPSHOT_MS -ErrorAction SilentlyContinue
    }
}

$json = $results | ConvertTo-Json -Depth 5
$json | Set-Content -LiteralPath (Join-Path $root "docs\metrics\m3-languages.json") -Encoding utf8
$json
