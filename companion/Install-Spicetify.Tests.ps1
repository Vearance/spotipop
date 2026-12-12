$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Install-Spicetify.ps1')

function Assert-Equal([string] $Expected, [string] $Actual, [string] $Scenario) {
    if ($Expected -cne $Actual) {
        throw "$Scenario`nExpected: [$Expected]`nActual:   [$Actual]"
    }
}

$original = @'
[Setting]
spotify_path = C:\Spotify\Apps

[AdditionalOptions]
extensions = marketplace.js|other.js

[Preprocesses]
disable_sentry = 1
'@ -replace "`n", "`r`n"
$installed = Set-SpotiPopExtension $original $true
if (-not $installed.Contains('extensions = marketplace.js|other.js|spotipop.js')) {
    throw 'Install must retain existing extension entries and append only SpotiPop.'
}
if (-not $installed.Contains('spotify_path = C:\Spotify\Apps') -or -not $installed.Contains('disable_sentry = 1')) {
    throw 'Install must preserve unrelated Spicetify settings.'
}
Assert-Equal $installed (Set-SpotiPopExtension $installed $true) 'Installing twice should not duplicate SpotiPop.'
$removed = Set-SpotiPopExtension $installed $false
if (-not $removed.Contains('extensions = marketplace.js|other.js') -or $removed.Contains('spotipop.js')) {
    throw 'Uninstall should remove only SpotiPop from the extensions list.'
}
if (-not $removed.Contains('spotify_path = C:\Spotify\Apps') -or -not $removed.Contains('disable_sentry = 1')) {
    throw 'Uninstall must preserve unrelated Spicetify settings.'
}

$withoutOptions = "[Setting]`r`nspotify_path = C:\Spotify\Apps`r`n"
$withOptions = Set-SpotiPopExtension $withoutOptions $true
if (-not $withOptions.Contains('[AdditionalOptions]')) { throw 'Install should add the missing Spicetify options section.' }
if (-not $withOptions.Contains('extensions = spotipop.js')) { throw 'Install should add the extension entry.' }

