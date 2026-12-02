# Install and uninstall only the GPUI validation package on the CI runner.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$metadata = cargo metadata --manifest-path (Join-Path $root 'Cargo.toml') --no-deps --format-version 1 --locked
if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed ($LASTEXITCODE)." }
$desktop = ($metadata | ConvertFrom-Json).packages | Where-Object { $_.name -eq 'rhythm-desktop' }
$identifier = $desktop.metadata.rhythm.identifier
$product = $desktop.metadata.rhythm.'product-name'
if ($identifier -cne 'io.github.hiyabye.rhythm.gpui.validation' -or $product -cne 'Rhythm GPUI') {
    throw 'The CI install check requires the GPUI validation identifier and product name.'
}

$installer = Join-Path $root "target\release\distribution\$($product)_$($desktop.version)_x64-setup.exe"
$installDir = Join-Path $env:LOCALAPPDATA "Programs\$product"
$uninstaller = Join-Path $installDir 'uninstall.exe'
$stagedLlama = Join-Path $root 'src-tauri\binaries\llama'
$stagedVc = Join-Path $root 'src-tauri\binaries\vc-runtime'
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$product"
$manufacturerKey = "HKCU:\Software\github\$product"
$aumidKey = "HKCU:\Software\Classes\AppUserModelId\$identifier"
$protocolKey = "HKCU:\Software\Classes\rhythm-win.$identifier"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$product.lnk"
foreach ($path in @($installDir, $uninstallKey, $aumidKey, $protocolKey, $shortcut)) {
    if (Test-Path -LiteralPath $path) { throw "Expected a fresh validation installation, but found $path." }
}
if (Get-ItemPropertyValue -LiteralPath $manufacturerKey -Name '(default)' -ErrorAction SilentlyContinue) {
    throw "A previous validation install path exists under $manufacturerKey."
}

$problems = [System.Collections.Generic.List[string]]::new()
$install = Start-Process -FilePath $installer -ArgumentList '/S' -Wait -PassThru
if ($install.ExitCode -ne 0) { $problems.Add("Installer exited with $($install.ExitCode).") }

$files = @('rhythm.exe', 'uninstall.exe', 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll',
    'licenses\Rhythm-GPL-3.0.txt', 'llama\cpu\llama-server.exe')
$files += Get-ChildItem -LiteralPath $stagedLlama -File -Recurse | ForEach-Object {
    'llama\' + $_.FullName.Substring($stagedLlama.Length + 1)
}
$files += Get-ChildItem -LiteralPath (Join-Path $root 'assets\licenses') -File | ForEach-Object {
    'licenses\' + $_.Name
}
foreach ($file in ($files | Sort-Object -Unique)) {
    if (-not (Test-Path -LiteralPath (Join-Path $installDir $file) -PathType Leaf)) {
        $problems.Add("Installed file is missing: $file")
    }
}

if (Test-Path -LiteralPath $installDir -PathType Container) {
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
    foreach ($problem in $report.errors) { $problems.Add($problem) }
    if ((Get-ItemPropertyValue -LiteralPath $manufacturerKey -Name '(default)' -ErrorAction SilentlyContinue) -ine $installDir) {
        $problems.Add('The manufacturer key does not point to the installed app.')
    }

    $app = Join-Path $installDir 'rhythm.exe'
    if (Test-Path -LiteralPath $app -PathType Leaf) {
        try {
            # Index -1 counts icon groups embedded in the PE without loading a fallback icon.
            Add-Type -Namespace Rhythm -Name InstallerIcon -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("shell32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern uint ExtractIconEx(string path, int index, System.IntPtr large, System.IntPtr small, uint count);
'@
            $icons = [Rhythm.InstallerIcon]::ExtractIconEx($app, -1, [IntPtr]::Zero, [IntPtr]::Zero, 0)
            if ($icons -eq 0 -or $icons -eq [uint32]::MaxValue) {
                $problems.Add('rhythm.exe has no embedded icon.')
            }
            $versionInfo = (Get-Item -LiteralPath $app).VersionInfo
            if ($versionInfo.ProductName -cne $product -or $versionInfo.FileDescription -cne $product) {
                $problems.Add('rhythm.exe VERSIONINFO lacks the expected product name or file description.')
            }
        } catch {
            $problems.Add("Could not inspect the executable resources: $($_.Exception.Message)")
        }
    }
}

if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
    $profile = Join-Path $env:LOCALAPPDATA $identifier
    $marker = Join-Path $profile ("ci-install-" + [guid]::NewGuid() + '.txt')
    New-Item -Path $profile -ItemType Directory -Force | Out-Null
    Set-Content -LiteralPath $marker -Value 'Preserved by uninstall'
    $uninstall = Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait -PassThru
    if ($uninstall.ExitCode -ne 0) { $problems.Add("Uninstaller exited with $($uninstall.ExitCode).") }
    foreach ($path in @($installDir, $uninstallKey, $protocolKey, $shortcut)) {
        if (Test-Path -LiteralPath $path) { $problems.Add("Left behind by uninstall: $path") }
    }
    $aumid = Get-ItemProperty -LiteralPath $aumidKey -ErrorAction SilentlyContinue
    if ($null -ne $aumid.RhythmInstallPath -or $null -ne $aumid.DisplayName) {
        $problems.Add("AUMID values were left behind under $aumidKey.")
    }
    if (-not (Test-Path -LiteralPath $marker -PathType Leaf) -or
        (Get-Content -LiteralPath $marker -Raw).Trim() -cne 'Preserved by uninstall') {
        $problems.Add('Uninstall did not preserve the validation profile marker.')
    }
}

if ($problems.Count) { throw ("Validation install/uninstall problems:" + [Environment]::NewLine + ($problems -join [Environment]::NewLine)) }
Write-Output 'The validation installer registered the app and uninstalled it while preserving its profile.'
