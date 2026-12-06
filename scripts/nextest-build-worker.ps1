<#
 nextest setup script (.config/nextest.toml `scripts.setup.build-plugin-worker`) -- runs once per `cargo nextest run`.
 Builds the plugin worker (dev profile, same target dir cargo uses, so CARGO_TARGET_DIR is respected) and exports its
 path as MAM_PLUGIN_WORKER_EXE through the file named by $NEXTEST_ENV. The plugin integration tests prefer that variable
 and otherwise run `cargo build -p mam-plugin-worker` once per test process (0.47 s -> 0.035 s per test, and no
 target-dir lock contention). Plain `cargo test` does not run this script and keeps the per-process build.
 A failed build fails the whole run.
#>
$ErrorActionPreference = 'Stop'

if (-not $env:NEXTEST_ENV) { throw 'NEXTEST_ENV is not set - this script must be run by cargo nextest as a setup script' }

# cargo's JSON messages (stdout) name the produced executable wherever the target dir is; stderr (errors) passes through.
$lines = & cargo build -p mam-plugin-worker --message-format json-render-diagnostics
if ($LASTEXITCODE -ne 0) { throw "cargo build -p mam-plugin-worker failed (exit $LASTEXITCODE) - no tests were run" }

$exe = $null
foreach ($l in $lines) {
    if ($l -notlike '{*') { continue }
    $m = $l | ConvertFrom-Json
    if ($m.reason -eq 'compiler-artifact' -and $m.executable -and $m.target.name -eq 'mam-plugin-worker') { $exe = $m.executable }
}
if (-not $exe -or -not (Test-Path -LiteralPath $exe)) { throw 'mam-plugin-worker executable not found in cargo build output' }

Add-Content -LiteralPath $env:NEXTEST_ENV -Value "MAM_PLUGIN_WORKER_EXE=$exe" -Encoding ascii
Write-Host "setup: MAM_PLUGIN_WORKER_EXE=$exe"
