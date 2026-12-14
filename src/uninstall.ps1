$ErrorActionPreference = 'Stop'

function Assert-PlainPath($path) {
    if (-not [IO.Path]::IsPathRooted($path)) { throw "Expected an absolute path: $path" }
    for ($p = [IO.Path]::GetFullPath($path); $p; $p = [IO.Path]::GetDirectoryName($p)) {
        $item = Get-Item -Force -LiteralPath $p -ErrorAction SilentlyContinue
        if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Cannot remove data through a linked folder: $p"
        }
    }
}

# A runtime contains junctions to the original game. Delete each link as a leaf.
function Remove-Tree($path) {
    $item = Get-Item -Force -LiteralPath $path -ErrorAction Stop
    if (-not $item.PSIsContainer) {
        [IO.File]::Delete($item.FullName)
    } elseif ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        [IO.Directory]::Delete($item.FullName, $false)
    } else {
        foreach ($entry in [IO.Directory]::GetFileSystemEntries($item.FullName)) { Remove-Tree $entry }
        [IO.Directory]::Delete($item.FullName, $false)
    }
}

function Remove-Lacrima(
    $localBase = [Environment]::GetFolderPath('LocalApplicationData'),
    $roamingBase = [Environment]::GetFolderPath('ApplicationData')
) {
    $app = $env:LAC_REMOVE_APP
    $root = $env:LAC_REMOVE_ROOT
    $ui = $env:LAC_REMOVE_UI
    $exe = $env:LAC_REMOVE_EXE
    $runtime = $env:LAC_REMOVE_RUNTIME
    if ($app -notin 'lacrima','lacrima-test') { throw 'Unknown Lacrima edition.' }
    $roots = @((Join-Path $localBase $app))
    if ($app -eq 'lacrima') { $roots += (Join-Path $localBase 'Deadlock Local') }
    if ($root -notin $roots -or $ui -ne (Join-Path $roamingBase "$app\data")) {
        throw 'Unexpected Lacrima data folder.'
    }
    foreach ($p in @($root,$ui,$exe)) { Assert-PlainPath $p }
    if ($runtime -and [IO.Directory]::Exists($runtime)) {
        $names = if ($app -eq 'lacrima-test') { 'lacrima Testing Runtime' } else { 'lacrima Runtime','Deadlock Local Runtime' }
        if ([IO.Path]::GetFileName($runtime) -notin $names -or [IO.Path]::GetDirectoryName($runtime) -ne $env:LAC_REMOVE_COMMON) {
            throw 'Unexpected game runtime folder.'
        }
        $marker = Join-Path $runtime '.deadlock-local-runtime'
        Assert-PlainPath $marker
        if (-not [IO.File]::Exists($marker) -or [IO.File]::ReadAllText($marker) -cne "Deadlock Local`n") {
            # An unmarked folder belongs to another application.
            $runtime = $null
        }
    }
    $exeHash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    $parent = Get-Process -Id $env:LAC_REMOVE_PARENT -ErrorAction SilentlyContinue
    if ($parent -and $parent.Path -eq $exe -and -not $parent.WaitForExit(30000)) { throw 'Lacrima is still open.' }
    if (Get-Process -Name deadlock -ErrorAction SilentlyContinue) { throw 'Close Deadlock and try again.' }
    $processes = Get-CimInstance Win32_Process -Property ExecutablePath,CommandLine,ProcessId |
        Where-Object { $_.ExecutablePath -eq $exe }
    foreach ($process in $processes) {
        if ($process.CommandLine -notmatch '^\s*(?:"[^"]+"|\S+)\s+--(track-matches|track-full-history|discord-status|quick-chat)(?:\s|$)') {
            throw 'Another copy of Lacrima is open.'
        }
        $worker = Get-Process -Id $process.ProcessId -ErrorAction SilentlyContinue
        if ($worker -and $worker.Path -eq $exe) {
            $worker.Kill()
            if (-not $worker.WaitForExit(10000)) { throw 'A Lacrima helper is still open.' }
        }
    }
    # Hold the library lock while removing data, including if the app was renamed.
    $lockPath = Join-Path $root 'app.lock'
    Assert-PlainPath $lockPath
    $lock = [IO.File]::Open($lockPath, 'Open', 'ReadWrite', 'Delete')
    try {
        Remove-LacrimaFiles $root $ui $exe $runtime $exeHash
    } finally { $lock.Dispose() }
}

function Remove-LacrimaFiles($root, $ui, $exe, $runtime, $exeHash) {
    # Only remove the Discord handler if this exact copy registered it.
    $classes = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Classes', $true)
    if ($classes) {
        try {
            $protocol = $env:LAC_REMOVE_PROTOCOL
            if ($protocol -notmatch '^discord-[0-9]+$') { throw 'Unexpected Discord protocol.' }
            $key = $classes.OpenSubKey("$protocol\shell\open\command")
            if ($key) {
                try { $owned = $key.GetValue('') -eq ('"' + $exe + '" --discord-launch') } finally { $key.Dispose() }
                if ($owned) { $classes.DeleteSubKeyTree($protocol) }
            }
        } finally { $classes.Dispose() }
    }
    foreach ($p in @($runtime,$ui,$root)) {
        if ($p -and [IO.Directory]::Exists($p)) { Remove-Tree $p }
    }
    $uiParent = [IO.Path]::GetDirectoryName($ui)
    if ([IO.Directory]::Exists($uiParent) -and [IO.Directory]::GetFileSystemEntries($uiParent).Length -eq 0) {
        [IO.Directory]::Delete($uiParent, $false)
    }
    if ([IO.File]::Exists($exe)) {
        if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $exeHash) {
            throw 'The executable changed during uninstall. The replacement file was kept.'
        }
        [IO.File]::Delete($exe)
    }
    $registration = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Lacrima'
    $record = Get-ItemProperty -LiteralPath $registration -ErrorAction SilentlyContinue
    if ($record.DisplayIcon -eq $exe) {
        $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Lacrima.lnk'
        if ([IO.File]::Exists($shortcut) -and
            (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath -eq $exe) {
            [IO.File]::Delete($shortcut)
        }
        $backup = $exe + '.previous'
        if ([IO.File]::Exists($backup) -and [Diagnostics.FileVersionInfo]::GetVersionInfo($backup).ProductName -ceq 'Lacrima') {
            [IO.File]::Delete($backup)
        }
        Remove-Item -LiteralPath $registration -ErrorAction Stop
        $managed = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs\Lacrima'
        if ([IO.Path]::GetDirectoryName($exe) -eq $managed -and [IO.Directory]::GetFileSystemEntries($managed).Length -eq 0) {
            [IO.Directory]::Delete($managed, $false)
        }
    }
}

if ($MyInvocation.InvocationName -ne '.') {
    try { Remove-Lacrima } catch {
        Add-Type -AssemblyName System.Windows.Forms
        [void][Windows.Forms.MessageBox]::Show($_.Exception.Message, 'Lacrima could not finish uninstalling')
        exit 1
    }
}
