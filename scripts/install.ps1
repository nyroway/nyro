<#
.SYNOPSIS
Installs the OpenLynx CLI for the current Windows user.
.EXAMPLE
irm https://get.lemconn.com/openlynx.ps1 | iex
.NOTES
Set $env:VERSION to X.Y.Z or vX.Y.Z to select a release (default: latest).
Set $env:OPENLYNX_INSTALL_DIR to choose the destination or $env:DRY_RUN to 1 to preview.
#>
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'

    $architecture = $env:PROCESSOR_ARCHITEW6432
    if (-not $architecture) { $architecture = $env:PROCESSOR_ARCHITECTURE }
    $asset = switch ($architecture) {
        'AMD64' { 'openlynx-windows-x86_64.exe' }
        'ARM64' { 'openlynx-windows-arm64.exe' }
        default { throw "Unsupported Windows architecture: $architecture" }
    }

    $base = 'https://github.com/lemconn/openlynx/releases'
    if ($env:VERSION) {
        if ($env:VERSION -cnotmatch '\Av?([0-9]+\.[0-9]+\.[0-9]+)\z') {
            throw 'VERSION must be X.Y.Z or vX.Y.Z'
        }
        $base = "$base/download/v$($Matches[1])"
    } else {
        $base = "$base/latest/download"
    }
    $installDir = $env:OPENLYNX_INSTALL_DIR
    if (-not $installDir) { $installDir = Join-Path $env:LOCALAPPDATA 'OpenLynx\bin' }
    $installDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($installDir)
    $destination = Join-Path $installDir 'openlynx.exe'
    if ($env:DRY_RUN -eq '1') {
        Write-Output "Would verify $base/$asset against $base/SHA256SUMS.txt and install $destination"
        return
    }

    $stage = Join-Path $installDir ('.openlynx-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($stage) | Out-Null
    try {
        $manifest = Join-Path $stage 'SHA256SUMS.txt'
        $binary = Join-Path $stage $asset
        Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS.txt" -OutFile $manifest
        Invoke-WebRequest -UseBasicParsing -Uri "$base/$asset" -OutFile $binary
        $pattern = '\A[0-9a-f]{64}  ' + [regex]::Escape($asset) + '\z'
        $entries = @(Get-Content -LiteralPath $manifest | Where-Object { $_ -cmatch $pattern })
        $actual = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash
        if ($entries.Count -ne 1 -or $entries[0].Substring(0, 64) -ne $actual) {
            throw "SHA-256 verification failed for $asset"
        }
        if ([IO.File]::Exists($destination)) {
            [IO.File]::Replace($binary, $destination, (Join-Path $stage 'previous.exe'))
        } else {
            [IO.File]::Move($binary, $destination)
        }
    } finally {
        [IO.Directory]::Delete($stage, $true)
    }
    Write-Output "Installed OpenLynx at $destination"
    if (($env:PATH -split ';') -notcontains $installDir) {
        Write-Output "Add $installDir to your PATH to run openlynx from any directory."
    }
}
