using System;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Threading;

namespace Blues19.CodexInstaller
{
    // Official MSIX identity is different from the Microsoft Store identity.
    public static class ClaudeOfficialPackage
    {
        private const string Publisher = "CN=\"Anthropic, PBC\", O=\"Anthropic, PBC\", L=San Francisco, S=California, C=US, SERIALNUMBER=4860621, OID.2.5.4.15=Private Organization, OID.1.3.6.1.4.1.311.60.2.1.2=Delaware, OID.1.3.6.1.4.1.311.60.2.1.3=US";
        private const string VerifyScript = @"
$ErrorActionPreference='Stop'
try {
  $s=Get-AuthenticodeSignature -LiteralPath $env:CODEX_CLAUDE_VERIFY_PATH
  if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -cne $env:CODEX_CLAUDE_PUBLISHER) { exit 11 }
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $z=[IO.Compression.ZipFile]::OpenRead($env:CODEX_CLAUDE_VERIFY_PATH)
  try {
    $entry=$z.GetEntry('AppxManifest.xml')
    if ($null -eq $entry -or $entry.Length -gt 1048576) { exit 12 }
    $settings=New-Object System.Xml.XmlReaderSettings
    $settings.DtdProcessing=[System.Xml.DtdProcessing]::Prohibit
    $reader=[System.Xml.XmlReader]::Create($entry.Open(),$settings)
    try { $doc=New-Object System.Xml.XmlDocument; $doc.XmlResolver=$null; $doc.Load($reader) } finally { $reader.Dispose() }
    $id=$doc.SelectSingleNode('/*[local-name()=""Package""]/*[local-name()=""Identity""]')
    $version=$null
    if ($null -eq $id -or $id.GetAttribute('Name') -cne 'Claude' -or
        $id.GetAttribute('Publisher') -cne $env:CODEX_CLAUDE_PUBLISHER -or
        $id.GetAttribute('ProcessorArchitecture') -cne $env:CODEX_CLAUDE_ARCH -or
        -not [Version]::TryParse($id.GetAttribute('Version'),[ref]$version)) { exit 13 }
    if ($env:CODEX_CLAUDE_CHECK_CONFLICT -eq 'true' -and @(Get-AppxPackage -Name 'AnthropicPBC.Claude').Count -gt 0) { exit 14 }
    Write-Output $version.ToString()
  } finally { $z.Dispose() }
} catch { [Console]::Error.WriteLine($_.Exception.Message); exit 15 }
";

        public static string Verify(string path, string architecture, CancellationToken token)
        {
            return Verify(path, architecture, token, true);
        }

        public static string Verify(string path, string architecture, CancellationToken token, bool checkConflict)
        {
            token.ThrowIfCancellationRequested();
            var start = new ProcessStartInfo(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System),
                @"WindowsPowerShell\v1.0\powershell.exe"), "-NoProfile -NonInteractive -EncodedCommand " +
                Convert.ToBase64String(Encoding.Unicode.GetBytes(VerifyScript)));
            start.UseShellExecute = false; start.CreateNoWindow = true;
            start.RedirectStandardOutput = true; start.RedirectStandardError = true;
            start.EnvironmentVariables["CODEX_CLAUDE_VERIFY_PATH"] = Path.GetFullPath(path);
            start.EnvironmentVariables["CODEX_CLAUDE_PUBLISHER"] = Publisher;
            start.EnvironmentVariables["CODEX_CLAUDE_ARCH"] = architecture;
            start.EnvironmentVariables["CODEX_CLAUDE_CHECK_CONFLICT"] = checkConflict ? "true" : "false";
            start.EnvironmentVariables["PSModulePath"] = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), @"WindowsPowerShell\v1.0\Modules");
            using (Process p = Process.Start(start))
            {
                using (token.Register(delegate { try { if (!p.HasExited) p.Kill(); } catch { } }))
                {
                    if (!p.WaitForExit(60000)) { try { p.Kill(); } catch { } throw new IOException("Claude 安装包签名验证超时。"); }
                    token.ThrowIfCancellationRequested();
                    string version = p.StandardOutput.ReadToEnd().Trim();
                    string diagnostic = p.StandardError.ReadToEnd().Trim();
                    if (p.ExitCode == 14) throw new InvalidOperationException("检测到 Claude 商店版。官网版与商店版不能原位互更，请先选择保留哪一个版本。");
                    Version parsed;
                    if (p.ExitCode != 0 || !Version.TryParse(version, out parsed))
                        throw new InvalidDataException("Claude 安装包签名、发布者或包身份验证失败，已停止安装。（代码 " + p.ExitCode + "）" + diagnostic);
                    return parsed.ToString();
                }
            }
        }
    }
}
