using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Forms;

namespace Blues19.CodexInstaller
{
    // Each product owns its metadata, destination, progress and cleanup record.
    internal sealed class BatchUpdater
    {
        internal static readonly string[] Names = { "Codex", "Claude 官网版", "Claude 商店版", "Bitwarden" };
        private readonly Logger log;
        private readonly Action<int, string, string, string> report;
        private readonly Func<string, InUseDecision> inUseDecision;
        private readonly PackageInfo[] packages = new PackageInfo[4];
        private readonly string[] paths = new string[4];
        private readonly PackageCleanup[] cleanup = { new PackageCleanup(), new PackageCleanup(), new PackageCleanup(), new PackageCleanup() };
        private readonly bool[] available = new bool[4];
        private readonly bool[] needsUpdate = new bool[4];
        private int failures;
        internal bool HadFailures { get { return failures != 0; } }
        internal BatchUpdater(Logger logger, Action<int, string, string, string> callback) : this(logger, callback, null) { }
        internal BatchUpdater(Logger logger, Action<int, string, string, string> callback, Func<string, InUseDecision> inUse)
        { log = logger; report = callback; inUseDecision = inUse; }

        internal static int[] CheckTargets(int[] selected)
        {
            if (selected == null || selected.Length == 0) throw new InvalidOperationException("请先勾选至少一个产品。");
            return (int[])selected.Clone();
        }

        internal static string CheckStatus(bool updateAvailable, Version servicing, Version installed)
        {
            if (updateAvailable && servicing != null && installed != null && servicing > installed)
                return "已暂存，尚未生效";
            return updateAvailable ? "可下载" : "已是最新";
        }

        internal static void RunParallel(int[] products, Action<int> action, CancellationToken cancel)
        {
            var threads = new List<Thread>();
            Exception error = null; object gate = new object();
            foreach (int item in products)
            {
                int target = item;
                var thread = new Thread(delegate() { try { cancel.ThrowIfCancellationRequested(); action(target); }
                    catch (Exception ex) { lock (gate) { if (error == null) error = ex; } } });
                thread.IsBackground = true; threads.Add(thread); thread.Start();
            }
            foreach (Thread thread in threads) thread.Join();
            cancel.ThrowIfCancellationRequested();
            if (error != null) throw error;
        }

