$ErrorActionPreference = 'Stop'

$projectRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$outputDir = Join-Path $projectRoot 'tests\bin'
$qrCodePath = Join-Path $projectRoot 'installer-assets\wechat-qr.jpg'
$compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$uiAutomationClient = Join-Path $env:WINDIR 'Microsoft.NET\assembly\GAC_MSIL\UIAutomationClient\v4.0_4.0.0.0__31bf3856ad364e35\UIAutomationClient.dll'
$uiAutomationTypes = Join-Path $env:WINDIR 'Microsoft.NET\assembly\GAC_MSIL\UIAutomationTypes\v4.0_4.0.0.0__31bf3856ad364e35\UIAutomationTypes.dll'
$windowsBase = Join-Path $env:WINDIR 'Microsoft.NET\assembly\GAC_MSIL\WindowsBase\v4.0_4.0.0.0__31bf3856ad364e35\WindowsBase.dll'

if (-not (Test-Path -LiteralPath $uiAutomationClient) -or
    -not (Test-Path -LiteralPath $uiAutomationTypes) -or
    -not (Test-Path -LiteralPath $windowsBase)) {
    throw 'Missing Windows UI Automation build dependency.'
}

New-Item -ItemType Directory -Path $outputDir -Force | Out-Null

& $compiler /nologo /target:exe /optimize+ /platform:anycpu `
    "/out:$outputDir\ResetRadarTests.exe" `
    "/resource:$qrCodePath,CodexUsageOverlay.WeChatQr.jpg" `
    /reference:System.dll `
    /reference:System.Core.dll `
    /reference:System.Drawing.dll `
    /reference:System.Web.Extensions.dll `
    /reference:System.Windows.Forms.dll `
    "/reference:$uiAutomationClient" `
    "/reference:$uiAutomationTypes" `
    "/reference:$windowsBase" `
    (Join-Path $projectRoot 'UiRendering.cs') `
    (Join-Path $projectRoot 'UpdateMenuVisuals.cs') `
    (Join-Path $projectRoot 'OverlayInteraction.cs') `
    (Join-Path $projectRoot 'OutsideClickMonitor.cs') `
    (Join-Path $projectRoot 'UsageData.cs') `
    (Join-Path $projectRoot 'ResetCreditExpiry.cs') `
    (Join-Path $projectRoot 'NativeAnalyticsService.cs') `
    (Join-Path $projectRoot 'UsageTrustPolicy.cs') `
    (Join-Path $projectRoot 'CodexAppServerClient.cs') `
    (Join-Path $projectRoot 'GitHubReleaseUpdateService.cs') `
    (Join-Path $projectRoot 'GitHubRequestProxy.cs') `
    (Join-Path $projectRoot 'ReleaseInstallerDownload.cs') `
    (Join-Path $projectRoot 'MsixUpdater\Models.cs') `
    (Join-Path $projectRoot 'MsixUpdater\Util.cs') `
    (Join-Path $projectRoot 'MsixUpdater\PackageCleanup.cs') `
    (Join-Path $projectRoot 'FirstRunGuideForm.cs') `
    (Join-Path $projectRoot 'OverlaySettings.cs') `
    (Join-Path $projectRoot 'OverlayMemoryRecovery.cs') `
    (Join-Path $projectRoot 'ResetRadarService.cs') `
    (Join-Path $projectRoot 'CodexConversationSurfaceMonitor.cs') `
    (Join-Path $projectRoot 'CodexContextSignal.cs') `
    (Join-Path $projectRoot 'CodexThreadContextMonitor.cs') `
    (Join-Path $projectRoot 'CodexTurnTimingReader.cs') `
    (Join-Path $projectRoot 'CodexRolloutTailReader.cs') `
    (Join-Path $projectRoot 'CodexTaskStatusMonitor.cs') `
    (Join-Path $projectRoot 'tests\RenderingCompatibilityTests.cs') `
    (Join-Path $projectRoot 'tests\UpdateMenuVisualsTests.cs') `
    (Join-Path $projectRoot 'tests\OverlayInteractionTests.cs') `
    (Join-Path $projectRoot 'tests\UsageTrustPolicyTests.cs') `
    (Join-Path $projectRoot 'tests\UsageDisplayTextTests.cs') `
    (Join-Path $projectRoot 'tests\GitHubReleaseUpdateTests.cs') `
    (Join-Path $projectRoot 'tests\GitHubRequestProxyTests.cs') `
    (Join-Path $projectRoot 'tests\ReleaseInstallerDownloadTests.cs') `
    (Join-Path $projectRoot 'tests\ReleaseInstallerFallbackTests.cs') `
    (Join-Path $projectRoot 'tests\ReleaseInstallerHttpTests.cs') `
    (Join-Path $projectRoot 'tests\MsixUpdaterTests.cs') `
    (Join-Path $projectRoot 'tests\OverlaySettingsTests.cs') `
    (Join-Path $projectRoot 'tests\NativeAnalyticsTests.cs') `
    (Join-Path $projectRoot 'tests\ResetCreditExpiryTests.cs') `
    (Join-Path $projectRoot 'tests\CodexContextSignalTests.cs') `
    (Join-Path $projectRoot 'tests\CodexThreadContextTests.cs') `
    (Join-Path $projectRoot 'tests\MemoryCacheTests.cs') `
    (Join-Path $projectRoot 'tests\PackageCleanupTests.cs') `
    (Join-Path $projectRoot 'tests\OverlayMemoryRecoveryTests.cs') `
    (Join-Path $projectRoot 'tests\CodexTurnTimingTests.cs') `
    (Join-Path $projectRoot 'tests\CodexRolloutTailReaderTests.cs') `
    (Join-Path $projectRoot 'tests\ConversationProbeTests.cs') `
    (Join-Path $projectRoot 'tests\ResetRadarTests.cs')


