# Install and uninstall only the validation package on the CI runner. CI
# builds it with RHYTHM_VALIDATION_BUILD=1; a release build without the switch
# would be the production app.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$metadata = cargo metadata --manifest-path (Join-Path $root 'Cargo.toml') --no-deps --format-version 1 --locked
if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed ($LASTEXITCODE)." }
$desktop = ($metadata | ConvertFrom-Json).packages | Where-Object { $_.name -eq 'rhythm' }
$identifier = $desktop.metadata.rhythm.validation.identifier
$product = $desktop.metadata.rhythm.validation.'product-name'
if ($identifier -cne 'io.github.hiyabye.rhythm.gpui.validation' -or $product -cne 'Rhythm Validation') {
    throw 'The CI install check requires the validation identifier and product name.'
}

$installer = Join-Path $root "target\release\distribution\$($product)_$($desktop.version)_x64-setup.exe"
$installDir = Join-Path $env:LOCALAPPDATA "Programs\$product"
$uninstaller = Join-Path $installDir 'uninstall.exe'
$stagedLlama = Join-Path $root 'apps\desktop\binaries\llama'
$stagedVc = Join-Path $root 'apps\desktop\binaries\vc-runtime'
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$product"
$manufacturerKey = "HKCU:\Software\github\$product"
$aumidKey = "HKCU:\Software\Classes\AppUserModelId\$identifier"
$protocolKey = "HKCU:\Software\Classes\rhythm-win.$identifier"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$product.lnk"
$desktopShortcut = Join-Path ([Environment]::GetFolderPath('Desktop')) "$product.lnk"
# The uninstaller removes this value but keeps the key, as every release has. On an
# existing key, Get-ItemPropertyValue throws for a missing value even with
# -ErrorAction SilentlyContinue, so read it through Get-ItemProperty.
function Get-InstallPath {
    (Get-ItemProperty -LiteralPath $manufacturerKey -ErrorAction SilentlyContinue).'(default)'
}
foreach ($path in @($installDir, $uninstallKey, $aumidKey, $protocolKey, $shortcut, $desktopShortcut)) {
    if (Test-Path -LiteralPath $path) { throw "Expected a fresh validation installation, but found $path." }
}
if (Get-InstallPath) {
    throw "A previous validation install path exists under $manufacturerKey."
}

$problems = [System.Collections.Generic.List[string]]::new()
$files = @('rhythm.exe', 'uninstall.exe', 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll',
    'licenses\Rhythm-GPL-3.0.txt', 'llama\cpu\llama-server.exe')
