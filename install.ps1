# agent-relay installer for Windows (experimental) - one line in PowerShell:
#
#   irm https://github.com/mcalza96/agent-relay/releases/latest/download/install.ps1 | iex
#
# Works on Windows PowerShell 5.1 and PowerShell 7, with no administrator
# rights, no gh and no token. It uses the tar that ships with Windows.
# Everything lives in Install-AgentRelay, invoked on the last line, so a
# truncated download is a parse error and runs nothing. Errors throw; this
# script never terminates the host session, which matters under iex.
# Pin a version with RELAY_VERSION (a leading v is tolerated). The release
# base URL can be overridden with RELAY_RELEASE_BASE (the tests serve a
# fake release from a local folder that way). Set RELAY_SKIP_PATH_UPDATE
# to leave the PATH untouched; the tests use it so a run never changes the
# real user PATH.

function Install-AgentRelay {
    $ErrorActionPreference = 'Stop'

    $pkg = 'relay-windows-x86_64.tar.gz'

    # --- platform (before writing anything) ---------------------------
    $archOk = ($env:PROCESSOR_ARCHITECTURE -eq 'AMD64') -or ($env:PROCESSOR_ARCHITEW6432 -eq 'AMD64')
    if (-not $archOk) {
        $arch = $env:PROCESSOR_ARCHITECTURE
        if (-not $arch) { $arch = 'unknown' }
        throw "install.ps1: no package for Windows on $arch (only x86_64 is published); nothing was changed"
    }

    # --- Git for Windows (relay runs its shell commands through sh) ---
    # Mirrors relay's own sh lookup: AGENT_RELAY_SH, then the sh.exe of a
    # Git for Windows install beside a git.exe on the PATH (bin\sh.exe
    # next to cmd\git.exe), then a sh.exe on the PATH itself.
    $shPath = $null
    if ($env:AGENT_RELAY_SH) {
        $shPath = $env:AGENT_RELAY_SH
    }
    if (-not $shPath) {
        $gitCmd = Get-Command git.exe -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($gitCmd) {
            $gitRoot = Split-Path (Split-Path $gitCmd.Source -Parent) -Parent
            $candidate = Join-Path $gitRoot 'bin\sh.exe'
            if (Test-Path -LiteralPath $candidate) { $shPath = $candidate }
        }
    }
    if (-not $shPath) {
        $shCmd = Get-Command sh.exe -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($shCmd) { $shPath = $shCmd.Source }
    }
    $gitCmd = Get-Command git.exe -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $gitCmd -or -not $shPath) {
        throw 'install.ps1: Git for Windows is required but was not found (relay uses its sh.exe). Install it with: winget install Git.Git'
    }
    $windowsRoot = $env:SystemRoot
    if (-not $windowsRoot) { $windowsRoot = [Environment]::GetFolderPath('Windows') }
    $tarExe = Join-Path $windowsRoot 'System32\tar.exe'
    if (-not (Test-Path -LiteralPath $tarExe)) {
        throw "install.ps1: tar is required but was not found at $tarExe (Windows 10 and later ship it there)"
    }

    # --- destination (a temp profile can stand in through USERPROFILE) -
    $userProfile = $env:USERPROFILE
    if (-not $userProfile) {
        $userProfile = [Environment]::GetFolderPath('UserProfile')
    }
    $skillDir = Join-Path $userProfile '.agents\skills\agent-relay'

    # --- refuse to touch a git checkout --------------------------------
    if (Test-Path -LiteralPath (Join-Path $skillDir '.git')) {
        Write-Host "install.ps1: $skillDir is a git checkout; leaving it untouched (move it aside to use the package install)"
        return
    }
    $hasPrevious = Test-Path -LiteralPath (Join-Path $skillDir 'bin\relay.exe')
    if ((Test-Path -LiteralPath $skillDir) -and (-not $hasPrevious)) {
        throw "install.ps1: $skillDir already exists and is not a package install; leaving it untouched"
    }

    # --- release URL (same variables as install.sh) --------------------
    $base = $env:RELAY_RELEASE_BASE
    if (-not $base) { $base = 'https://github.com/mcalza96/agent-relay/releases' }
    $base = $base.TrimEnd('/')
    if ($env:RELAY_VERSION) {
        $version = $env:RELAY_VERSION -replace '^v', ''
        $url = "$base/download/v$version/$pkg"
    }
    else {
        $url = "$base/latest/download/$pkg"
    }

    function Get-ReleaseFile([string]$from, [string]$to) {
        if ($from.StartsWith('file://')) {
            $local = $from.Substring('file://'.Length)
            if ($local -match '^/[A-Za-z]:') { $local = $local.Substring(1) }
            Copy-Item -LiteralPath $local -Destination $to -Force
        }
        elseif ($from -match '^[A-Za-z]:[\\/]' -or $from.StartsWith('\\')) {
            Copy-Item -LiteralPath $from -Destination $to -Force
        }
        else {
            Invoke-WebRequest -UseBasicParsing -Uri $from -OutFile $to
        }
    }

    function Invoke-Checked([string]$file, [string[]]$argList, [string]$what) {
        $proc = Start-Process -FilePath $file -ArgumentList $argList -Wait -PassThru -NoNewWindow
        if ($proc.ExitCode -ne 0) {
            throw "install.ps1: $what (status $($proc.ExitCode))"
        }
    }

    $tmpRoot = Join-Path $env:TEMP ('relay-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmpRoot | Out-Null
    $stage = $null
    try {
        # --- download + checksum (before touching the destination) -----
        try {
            Get-ReleaseFile $url (Join-Path $tmpRoot $pkg)
            Get-ReleaseFile "$url.sha256" (Join-Path $tmpRoot "$pkg.sha256")
        }
        catch {
            throw "install.ps1: download failed: $url ($($_.Exception.Message))"
        }

        $sidecar = Get-Content -LiteralPath (Join-Path $tmpRoot "$pkg.sha256") -TotalCount 1
        $expected = ''
        if ($sidecar) {
            foreach ($token in ($sidecar -split '\s+')) {
                if ($token) { $expected = $token.Trim().ToLowerInvariant(); break }
            }
        }
        $actual = (Get-FileHash -LiteralPath (Join-Path $tmpRoot $pkg) -Algorithm SHA256).Hash.ToLowerInvariant()
        if (-not $expected -or ($expected -ne $actual)) {
            throw "install.ps1: checksum mismatch for $pkg; nothing was installed"
        }

        # --- extract next to the destination, then one move ------------
        $parent = Split-Path $skillDir -Parent
        New-Item -ItemType Directory -Force -Path $parent | Out-Null
        $stage = Join-Path $parent ('.relay-install-' + [Guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $stage | Out-Null
        Invoke-Checked $tarExe @('-xzf', "`"$(Join-Path $tmpRoot $pkg)`"", '-C', "`"$stage`"") "could not extract $pkg"

        $stagedExe = Join-Path $stage 'bin\relay.exe'
        if (-not (Test-Path -LiteralPath $stagedExe)) {
            throw "install.ps1: package $pkg has no bin/relay.exe; nothing was installed"
        }
        $versionOut = Join-Path $tmpRoot 'version.txt'
        try {
            $probe = Start-Process -FilePath $stagedExe -ArgumentList '--version' -Wait -PassThru -RedirectStandardOutput $versionOut
        }
        catch {
            throw "install.ps1: bin/relay.exe in $pkg does not run on this machine; nothing was installed ($($_.Exception.Message))"
        }
        if ($probe.ExitCode -ne 0) {
            throw "install.ps1: bin/relay.exe in $pkg does not run on this machine; nothing was installed"
        }

        # --- swap: previous install aside, new one in, restore on error -
        $backup = $null
        if ($hasPrevious) {
            $backup = "$skillDir.anterior"
            if (Test-Path -LiteralPath $backup) {
                Remove-Item -LiteralPath $backup -Recurse -Force
            }
            try {
                Move-Item -LiteralPath $skillDir -Destination $backup
            }
            catch {
                throw "install.ps1: could not move the previous installation aside; it may be in use - stop the motor and close any relay session, then run this installer again. The previous installation was left intact ($($_.Exception.Message))"
            }
        }
        try {
            Move-Item -LiteralPath $stage -Destination $skillDir
        }
        catch {
            $moveError = $_.Exception.Message
            if ($backup) {
                $restored = $false
                $restoreError = $null
                try {
                    Move-Item -LiteralPath $backup -Destination $skillDir
                    $restored = $true
                }
                catch {
                    $restoreError = $_.Exception.Message
                }
                if ($restored) {
                    throw "install.ps1: could not install the new package ($moveError); the previous installation was restored"
                }
                throw "install.ps1: could not install the new package ($moveError); the previous installation could not be restored and was left at $backup ($restoreError)"
            }
            throw "install.ps1: could not install the new package ($moveError); there was no previous installation"
        }
        $stage = $null

        # --- PATH: the skill bin folder, once, no links needed ---------
        $binDir = Join-Path $skillDir 'bin'
        if ($env:RELAY_SKIP_PATH_UPDATE) {
            Write-Host "install.ps1: RELAY_SKIP_PATH_UPDATE is set; PATH was not changed. Add $binDir to your PATH to run relay."
        }
        else {
            $binNorm = $binDir.TrimEnd('\')
            $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
            $alreadyThere = $false
            if ($userPath) {
                foreach ($entry in ($userPath -split ';')) {
                    if ($entry.Trim().TrimEnd('\') -ieq $binNorm) { $alreadyThere = $true }
                }
            }
            if ($alreadyThere) {
                Write-Host "install.ps1: $binDir is already on your user PATH"
            }
            else {
                if ($userPath) { $newUserPath = "$userPath;$binDir" } else { $newUserPath = $binDir }
                [Environment]::SetEnvironmentVariable('Path', $newUserPath, 'User')
                Write-Host "install.ps1: added $binDir to your user PATH (open a new terminal to use it there)"
            }
            $sessionHasBin = $false
            if ($env:Path) {
                foreach ($entry in ($env:Path -split ';')) {
                    if ($entry.Trim().TrimEnd('\') -ieq $binNorm) { $sessionHasBin = $true }
                }
            }
            if (-not $sessionHasBin) {
                if ($env:Path) { $env:Path = "$env:Path;$binDir" } else { $env:Path = $binDir }
            }
        }

        # --- report ------------------------------------------------------
        $installedVersion = 'unknown'
        if (Test-Path -LiteralPath $versionOut) {
            $firstLine = Get-Content -LiteralPath $versionOut -TotalCount 1
            if ($firstLine) { $installedVersion = $firstLine.Trim() }
        }
        Write-Host "Installed agent-relay ($installedVersion) at $skillDir"
        Write-Host 'Next step: relay setup'
    }
    finally {
        if ($stage -and (Test-Path -LiteralPath $stage)) {
            Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path -LiteralPath $tmpRoot) {
            Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

Install-AgentRelay