$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('spotipop-install-test-' + [guid]::NewGuid().ToString('N'))
$oldPath = $env:PATH
$oldAppData = $env:APPDATA
$oldProductState = $script:ProductState
$oldManifestPath = $script:ManifestPath
$oldConfigPath = $script:ConfigPath
try {
    $appData = Join-Path $testRoot 'AppData'
    $configDirectory = Join-Path $testRoot 'Spicetify'
    $extensionDirectory = Join-Path $configDirectory 'Extensions'
    $fakeBin = Join-Path $testRoot 'bin'
    New-Item -ItemType Directory -Path $appData, $extensionDirectory, $fakeBin -Force | Out-Null
    $script:ProductState = Join-Path $appData 'SpotiPop'
    New-Item -ItemType Directory -Path $script:ProductState -Force | Out-Null
    $script:ManifestPath = Join-Path $script:ProductState 'spicetify-install.json'
    $script:ConfigPath = Join-Path $configDirectory 'config-xpui.ini'
    $env:APPDATA = $appData
    $env:PATH = $fakeBin + ';' + $oldPath

    $token = '0123456789abcdef0123456789abcdef'
    [IO.File]::WriteAllText((Join-Path $script:ProductState 'bridge-token'), $token)
    [IO.File]::WriteAllText($script:ConfigPath, $original)
    $priorExtension = '// user extension that SpotiPop must restore'
    $extensionPath = Join-Path $extensionDirectory 'spotipop.js'
    [IO.File]::WriteAllText($extensionPath, $priorExtension)
    [IO.File]::WriteAllText((Join-Path $fakeBin 'spicetify.cmd'), "@echo off`r`nif `"%1`"==`"apply`" if `"%SPOTIPOP_FAIL_APPLY%`"==`"1`" exit /b 1`r`nif `"%1`"==`"apply`" exit /b 0`r`nexit /b 2`r`n")

    Install-Companion
    $installedSource = [IO.File]::ReadAllText($extensionPath)
    if (-not $installedSource.Contains("const token = '$token';") -or [regex]::Matches($installedSource, '__SPOTIPOP_TOKEN__').Count -ne 1) {
        throw 'Installer must inject the per-user bridge token and retain its unconfigured-template guard.'
    }
    $installedConfig = [IO.File]::ReadAllText($script:ConfigPath)
    if (-not $installedConfig.Contains('extensions = marketplace.js|other.js|spotipop.js')) {
        throw 'Installer must preserve and extend the existing Spicetify extension list.'
    }
    if (-not (Test-Path -LiteralPath $script:ManifestPath -PathType Leaf)) {
        throw 'Installer must save uninstall metadata after successful apply.'
    }

    Uninstall-Companion
    $uninstalledConfig = [IO.File]::ReadAllText($script:ConfigPath)
    if (-not $uninstalledConfig.Contains('extensions = marketplace.js|other.js')) {
        throw 'Uninstall must remove only the SpotiPop extension entry.'
    }
    Assert-Equal $priorExtension ([IO.File]::ReadAllText($extensionPath)) 'Uninstall must restore a pre-existing SpotiPop extension file.'
    if (Test-Path -LiteralPath $script:ManifestPath) { throw 'Uninstall must clear its active installation record.' }

    $env:SPOTIPOP_FAIL_APPLY = '1'
    $failedAsExpected = $false
    try { Install-Companion } catch { $failedAsExpected = $true }
    if (-not $failedAsExpected) { throw 'An unsuccessful Spicetify apply must fail the installation.' }
    $restoredConfig = [IO.File]::ReadAllText($script:ConfigPath)
    if (-not $restoredConfig.Contains('extensions = marketplace.js|other.js') -or
        $restoredConfig.Contains('spotipop.js') -or
        -not $restoredConfig.Contains('spotify_path = C:\Spotify\Apps') -or
        -not $restoredConfig.Contains('disable_sentry = 1')) {
        throw 'A failed apply must restore the previous Spicetify config and preserve unrelated settings.'
    }
    Assert-Equal $priorExtension ([IO.File]::ReadAllText($extensionPath)) 'A failed apply must restore the previous extension file.'
    if (Test-Path -LiteralPath $script:ManifestPath) { throw 'A failed apply must not save an active installation record.' }

    $beforeUnsafeUninstallConfig = [IO.File]::ReadAllText($script:ConfigPath)
    $beforeUnsafeUninstallExtension = [IO.File]::ReadAllText($extensionPath)
    $outsideBackup = Join-Path $testRoot 'outside-backup'
    $unsafeManifest = [ordered]@{
        config = $script:ConfigPath
        extension = $extensionPath
        backupDirectory = $outsideBackup
        hadExtension = $false
    } | ConvertTo-Json
    [IO.File]::WriteAllText($script:ManifestPath, $unsafeManifest)
    $unsafeManifestRejected = $false
    try { Uninstall-Companion } catch { $unsafeManifestRejected = $true }
    if (-not $unsafeManifestRejected) { throw 'Uninstall must reject backup paths outside SpotiPop app data.' }
    Assert-Equal $beforeUnsafeUninstallConfig ([IO.File]::ReadAllText($script:ConfigPath)) 'Rejected manifest must not modify the Spicetify config.'
    Assert-Equal $beforeUnsafeUninstallExtension ([IO.File]::ReadAllText($extensionPath)) 'Rejected manifest must not modify the extension.'
    if (-not (Test-Path -LiteralPath $script:ManifestPath -PathType Leaf)) { throw 'Rejected manifest must remain available for diagnosis.' }
} finally {
    Remove-Item Env:\SPOTIPOP_FAIL_APPLY -ErrorAction SilentlyContinue
    $env:PATH = $oldPath
    $env:APPDATA = $oldAppData
    $script:ProductState = $oldProductState
    $script:ManifestPath = $oldManifestPath
    $script:ConfigPath = $oldConfigPath
    if (Test-Path -LiteralPath $testRoot) { Remove-Item -LiteralPath $testRoot -Recurse -Force }
}

Write-Output 'SpotiPop companion installer tests passed.'
