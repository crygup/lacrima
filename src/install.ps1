$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Get-LacrimaHash($path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($path)
        try { return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') }
        finally { $stream.Dispose() }
    } finally { $sha.Dispose() }
}

function Get-LacrimaBuild($path) {
    if (![IO.File]::Exists($path)) { return }
    $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
    if ($info.ProductName -ceq 'Lacrima' -and $info.OriginalFilename -ieq 'lacrima.exe') {
        return [Version]::new($info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart)
    }
}

function Assert-LacrimaUpdate($source, $package) {
    $current = Get-LacrimaBuild $source
    $incoming = Get-LacrimaBuild $package
    if (!$incoming -or !$current -or $incoming -lt $current) {
        throw 'The available update is older than this installation or has no release version.'
    }
}

function Install-Lacrima($source, $defaultExe, $registration, $programs, $previousExe) {
    $build = Get-LacrimaBuild $source
    if (!$build) { throw 'This file does not contain a Lacrima release.' }

    $verifiedLegacy = $false
    $target = $defaultExe
    $record = Get-ItemProperty -LiteralPath $registration -ErrorAction SilentlyContinue
    if ($record.DisplayIcon -and (Get-LacrimaBuild $record.DisplayIcon)) {
        $target = $record.DisplayIcon
    } elseif ($previousExe -and [IO.File]::Exists($previousExe)) {
        # The previous portable releases had no Windows version resource.
        $legacy = @(
            '943251FEFC681D00D9581B4695FE3B734E1190A166FEF1C6B669F91DF9D6ED51',
            'F6C57A2F72393044E9B572F4E8FF0112A437CA0DB9A29DD3FA74BACBC2A11BF0'
        )
        if (($source -ieq $previousExe) -or (Get-LacrimaBuild $previousExe) -or
            ((Get-LacrimaHash $previousExe) -in $legacy)) {
            $verifiedLegacy = $true
            $target = $previousExe
        }
    }

    $directory = [IO.Path]::GetDirectoryName($target)
    [void][IO.Directory]::CreateDirectory($directory)
    if ($source -ine $target) {
        $installed = Get-LacrimaBuild $target
        $exists = [IO.File]::Exists($target)
        if ($exists -and !$installed -and !$verifiedLegacy) {
            throw "Another file already uses $target. Move that file and try again."
        }
        if (!$installed -or $build -ge $installed) {
            $same = $installed -and $build -eq $installed -and
                ((Get-LacrimaHash $target) -eq (Get-LacrimaHash $source))
            if (!$same) {
                $stage = Join-Path $directory ([Guid]::NewGuid().ToString() + '.tmp')
                try {
                    [IO.File]::Copy($source, $stage)
                    if ($exists) {
                        $backup = $stage + '.previous'
                        [IO.File]::Replace($stage, $target, $backup)
                        [IO.File]::Delete($backup)
                    } else { [IO.File]::Move($stage, $target) }
                } finally { [IO.File]::Delete($stage) }
            }
        }
    }
    [void][IO.Directory]::CreateDirectory($programs)
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $programs 'Lacrima.lnk'))
    $shortcut.TargetPath = $target
    $shortcut.WorkingDirectory = $directory
    $shortcut.Save()
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($target).ProductVersion
    [void](New-Item -Path $registration -Force)
    foreach ($entry in @{
        DisplayName = 'Lacrima'; Publisher = 'crygup'; DisplayVersion = $version
        DisplayIcon = $target; InstallLocation = $directory; UninstallString = ('"' + $target + '" --uninstall')
    }.GetEnumerator()) {
        [void](New-ItemProperty -LiteralPath $registration -Name $entry.Key -Value $entry.Value -PropertyType String -Force)
    }
    return $target
}

if ($MyInvocation.InvocationName -ne '.') {
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    try {
        if ($env:LAC_SETUP_CHECK) { Assert-LacrimaUpdate $env:LAC_SETUP_SOURCE $env:LAC_SETUP_CHECK; exit 0 }
        $registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Lacrima'
        $protocol = Get-Item -LiteralPath ("HKCU:\Software\Classes\" + $env:LAC_SETUP_PROTOCOL + '\shell\open\command') -ErrorAction SilentlyContinue
        $previous = if ($protocol -and $protocol.GetValue('') -match '^"([^"]+\.exe)" --discord-launch$') { $Matches[1] }
        $target = Install-Lacrima $env:LAC_SETUP_SOURCE (Join-Path $env:LOCALAPPDATA 'Programs\Lacrima\lacrima.exe') $registration ([Environment]::GetFolderPath('Programs')) $previous
        [Console]::Write($target)
    } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }
}
