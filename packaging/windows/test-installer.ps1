# Installs, upgrades while the app runs, and uninstalls, with a stand-in for the app.
# For CI machines only: it installs to the real per-user location.
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true

if (-not $env:CI) { throw "This would replace and remove an installed Anineko; it only runs in CI." }

$work = New-Item -ItemType Directory -Force (Join-Path ([IO.Path]::GetTempPath()) "anineko-installer-test")
$app = "$env:LOCALAPPDATA\Programs\Anineko"
$exe = "$app\anineko-desktop.exe"
$shortcut = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Anineko.lnk"
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Anineko"
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$userFile = "$env:LOCALAPPDATA\Anineko\keep.txt"

function Assert($condition, $message) {
    if (-not $condition) { throw "FAILED: $message" }
    Write-Host "ok: $message"
}

function New-Setup($version, [string[]]$flags = @()) {
    # Writes its version next to itself, then runs for as many seconds as it is told.
    @"
fn main() {
    let exe = std::env::current_exe().unwrap();
    std::fs::write(exe.with_file_name("started-$version"), "").unwrap();
    let secs = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    std::thread::sleep(std::time::Duration::from_secs(secs));
}
"@ | Set-Content "$work\app.rs"
    rustc "$work\app.rs" -o "$work\app-$version.exe"
    makensis -V2 -INPUTCHARSET UTF8 "-DVERSION=$version" "-DEXE=$work\app-$version.exe" `
        "-DOUT=$work\setup-$version.exe" @flags "$PSScriptRoot\anineko.nsi" | Out-Host
    "$work\setup-$version.exe"
}

function Wait-Until($message, [scriptblock]$condition) {
    for ($i = 0; $i -lt 60 -and -not (& $condition); $i++) { Start-Sleep -Milliseconds 500 }
    Assert (& $condition) $message
}

function Install($setup) {
    # Not -Wait: that would also wait for the app the installer starts.
    $process = Start-Process $setup "/S" -PassThru
    $null = $process.Handle
    $process.WaitForExit()
    $process.ExitCode
}

if (-not (Get-Command makensis -ErrorAction SilentlyContinue)) {
    $env:PATH += ";${env:ProgramFiles(x86)}\NSIS"
}
$old = New-Setup "0.0.1"

$certificate = New-SelfSignedCertificate -Type CodeSigningCert -Subject "CN=Anineko Test" `
    -CertStoreLocation Cert:\CurrentUser\My
$env:SIGN_TEST = "1"
$env:SIGN_PFX_PASSWORD = "test"
$pfx = "$work\test.pfx"
Export-PfxCertificate $certificate -FilePath $pfx `
    -Password (ConvertTo-SecureString $env:SIGN_PFX_PASSWORD -AsPlainText -Force) | Out-Null
$env:SIGN_PFX_BASE64 = [Convert]::ToBase64String([IO.File]::ReadAllBytes($pfx))
Remove-Item "Cert:\CurrentUser\My\$($certificate.Thumbprint)"
$new = New-Setup "0.0.2" "-DSIGN"

function Test-Signed($file) {
    (Get-AuthenticodeSignature $file).SignerCertificate.Thumbprint -eq $certificate.Thumbprint
}
Assert (Test-Signed $new) "installer is signed"
New-Item -ItemType Directory -Force (Split-Path $userFile) | Out-Null
Set-Content $userFile "user data"

Assert ((Install $old) -eq 0) "silent install succeeds"
Assert (Test-Path $exe) "app is installed for the current user"
Assert (Test-Path $shortcut) "start menu shortcut exists"
Assert ((Get-ItemProperty $uninstallKey).DisplayVersion -eq "0.0.1") "version is registered"
Wait-Until "silent install starts the app" { Test-Path "$app\started-0.0.1" }

Start-Process $exe "6"
Start-Sleep 1
Assert ((Install $new) -eq 0) "upgrade waits for the running app"
Assert (Test-Signed "$app\uninstall.exe") "uninstaller is signed"
Assert ((Get-ItemProperty $uninstallKey).DisplayVersion -eq "0.0.2") "new version is registered"
Wait-Until "upgrade starts the new version" { Test-Path "$app\started-0.0.2" }

Remove-Item "$app\started-*"
if (-not (Test-Path $runKey)) { New-Item $runKey | Out-Null }
Set-ItemProperty $runKey "Anineko" "`"$exe`""
Start-Process "$app\uninstall.exe" "/S" -Wait
Wait-Until "uninstall removes the app folder" { -not (Test-Path $app) }
Assert (-not (Test-Path $shortcut)) "uninstall removes the shortcut"
Assert (-not (Test-Path $uninstallKey)) "uninstall removes the registration"
Assert ($null -eq (Get-ItemProperty $runKey).Anineko) "uninstall removes autostart"
Assert (Test-Path $userFile) "uninstall keeps user data"