if ($LASTEXITCODE -ne 0) {
    throw "Test build failed with exit code $LASTEXITCODE"
}

& (Join-Path $outputDir 'ResetRadarTests.exe')
if ($LASTEXITCODE -ne 0) {
    throw "Tests failed with exit code $LASTEXITCODE"
}

# The blocked-finalizer fixture must run in its own process.
& $compiler /nologo /target:exe /optimize+ /platform:anycpu `
    "/out:$outputDir\MemoryRecoveryProcessTests.exe" `
    (Join-Path $projectRoot 'OverlayMemoryRecovery.cs') `
    (Join-Path $projectRoot 'tests\MemoryRecoveryProcessTests.cs')
if ($LASTEXITCODE -ne 0) { throw 'Memory recovery test build failed' }
& (Join-Path $outputDir 'MemoryRecoveryProcessTests.exe')
if ($LASTEXITCODE -ne 0) { throw 'Memory recovery process tests failed' }

# Exercise the built updater's batch scheduler and both actual WinForms views.
& (Join-Path $projectRoot 'build.ps1')
if ($LASTEXITCODE -ne 0) { throw 'Updater build failed' }
& $compiler /nologo /target:exe /optimize+ /platform:anycpu `
    "/out:$outputDir\BatchUpdaterTests.exe" (Join-Path $projectRoot 'tests\BatchUpdaterTests.cs')
if ($LASTEXITCODE -ne 0) { throw 'Batch updater test build failed' }
& (Join-Path $outputDir 'BatchUpdaterTests.exe') (Join-Path $projectRoot 'bin\CodexUsageOverlay.exe')
if ($LASTEXITCODE -ne 0) { throw 'Batch updater tests failed' }
& $compiler /nologo /target:exe /optimize+ /platform:anycpu /reference:System.Windows.Forms.dll /reference:System.Drawing.dll `
    "/out:$outputDir\BatchUpdaterUiTests.exe" (Join-Path $projectRoot 'tests\BatchUpdaterUiTests.cs')
if ($LASTEXITCODE -ne 0) { throw 'Batch updater UI test build failed' }
& (Join-Path $outputDir 'BatchUpdaterUiTests.exe') (Join-Path $projectRoot 'bin\CodexUsageOverlay.exe')
if ($LASTEXITCODE -ne 0) { throw 'Batch updater UI tests failed' }
& $compiler /nologo /target:exe /optimize+ /platform:anycpu /reference:System.Windows.Forms.dll `
    "/out:$outputDir\BatchSelectionPersistenceTests.exe" (Join-Path $projectRoot 'tests\BatchSelectionPersistenceTests.cs')
if ($LASTEXITCODE -ne 0) { throw 'Selection persistence test build failed' }
$selectionFixture = Join-Path ([IO.Path]::GetTempPath()) ('codex-selection-' + [Guid]::NewGuid().ToString('N'))
& (Join-Path $outputDir 'BatchSelectionPersistenceTests.exe') (Join-Path $projectRoot 'bin\CodexUsageOverlay.exe') $selectionFixture 'write'
if ($LASTEXITCODE -ne 0) { throw 'Selection persistence write failed' }
& (Join-Path $outputDir 'BatchSelectionPersistenceTests.exe') (Join-Path $projectRoot 'bin\CodexUsageOverlay.exe') $selectionFixture 'read'
if ($LASTEXITCODE -ne 0) { throw 'Selection persistence restart failed' }
& $compiler /nologo /target:exe /optimize+ /platform:anycpu `
    "/out:$outputDir\ProductProxyRoutingTests.exe" (Join-Path $projectRoot 'tests\ProductProxyRoutingTests.cs')
if ($LASTEXITCODE -ne 0) { throw 'Proxy routing test build failed' }
& (Join-Path $outputDir 'ProductProxyRoutingTests.exe') (Join-Path $projectRoot 'bin\CodexUsageOverlay.exe')
if ($LASTEXITCODE -ne 0) { throw 'Proxy routing tests failed' }
& $compiler /nologo /target:exe /optimize+ /platform:anycpu /reference:System.Windows.Forms.dll /reference:System.Drawing.dll `
    "/out:$outputDir\BitwardenDownloadUiTests.exe" (Join-Path $projectRoot 'tests\BitwardenDownloadUiTests.cs')
if ($LASTEXITCODE -ne 0) { throw 'Product identity and UI test build failed' }
& (Join-Path $outputDir 'BitwardenDownloadUiTests.exe') (Join-Path $projectRoot 'bin\CodexUsageOverlay.exe')
if ($LASTEXITCODE -ne 0) { throw 'Product identity and UI tests failed' }
