[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [switch] $Uninstall,
    [string] $ConfigPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$ProductState = Join-Path $env:APPDATA 'SpotiPop'
$ManifestPath = Join-Path $ProductState 'spicetify-install.json'
$ExtensionName = 'spotipop.js'

function Get-SpicetifyConfigPath {
    if ($script:ConfigPath) {
        return [IO.Path]::GetFullPath($script:ConfigPath)
    }

    $command = Get-Command 'spicetify' -ErrorAction SilentlyContinue
    if (-not $command) {
        throw 'Spicetify CLI was not found. Install Spicetify and run it once before installing the SpotiPop companion.'
    }

    $result = & $command.Source -c
    if ($LASTEXITCODE -ne 0 -or -not $result) {
        throw 'Spicetify could not report its configuration path.'
    }
    return [IO.Path]::GetFullPath(($result | Select-Object -Last 1).Trim())
}


function Set-SpotiPopExtension([string] $Content, [bool] $Enable) {
    $newline = if ($Content.Contains("`r`n")) { "`r`n" } else { "`n" }
    $hadFinalNewline = $Content.EndsWith("`n")
    $lines = [Collections.Generic.List[string]]::new()
    foreach ($line in ($Content -split "`r?`n")) { $lines.Add($line) }
    if ($hadFinalNewline -and $lines.Count -gt 0 -and $lines[$lines.Count - 1] -eq '') {
        $lines.RemoveAt($lines.Count - 1)
    }

    $sectionStart = -1
    $sectionEnd = $lines.Count
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^\s*\[([^\]]+)\]\s*(?:[;#].*)?$') {
            if ($sectionStart -ge 0) { $sectionEnd = $i; break }
            if ($Matches[1] -ieq 'AdditionalOptions') { $sectionStart = $i }
        }
    }

    if ($sectionStart -lt 0) {
        if ($Enable) {
            if ($lines.Count -gt 0 -and $lines[$lines.Count - 1] -ne '') { $lines.Add('') }
            $lines.Add('[AdditionalOptions]')
            $lines.Add("extensions = $ExtensionName")
        }
    } else {
        $extensionLine = -1
        for ($i = $sectionStart + 1; $i -lt $sectionEnd; $i++) {
            if ($lines[$i] -match '^\s*extensions\s*=\s*(.*?)\s*$') {
                $extensionLine = $i
                break
            }
        }

        if ($extensionLine -ge 0) {
            $prefix = ($lines[$extensionLine] -split '=', 2)[0] + '='
            $value = ($lines[$extensionLine] -split '=', 2)[1].Trim()
            $items = @($value -split '\|' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
            $items = @($items | Where-Object { $_ -ine $ExtensionName })
            if ($Enable) { $items += $ExtensionName }
            $lines[$extensionLine] = "$prefix $($items -join '|')"
        } elseif ($Enable) {
            $lines.Insert($sectionEnd, "extensions = $ExtensionName")
        }
    }

    $updated = [string]::Join($newline, $lines)
    if ($hadFinalNewline -or $Enable) { $updated += $newline }
    return $updated
}

function Write-Atomic([string] $Path, [string] $Content) {
    $temporary = Join-Path (Split-Path -Parent $Path) ('.' + [IO.Path]::GetRandomFileName())
    try {
        [IO.File]::WriteAllText($temporary, $Content, [Text.UTF8Encoding]::new($false))
        Move-Item -LiteralPath $temporary -Destination $Path -Force
    } finally {
        if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary -Force }
    }
}

function Invoke-SpicetifyApply {
    $command = Get-Command 'spicetify' -ErrorAction SilentlyContinue
    if (-not $command) { throw 'Spicetify CLI was not found while applying the companion.' }
    & $command.Source apply
    if ($LASTEXITCODE -ne 0) { throw 'Spicetify apply failed; restore the saved configuration and retry.' }
}

