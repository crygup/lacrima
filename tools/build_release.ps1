# Build the executable for publication from the current source checkout.
$ErrorActionPreference = 'Stop'
$previous = $env:LACRIMA_RELEASE_COMMIT
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $commit = git rev-parse --verify HEAD
    if ($LASTEXITCODE -ne 0) { throw 'Could not identify the source commit.' }
    $env:LACRIMA_RELEASE_COMMIT = $commit
    cargo build --release --locked --bin lacrima
    if ($LASTEXITCODE -ne 0) { throw 'The Lacrima release build failed.' }
} finally {
    $env:LACRIMA_RELEASE_COMMIT = $previous
    Pop-Location
}