        internal void Run(string action, int[] selected, bool deleteAfter, bool force, CancellationToken token)
        {
            int[] targets = CheckTargets(selected);
            if (action == "update" && Array.IndexOf(selected, 1) >= 0 && Array.IndexOf(selected, 2) >= 0)
                throw new InvalidOperationException("Claude 官网版与商店版不能同时安装，请只勾选一个进行更新；仅下载可同时选择。 ");
            RunParallel(targets, delegate(int i) { Safe(i, delegate { Check(i, token); }); }, token);
            if (action == "check") return;
            RunParallel(targets, delegate(int i) { if (available[i] && (action != "update" || needsUpdate[i])) Safe(i, delegate { Download(i, force, token); }); }, token);
            if (action != "update") return;
            foreach (int i in targets)
            {
                token.ThrowIfCancellationRequested();
                if (!String.IsNullOrEmpty(paths[i])) Safe(i, delegate { Install(i, deleteAfter, token); });
            }
        }
        private void Safe(int i, Action action)
        {
            try { action(); }
            catch (OperationCanceledException) { report(i, null, null, "已取消"); throw; }
            catch (Exception ex) { Interlocked.Exchange(ref failures, 1); available[i] = false; report(i, null, null, "失败：" + ex.Message.Split('\n')[0]); log.Error(Names[i] + "：" + ex.Message); }
        }
        private void Check(int i, CancellationToken token)
        {
            report(i, null, null, "检查中…");
            string family = i == 1 ? "Claude_pzs8sxrjxfjjc" : i == 2 ? ClaudeProduct.PackageFamilyName : BitwardenProduct.PackageFamilyName;
            InstalledPackage installed = i == 0 ? AppxInstaller.GetInstalled(log) : WinRtAppx.FindInstalled(family);
            Version servicing = null;
            if (i == 1 && installed != null)
            {
                try { servicing = WinRtAppx.FindServicingVersion(family); }
                catch (Exception ex) { log.Warn("无法检查 Claude 暂存状态：" + ex.Message); }
            }
            string local = installed == null || installed.Version == null ? "未安装" : installed.Version.ToString();
            string latest; Version ver = null;
            if (i == 1)
            {
                string arch = StoreApi.LocalArchitecture();
                if (arch != "x64" && arch != "arm64") throw new NotSupportedException("官网版仅支持 x64 和 ARM64。");
                var probe = new Downloader(null, null, token).Probe("https://claude.ai/api/desktop/win32/" + arch + "/msix/latest/redirect");
                Uri uri; latest = "下载后验证";
                if (Uri.TryCreate(probe.FinalUrl, UriKind.Absolute, out uri) && uri.Scheme == Uri.UriSchemeHttps && uri.Host.Equals("downloads.claude.ai", StringComparison.OrdinalIgnoreCase))
                {
                    Match m = Regex.Match(uri.AbsolutePath, "^/releases/win32/" + arch + "/([0-9]+(?:\\.[0-9]+){2,3})/");
                    if (m.Success) { latest = m.Groups[1].Value + "（待验证）"; Version.TryParse(m.Groups[1].Value, out ver); }
                }
            }
            else
            {
                PackageInfo p = i == 0 ? StoreApi.FindLatestPackage(log, token) : i == 2 ? StoreApi.FindLatestClaudePackage(log, token) : StoreApi.FindLatestBitwardenPackage(log, token);
                packages[i] = p; latest = p.VersionText; ver = p.Version;
            }
            token.ThrowIfCancellationRequested(); available[i] = true;
            needsUpdate[i] = !(installed != null && installed.Version != null && ver != null && installed.Version >= ver);
            string state = CheckStatus(needsUpdate[i], servicing, installed == null ? null : installed.Version);
            report(i, local, latest, state);
            log.Info(Names[i] + "：本机 " + local + "，最新 " + latest);
            if (state == "已暂存，尚未生效") log.Info("Claude 新版 " + servicing + " 已暂存，当前用户仍在使用 " + local + "；完全退出 Claude 后重新检查。 ");
        }
        private void Download(int i, bool force, CancellationToken token)
        {
            string path, url, digest = null, algorithm = null; long size = 0;
            if (i == 1)
            {
                string arch = StoreApi.LocalArchitecture();
                url = "https://claude.ai/api/desktop/win32/" + arch + "/msix/latest/redirect";
                path = Path.Combine(Paths.PackageDir, "Claude-official-" + Guid.NewGuid().ToString("N") + ".msix");
            }
            else
            {
                PackageInfo p = packages[i];
                if (p == null || String.IsNullOrEmpty(p.DigestBase64) || !(String.Equals(p.DigestAlgorithm, "SHA1", StringComparison.OrdinalIgnoreCase) || String.Equals(p.DigestAlgorithm, "SHA256", StringComparison.OrdinalIgnoreCase)))
                    throw new InvalidDataException("官方摘要不可用，已停止下载。");
                size = p.SizeBytes; digest = p.DigestBase64; algorithm = p.DigestAlgorithm;
                path = p.LocalPath(Paths.PackageDir);
                if (File.Exists(path))
                {
                    if (!force && String.Equals(Downloader.ComputeDigestBase64(path, algorithm), digest, StringComparison.Ordinal))
                    { paths[i] = path; report(i, null, null, "已有安装包，校验通过"); return; }
                    path = Path.Combine(Paths.PackageDir, Path.GetFileNameWithoutExtension(path) + "-" + Guid.NewGuid().ToString("N").Substring(0,8) + Path.GetExtension(path));
                }
                StoreApi.PrepareDownload(p, log, token); url = p.Url;
            }
            Downloader.EnsurePathLength(path); Downloader.EnsureDiskSpace(Paths.PackageDir, size, delegate(string m) { log.Warn(m); });
            report(i, null, null, "下载中…");
            var d = new Downloader(delegate(string m) { log.Info(Names[i] + "：" + m); }, delegate(Downloader.Progress p) {
                report(i, null, null, p.Total > 0 ? "下载 " + (int)(p.Downloaded * 100d / p.Total) + "%" : "下载 " + Fmt.Size(p.Downloaded));
            }, token, i == 1 ? 4L * 1024 * 1024 : 0);
            d.Download(url, path, size, digest, algorithm);
            if (i == 1) ClaudeOfficialPackage.Verify(path, StoreApi.LocalArchitecture(), token, false);
            cleanup[i].Track(path); paths[i] = path;
            report(i, null, null, "下载完成"); log.Success(Names[i] + "已下载并校验：" + path);
        }
        private void Install(int i, bool deleteAfter, CancellationToken token)
        {
            string path = paths[i];
            if (i == 1) ClaudeOfficialPackage.Verify(path, StoreApi.LocalArchitecture(), token);
            if (i == 2 && WinRtAppx.FindInstalled("Claude_pzs8sxrjxfjjc") != null) throw new InvalidOperationException("检测到 Claude 官网版，不能同时安装商店版。");
            if (i != 1)
            {
                PackageInfo p = packages[i];
                if (!String.Equals(Downloader.ComputeDigestBase64(path, p.DigestAlgorithm), p.DigestBase64, StringComparison.Ordinal)) throw new InvalidDataException("安装包摘要不匹配。");
            }
            report(i, null, null, "安装中…");
            bool deferred = AppxInstaller.Install(path, log, delegate(int percent) { report(i, null, null, "安装 " + percent + "%"); },
                delegate { return inUseDecision == null ? InUseDecision.DeferToNextExit : inUseDecision(Names[i]); }, token, Names[i]);
            bool deleted = cleanup[i].DeleteIfEligible(deleteAfter, deferred, path);
            report(i, null, null, deferred ? "等待退出后生效" : deleted ? "更新完成，已删除安装包" : "更新完成");
        }
    }