function Install-Companion {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param()
    $tokenPath = Join-Path $ProductState 'bridge-token'
    if (-not (Test-Path -LiteralPath $tokenPath -PathType Leaf)) {
        throw 'Start SpotiPop once to create its bridge token, then retry companion installation.'
    }
    $token = (Get-Content -LiteralPath $tokenPath -Raw).Trim()
    if ($token -notmatch '^[a-fA-F0-9]{32}$') { throw 'The SpotiPop bridge token is invalid; no Spotify files were changed.' }

    $config = Get-SpicetifyConfigPath
    if (-not (Test-Path -LiteralPath $config -PathType Leaf)) { throw "Spicetify configuration does not exist: $config" }
    $configDirectory = Split-Path -Parent $config
    $extensionDirectory = Join-Path $configDirectory 'Extensions'
    $extension = Join-Path $extensionDirectory $ExtensionName
    $template = Join-Path $PSScriptRoot 'spotipop.js'
    if (-not (Test-Path -LiteralPath $template -PathType Leaf)) { throw "Companion template is missing: $template" }

    $source = [IO.File]::ReadAllText($template)
    $marker = '__SPOTIPOP_TOKEN__'
    if ([regex]::Matches($source, [regex]::Escape($marker)).Count -ne 2) { throw 'Companion template token marker is missing or duplicated.' }
    $markerIndex = $source.IndexOf($marker, [StringComparison]::Ordinal)
    $configured = $source.Substring(0, $markerIndex) + $token + $source.Substring($markerIndex + $marker.Length)
    $configContent = [IO.File]::ReadAllText($config)
    $nextConfig = Set-SpotiPopExtension $configContent $true

    if (-not $PSCmdlet.ShouldProcess($extension, 'Install SpotiPop companion and update Spicetify extensions')) { return }

    $backupDirectory = Join-Path $ProductState ('backups\' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    New-Item -ItemType Directory -Path $backupDirectory -Force | Out-Null
    $configBackup = Join-Path $backupDirectory 'config-xpui.ini'
    Copy-Item -LiteralPath $config -Destination $configBackup
    $hadExtension = Test-Path -LiteralPath $extension -PathType Leaf
    $extensionBackup = Join-Path $backupDirectory $ExtensionName
    if ($hadExtension) { Copy-Item -LiteralPath $extension -Destination $extensionBackup }

    $manifest = [ordered]@{
        config = $config
        extension = $extension
        backupDirectory = $backupDirectory
        hadExtension = $hadExtension
        configBackup = $configBackup
        extensionBackup = if ($hadExtension) { $extensionBackup } else { $null }
    }

    try {
        New-Item -ItemType Directory -Path $extensionDirectory -Force | Out-Null
        Write-Atomic $extension $configured
        Write-Atomic $config $nextConfig
        Invoke-SpicetifyApply
        $manifest | ConvertTo-Json | Set-Content -LiteralPath $ManifestPath -Encoding utf8
        Write-Output "SpotiPop companion installed. Backup: $backupDirectory"
    } catch {
        Copy-Item -LiteralPath $configBackup -Destination $config -Force
        if ($hadExtension) { Copy-Item -LiteralPath $extensionBackup -Destination $extension -Force }
        elseif (Test-Path -LiteralPath $extension) { Remove-Item -LiteralPath $extension -Force }
        throw
    }
}

function Uninstall-Companion {
    [CmdletBinding(SupportsShouldProcess = $true)]
    param()
    if (-not (Test-Path -LiteralPath $ManifestPath -PathType Leaf)) {
        throw 'No SpotiPop companion installation record was found; nothing was changed.'
    }
    $manifest = Get-Content -LiteralPath $ManifestPath -Raw | ConvertFrom-Json
    $expectedConfig = Get-SpicetifyConfigPath
    $expectedExtension = Join-Path (Join-Path (Split-Path -Parent $expectedConfig) 'Extensions') $ExtensionName
    $expectedBackupRoot = [IO.Path]::GetFullPath((Join-Path $ProductState 'backups')).TrimEnd('\') + '\'
    $backupDirectory = if ($manifest.backupDirectory) { [IO.Path]::GetFullPath($manifest.backupDirectory) } else { '' }
    if ([IO.Path]::GetFullPath($manifest.config) -ine $expectedConfig -or
        [IO.Path]::GetFullPath($manifest.extension) -ine $expectedExtension -or
        -not $backupDirectory.StartsWith($expectedBackupRoot, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'The SpotiPop installation record is invalid; nothing was changed.'
    }
    $manifest.configBackup = Join-Path $backupDirectory 'config-xpui.ini'
    $manifest.extensionBackup = Join-Path $backupDirectory $ExtensionName
    if (-not (Test-Path -LiteralPath $manifest.config -PathType Leaf)) { throw 'The Spicetify config is missing; nothing was changed.' }
    if (-not (Test-Path -LiteralPath $manifest.backupDirectory -PathType Container) -or
        -not (Test-Path -LiteralPath $manifest.configBackup -PathType Leaf)) {
        throw 'The SpotiPop backup is incomplete; nothing was changed.'
    }
    if ($manifest.hadExtension -and -not (Test-Path -LiteralPath $manifest.extensionBackup -PathType Leaf)) {
        throw 'The previous SpotiPop extension backup is missing; nothing was changed.'
    }

    if (-not $PSCmdlet.ShouldProcess($manifest.extension, 'Remove SpotiPop companion and its Spicetify extension entry')) { return }
    $configContent = [IO.File]::ReadAllText($manifest.config)
    Write-Atomic $manifest.config (Set-SpotiPopExtension $configContent $false)
    if ($manifest.hadExtension -and (Test-Path -LiteralPath $manifest.extensionBackup -PathType Leaf)) {
        Copy-Item -LiteralPath $manifest.extensionBackup -Destination $manifest.extension -Force
    } elseif (Test-Path -LiteralPath $manifest.extension) {
        Remove-Item -LiteralPath $manifest.extension -Force
    }

    try {
        Invoke-SpicetifyApply
    } catch {
        Copy-Item -LiteralPath $manifest.configBackup -Destination $manifest.config -Force
        if ($manifest.hadExtension) { Copy-Item -LiteralPath $manifest.extensionBackup -Destination $manifest.extension -Force }
        elseif (Test-Path -LiteralPath $manifest.extension) { Remove-Item -LiteralPath $manifest.extension -Force }
        throw
    }
    Remove-Item -LiteralPath $ManifestPath -Force
    Write-Output 'SpotiPop companion uninstalled. Your other Spicetify extensions and settings were preserved.'
}

if ($MyInvocation.InvocationName -ne '.') {
    if (-not $env:APPDATA) { throw 'APPDATA is unavailable; this installer requires a Windows user profile.' }
    if ($Uninstall) { Uninstall-Companion } else { Install-Companion }
}
