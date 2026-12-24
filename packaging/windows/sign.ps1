# Signs one file with the certificate in SIGN_PFX_BASE64 / SIGN_PFX_PASSWORD.
# To use a cloud signing service instead, replace this script; everything is signed through it.
param([Parameter(Mandatory)][string]$File)
$ErrorActionPreference = "Stop"

$flags = [Security.Cryptography.X509Certificates.X509KeyStorageFlags]::EphemeralKeySet
$certificate = [Security.Cryptography.X509Certificates.X509Certificate2]::new(
    [Convert]::FromBase64String($env:SIGN_PFX_BASE64), $env:SIGN_PFX_PASSWORD, $flags)
$options = @{ FilePath = $File; Certificate = $certificate; HashAlgorithm = "SHA256" }
if ($env:SIGN_TEST) {
    # A self-signed certificate: the signature exists but nothing trusts it.
    $signature = Set-AuthenticodeSignature @options
    if (-not $signature.SignerCertificate) { throw "$File was not signed: $($signature.StatusMessage)" }
} else {
    # Without a timestamp the signature dies with the certificate.
    $signature = Set-AuthenticodeSignature @options -TimestampServer "http://timestamp.digicert.com"
    if ($signature.Status -ne "Valid" -or -not $signature.TimeStamperCertificate) {
        throw "$File was not signed: $($signature.StatusMessage)"
    }
}
Write-Host "signed $File"