    internal sealed class BatchProductList : TableLayoutPanel
    {
        private readonly CheckBox[] checks = new CheckBox[4];
        private readonly Label[] local = new Label[4], latest = new Label[4], status = new Label[4];
        private readonly Image[] icons = new Image[3];
        private readonly ToolTip tips = new ToolTip();
        private bool loading;
        private static string SelectionPath { get { return Path.Combine(Paths.BaseDir, "updater-products.ini"); } }
        internal BatchProductList()
        {
            Dock = DockStyle.Fill; ColumnCount = 4; RowCount = 4; Margin = Padding.Empty;
            ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 30)); ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 23));
            ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 24)); ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 23));
            string[] resources = { "CodexUsageOverlay.CodexTab.png", "CodexUsageOverlay.ClaudeTab.png", "CodexUsageOverlay.BitwardenTab.png" };
            for (int i = 0; i < icons.Length; i++) using (Stream stream = typeof(BatchProductList).Assembly.GetManifestResourceStream(resources[i]))
                if (stream != null) using (Image source = Image.FromStream(stream)) icons[i] = new Bitmap(source, 16, 16);
            for (int i = 0; i < 4; i++)
            {
                RowStyles.Add(new RowStyle(SizeType.Percent, 25));
                checks[i] = new CheckBox { Text = BatchUpdater.Names[i], Image = icons[i == 0 ? 0 : i == 3 ? 2 : 1], TextImageRelation = TextImageRelation.ImageBeforeText, Dock = DockStyle.Fill, Margin = Padding.Empty, AutoEllipsis = true };
                local[i] = NewCell("本机：待检查"); latest[i] = NewCell("最新：待检查"); status[i] = NewCell("就绪");
                Controls.Add(checks[i], 0, i); Controls.Add(local[i], 1, i); Controls.Add(latest[i], 2, i); Controls.Add(status[i], 3, i);
                checks[i].CheckedChanged += delegate { if (loading) return; try { int value = 0; for (int j = 0; j < 4; j++) if (checks[j] != null && checks[j].Checked) value |= 1 << j; File.WriteAllText(SelectionPath, value.ToString()); } catch { } };
            }
            ReloadSelection();
        }
        internal void ReloadSelection()
        {
            int mask = 1; try { int n; if (File.Exists(SelectionPath) && Int32.TryParse(File.ReadAllText(SelectionPath).Trim(), out n)) mask = n & 15; } catch { }
            loading = true; try { for (int i = 0; i < 4; i++) checks[i].Checked = (mask & (1 << i)) != 0; } finally { loading = false; }
        }
        protected override void Dispose(bool disposing) { if (disposing) { tips.Dispose(); foreach (Image icon in icons) if (icon != null) icon.Dispose(); } base.Dispose(disposing); }
        private static Label NewCell(string text) { return new Label { Text = text, Dock = DockStyle.Fill, AutoEllipsis = true, TextAlign = ContentAlignment.MiddleLeft, Margin = Padding.Empty }; }
        internal int[] Selected() { var values = new List<int>(); for (int i = 0; i < 4; i++) if (checks[i].Checked) values.Add(i); return values.ToArray(); }
        internal void SetResult(int i, string installed, string newest, string state)
        {
            if (IsDisposed || Disposing) return;
            if (InvokeRequired) { try { BeginInvoke(new Action<int,string,string,string>(SetResult), i, installed, newest, state); } catch (InvalidOperationException) { } return; }
            if (installed != null) local[i].Text = "本机：" + installed;
            if (newest != null) latest[i].Text = "最新：" + newest;
            if (state != null) { status[i].Text = state; tips.SetToolTip(status[i], state); }
        }
    }
}
