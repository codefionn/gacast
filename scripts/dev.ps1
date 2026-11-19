<#
.SYNOPSIS
One command for a manual test session on Windows: start the test servers, open a gacast
window for alice and one for bob, and stop everything when you press Ctrl-C.

.DESCRIPTION
The Windows counterpart of scripts/dev.sh.

  scripts\dev.ps1                  Synapse and Conduit, windows on the first (Synapse)
  scripts\dev.ps1 conduit          only Conduit, windows on it
  scripts\dev.ps1 synapse mas      several stacks, windows on the first

Needs Docker Desktop (or another engine on its named pipe) and Git for Windows, whose bash
runs scripts/patch-crates.sh. Closing the terminal instead of pressing Ctrl-C leaves the
containers behind; the next start removes them.
#>
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]] $Stacks = @()
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$state = if ($env:GACAST_TESTENV_DIR) { $env:GACAST_TESTENV_DIR } else { Join-Path $root 'target\testenv' }
$cargo = if ($env:CARGO) { $env:CARGO } else { 'cargo' }
$envFile = Join-Path $state 'testenv.env'
$log = Join-Path $state 'testenv.log'
$errLog = Join-Path $state 'testenv.err.log'

# Git for Windows' bash, not WSL's C:\Windows\System32\bash.exe.
function Find-GitBash {
    $git = Get-Command git -ErrorAction SilentlyContinue
    if ($git) {
        $gitRoot = Split-Path (Split-Path $git.Source -Parent) -Parent
        foreach ($candidate in @('bin\bash.exe', 'usr\bin\bash.exe')) {
            $path = Join-Path $gitRoot $candidate
            if (Test-Path $path) { return $path }
        }
    }
    foreach ($bash in @(Get-Command bash -All -ErrorAction SilentlyContinue)) {
        if ($bash.Source -notlike "$env:SystemRoot\*") { return $bash.Source }
    }
    throw 'Git Bash not found. Install Git for Windows; scripts/patch-crates.sh needs its bash.'
}

function Invoke-Native {
    param([string] $Exe, [string[]] $Arguments)
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') failed with exit code $LASTEXITCODE." }
}

function Read-TestenvFile([string] $Path) {
    $vars = @{}
    foreach ($line in Get-Content $Path) {
        if ($line -match '^\s*#' -or $line -notmatch '=') { continue }
        $key, $value = $line -split '=', 2
        $vars[$key.Trim()] = $value.Trim().Trim('"')
    }
    $vars
}

# Sends Ctrl-C to every process on this console except this one: the only way to ask
# gacast-testenv to remove its containers when we stop for a reason other than Ctrl-C.
function Send-ConsoleCtrlC {
    if (-not ('GacastDev.Console' -as [type])) {
        Add-Type -Namespace GacastDev -Name Console -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool SetConsoleCtrlHandler(System.IntPtr handler, bool add);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool GenerateConsoleCtrlEvent(uint ctrlEvent, uint processGroupId);
'@
    }
    [GacastDev.Console]::SetConsoleCtrlHandler([IntPtr]::Zero, $true) | Out-Null
    try {
        [GacastDev.Console]::GenerateConsoleCtrlEvent(0, 0) | Out-Null
        Start-Sleep -Milliseconds 500
    } finally {
        [GacastDev.Console]::SetConsoleCtrlHandler([IntPtr]::Zero, $false) | Out-Null
    }
}

# $env: changes outlive the script in the calling shell, so put them back at the end.
$savedEnv = @{}
foreach ($name in @('GACAST_TESTENV_DIR', 'HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY', 'http_proxy', 'https_proxy', 'all_proxy')) {
    $savedEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}

$testenv = $null
$apps = @()
$interrupted = $true