$files += Get-ChildItem -LiteralPath $stagedLlama -File -Recurse | ForEach-Object {
    'llama\' + $_.FullName.Substring($stagedLlama.Length + 1)
}
# The notices the installer bundles, not every file of assets/licenses (some are Linux-only).
$licensesModule = [Uri]::new((Join-Path $PSScriptRoot 'licenses.mjs')).AbsoluteUri
$licenseNames = @(node --input-type=module -e 'const { windowsLicenses } = await import(process.argv[1]); for (const name of windowsLicenses.keys()) console.log(name);' $licensesModule)
if ($LASTEXITCODE -ne 0) { throw "Could not read the Windows license list ($LASTEXITCODE)." }
if ($licenseNames -cnotcontains 'Rhythm-GPL-3.0.txt') { throw 'The Windows license list is empty or lacks the app license.' }
$files += $licenseNames | ForEach-Object { 'licenses\' + $_ }
$files = $files | Sort-Object -Unique

function Test-Installation([string] $stage) {
    foreach ($file in $files) {
        if (-not (Test-Path -LiteralPath (Join-Path $installDir $file) -PathType Leaf)) {
            $problems.Add("${stage}: installed file is missing: $file")
        }
    }
    if (-not (Test-Path -LiteralPath $installDir -PathType Container)) { return }

    # Also checks the uninstall key, protocol command, AUMID ownership and
    # Start Menu shortcut target, AUMID and toast activator CLSID.
    $verify = @{
        InstallDir = $installDir
        ProductName = $product
        Identifier = $identifier
        ExpectedVersion = $desktop.version
        ExpectedVcRuntimeDir = $stagedVc
    }
    $inspection = & "$PSScriptRoot\verify-windows-install.ps1" @verify
    $report = ($inspection -join [Environment]::NewLine) | ConvertFrom-Json
    foreach ($problem in $report.errors) { $problems.Add("${stage}: $problem") }
    if ((Get-InstallPath) -ine $installDir) {
        $problems.Add("${stage}: the manufacturer key does not point to the installed app.")
    }

    $app = Join-Path $installDir 'rhythm.exe'
    if (Test-Path -LiteralPath $app -PathType Leaf) {
        try {
            # Index -1 counts icon groups embedded in the PE without loading a fallback icon.
            if (-not ('Rhythm.InstallerIcon' -as [type])) {
                Add-Type -Namespace Rhythm -Name InstallerIcon -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("shell32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern uint ExtractIconEx(string path, int index, System.IntPtr large, System.IntPtr small, uint count);
'@
            }
            $icons = [Rhythm.InstallerIcon]::ExtractIconEx($app, -1, [IntPtr]::Zero, [IntPtr]::Zero, 0)
            if ($icons -eq 0 -or $icons -eq [uint32]::MaxValue) {
                $problems.Add("${stage}: rhythm.exe has no embedded icon.")
            }
            $versionInfo = (Get-Item -LiteralPath $app).VersionInfo
            if ($versionInfo.ProductName -cne $product -or $versionInfo.FileDescription -cne $product) {
                $problems.Add("${stage}: rhythm.exe VERSIONINFO lacks the expected product name or file description.")
            }
        } catch {
            $problems.Add("${stage}: could not inspect the executable resources: $($_.Exception.Message)")
        }
    }
}

try {
    $install = Start-Process -FilePath $installer -ArgumentList '/S' -Wait -PassThru
    if ($install.ExitCode -ne 0) { $problems.Add("Installer exited with $($install.ExitCode).") }
    Test-Installation 'install'

    # The passive update path that in-app updates use, without /R so the app
    # does not start.
    $update = Start-Process -FilePath $installer -ArgumentList '/P /UPDATE' -Wait -PassThru
    if ($update.ExitCode -ne 0) { $problems.Add("Passive update exited with $($update.ExitCode).") }
    Test-Installation 'passive update'
} catch {
    $problems.Add("Install check failed: $($_.Exception.Message)")
} finally {
    try {
        if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
            $appProfile = Join-Path $env:LOCALAPPDATA $identifier
            $marker = Join-Path $appProfile ("ci-install-" + [guid]::NewGuid() + '.txt')
            New-Item -Path $appProfile -ItemType Directory -Force | Out-Null
            Set-Content -LiteralPath $marker -Value 'Preserved by uninstall'
            # Without _?= the uninstaller copies itself to %TEMP% and the exit code is
            # the stub's. In place it cannot delete itself or its directory; remove
            # them afterwards, as PageLeaveReinstall does. _?= must come last, unquoted.
            $uninstall = Start-Process -FilePath $uninstaller -ArgumentList "/S _?=$installDir" -Wait -PassThru
            if ($uninstall.ExitCode -ne 0) {
                $problems.Add("Uninstaller exited with $($uninstall.ExitCode).")
            } else {
                $left = @(Get-ChildItem -LiteralPath $installDir -Force -Recurse | ForEach-Object {
                    $_.FullName.Substring($installDir.Length + 1)
                })
                if ($left.Count -ne 1 -or $left[0] -cne 'uninstall.exe') {
                    $problems.Add("Uninstall left files besides uninstall.exe: $($left -join ', ')")
                } else {
                    Remove-Item -LiteralPath $uninstaller
                    Remove-Item -LiteralPath $installDir
                }
            }
            foreach ($path in @($installDir, $uninstallKey, $protocolKey, $shortcut, $desktopShortcut)) {
                if (Test-Path -LiteralPath $path) { $problems.Add("Left behind by uninstall: $path") }
            }
            # The uninstaller removes only its saved install path; the key itself may stay.
            if ($null -ne (Get-InstallPath)) {
                $problems.Add("The install path under $manufacturerKey was left behind by uninstall.")
            }
            $aumid = Get-ItemProperty -LiteralPath $aumidKey -ErrorAction SilentlyContinue
            if ($null -ne $aumid.RhythmInstallPath -or $null -ne $aumid.DisplayName) {
                $problems.Add("AUMID values were left behind under $aumidKey.")
            }
            if (-not (Test-Path -LiteralPath $marker -PathType Leaf) -or
                (Get-Content -LiteralPath $marker -Raw).Trim() -cne 'Preserved by uninstall') {
                $problems.Add('Uninstall did not preserve the validation profile marker.')
            }
        } else {
            $problems.Add("The uninstaller is missing: $uninstaller")
        }
    } catch {
        $problems.Add("Uninstall check failed: $($_.Exception.Message)")
    }
}

if ($problems.Count) { throw ("Validation install/uninstall problems:" + [Environment]::NewLine + ($problems -join [Environment]::NewLine)) }
Write-Output 'The validation installer registered the app, survived a passive update and uninstalled it while preserving its profile.'