Push-Location $root
try {
    $env:GACAST_TESTENV_DIR = $state
    Invoke-Native (Find-GitBash) @("$root/scripts/patch-crates.sh")
    New-Item -ItemType Directory -Force $state | Out-Null
    Remove-Item -Force -ErrorAction SilentlyContinue $envFile

    # Build both binaries first, so the servers do not wait on a long compile.
    Invoke-Native $cargo @('build', '--quiet', '-p', 'gacast-testbed', '-p', 'gacast', '--bin', 'gacast-testenv', '--bin', 'gacast')

    # Same console as this script, so Ctrl-C reaches gacast-testenv and it removes its
    # containers and networks itself.
    $testenvArgs = @('--state-dir', "`"$state`"") + $Stacks
    $testenv = Start-Process -FilePath (Join-Path $root 'target\debug\gacast-testenv.exe') `
        -ArgumentList $testenvArgs -NoNewWindow -PassThru `
        -RedirectStandardOutput $log -RedirectStandardError $errLog

    Write-Host "Starting the test servers (log: $log)..."
    while (-not (Test-Path $envFile)) {
        if ($testenv.HasExited) {
            Write-Host 'The test servers did not start:' -ForegroundColor Red
            Get-Content $log, $errLog -Tail 20 -ErrorAction SilentlyContinue | Write-Host
            $interrupted = $false
            exit 1
        }
        Start-Sleep -Seconds 1
    }
    $printing = $false
    foreach ($line in Get-Content $log) {
        if ($line.StartsWith('== ')) { $printing = $true }
        if ($printing) { Write-Host $line }
    }

    $vars = Read-TestenvFile $envFile
    $stack = ($vars['TESTENV_STACKS'] -split ' ')[0]
    $key = $stack.ToUpperInvariant()
    $url = $vars["TESTENV_${key}_SYNAPSE_URL"]
    if (-not $url) { $url = $vars["TESTENV_${key}_CONDUIT_URL"] }
    if (-not $url) { throw "Stack `"$stack`" has no homeserver URL in $envFile." }

    # Profiles from earlier runs point at servers that are gone.
    $appsDir = Join-Path $state 'apps'
    if (Test-Path $appsDir) {
        Get-ChildItem $appsDir -Directory | Where-Object Name -ne $vars['TESTENV_RUN'] |
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    }

    # The test servers live on 127.0.0.1, and LiveKit's client ignores NO_PROXY.
    foreach ($name in @('HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY', 'http_proxy', 'https_proxy', 'all_proxy')) {
        Remove-Item "Env:$name" -ErrorAction SilentlyContinue
    }

    $gacast = Join-Path $root 'target\debug\gacast.exe'
    foreach ($user in @('alice', 'bob')) {
        $data = Join-Path $appsDir (Join-Path $vars['TESTENV_RUN'] $user)
        New-Item -ItemType Directory -Force $data | Out-Null
        $apps += Start-Process -FilePath $gacast `
            -ArgumentList @('--data-dir', "`"$data`"", '--secret-store', 'passphrase') -PassThru `
            -RedirectStandardOutput (Join-Path $state "app-$user.log") `
            -RedirectStandardError (Join-Path $state "app-$user.err.log")
        Write-Host "Opened a window for $user (log: $(Join-Path $state "app-$user.log"))"
    }

    Write-Host ''
    Write-Host "Homeserver:  $url"
    Write-Host 'Users:       alice, bob, carol'
    Write-Host "Password:    $($vars['TESTENV_PASSWORD'])"
    $call = $vars["TESTENV_${key}_CALL_SERVER"]
    if ($call) { Write-Host "Call server: $call (only needed where the server advertises none)" }
    Write-Host 'Each window asks for a passphrase first; any passphrase works.'
    Write-Host ''
    Write-Host 'Press Ctrl-C to stop the windows and the servers.'
    while (-not $testenv.HasExited) { Start-Sleep -Seconds 1 }
    $interrupted = $false
} catch {
    $interrupted = $false
    Write-Host $_ -ForegroundColor Red
    $failed = $true
} finally {
    foreach ($app in $apps) {
        if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
    }
    if ($testenv -and -not $testenv.HasExited) {
        Write-Host 'Stopping the test servers...'
        # On Ctrl-C gacast-testenv got the signal too; otherwise send it one.
        if (-not $interrupted) { Send-ConsoleCtrlC }
        if (-not $testenv.WaitForExit(120000)) {
            Write-Host 'The test servers did not stop in time; killing them. The next start removes the leftover containers.' -ForegroundColor Yellow
            Stop-Process -Id $testenv.Id -Force -ErrorAction SilentlyContinue
        }
        Get-Content $log -ErrorAction SilentlyContinue |
            Where-Object { $_ -match '^(Stopping|Done)' } | Write-Host
    }
    foreach ($name in $savedEnv.Keys) {
        [Environment]::SetEnvironmentVariable($name, $savedEnv[$name], 'Process')
    }
    Pop-Location
}
if (Get-Variable failed -ErrorAction SilentlyContinue) { exit 1 }
