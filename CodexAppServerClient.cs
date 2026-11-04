using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text;
using System.Web.Script.Serialization;

namespace CodexUsageOverlay
{
    internal sealed class CodexThreadDescriptor
    {
        internal string Id;
        internal string Name;
        internal string Path;
        internal readonly List<string> RolloutPaths = new List<string>();
    }

    internal sealed class CodexAppServerClient : IDisposable
    {
        private const int RequestTimeoutMilliseconds = 30000;
        private readonly object gate = new object();
        private readonly JavaScriptSerializer json = new JavaScriptSerializer();
        private Process process;
        private BlockingCollection<string> outputLines;
        private int nextRequestId = 1;
        private bool initialized;

        public string LastError { get; private set; }

        internal IList<CodexThreadDescriptor> ReadThreadList()
        {
            lock (gate)
            {
                try
                {
                    if (!EnsureStarted()) return null;
                    // Use indexed metadata: repairing every rollout can exceed the RPC deadline.
                    var parameters = ObjectOf("limit", 300);
                    parameters["useStateDbOnly"] = true;
                    IDictionary<string, object> result = SendRequest("thread/list", parameters);
                    return result == null ? null : ParseThreadList(result);
                }
                catch { ResetProcess(); return null; }
            }
        }

        internal static IList<CodexThreadDescriptor> ParseThreadList(IDictionary<string, object> result)
        {
            List<CodexThreadDescriptor> threads = new List<CodexThreadDescriptor>();
            var byId = new Dictionary<Guid, CodexThreadDescriptor>();
            object raw;
            object[] data = result != null && result.TryGetValue("data", out raw) ? raw as object[] : null;
            if (data == null) return threads;
            foreach (object item in data)
            {
                IDictionary<string, object> entry = AsObject(item);
                if (entry == null) continue;
                string id = ReadString(entry, "id");
                string name = ReadString(entry, "name");
                string path = ReadString(entry, "path");
                Guid parsedId;
                if (!Guid.TryParse(id, out parsedId) || String.IsNullOrWhiteSpace(name) ||
                    String.IsNullOrWhiteSpace(path)) continue;
                CodexThreadDescriptor thread;
                if (!byId.TryGetValue(parsedId, out thread))
                {
                    // Resuming a conversation can produce several rollout rows for the same ID.
                    // Keep its first supplied name, but retain every distinct data segment.
                    thread = new CodexThreadDescriptor { Id = parsedId.ToString(), Name = name.Trim(), Path = path };
                    byId.Add(parsedId, thread);
                    threads.Add(thread);
                }
                if (!thread.RolloutPaths.Exists(delegate(string existing) {
                    return String.Equals(existing, path, StringComparison.OrdinalIgnoreCase);
                })) thread.RolloutPaths.Add(path);
            }
            return threads;
        }

        internal NativeUsageAnalytics ReadNativeAnalytics()
        {
            lock (gate)
            {
                try
                {
                    if (!EnsureStarted()) return NativeUsageAnalytics.Parse(null);
                    return NativeUsageAnalytics.Parse(SendRequest("account/usage/read", null));
                }
                catch
                {
                    ResetProcess();
                    return NativeUsageAnalytics.Parse(null);
                }
            }
        }

        public bool TryReadUsage(out UsageData usage)
        {
            lock (gate)
            {
                usage = new UsageData();
                LastError = String.Empty;
                try
                {
                    if (!EnsureStarted())
                        return false;

                    IDictionary<string, object> account = SendRequest("account/read",
                        ObjectOf("refreshToken", false));
                    IDictionary<string, object> rateLimits = SendRequest("account/rateLimits/read", null);
                    if (!TryParseTrustedSnapshot(account, rateLimits, usage))
                    {
                        if (String.IsNullOrWhiteSpace(LastError))
                            LastError = "Codex app-server 没有返回可验证的登录账户与额度窗口";
                        return false;
                    }

                    IDictionary<string, object> tokenUsage = SendRequest("account/usage/read", null);
                    if (tokenUsage != null)
                        ParseTokenUsage(tokenUsage, usage);

                    usage.Source = "Codex CLI app-server";
                    usage.UpdatedUtc = DateTime.UtcNow;
                    return true;
                }
                catch (Exception exception)
                {
                    LastError = exception.Message;
                    ResetProcess();
                    return false;
                }
            }
        }

        private bool EnsureStarted()
        {
            if (process != null && !process.HasExited && initialized)
                return true;

            ResetProcess();
            outputLines = new BlockingCollection<string>();
            ProcessStartInfo startInfo = new ProcessStartInfo();
            startInfo.FileName = ResolveCodexExecutable();
            startInfo.Arguments = "app-server --stdio";
            startInfo.UseShellExecute = false;
            startInfo.CreateNoWindow = true;
            startInfo.WindowStyle = ProcessWindowStyle.Hidden;
            startInfo.RedirectStandardInput = true;
            startInfo.RedirectStandardOutput = true;
            startInfo.RedirectStandardError = true;
            // The Codex app-server speaks JSON Lines in UTF-8. Pin decoded output
            // so a Chinese Windows system code page cannot corrupt a response.
            startInfo.StandardOutputEncoding = new UTF8Encoding(false);
            startInfo.StandardErrorEncoding = new UTF8Encoding(false);

            process = new Process();
            process.StartInfo = startInfo;
            process.EnableRaisingEvents = true;
            process.OutputDataReceived += delegate(object sender, DataReceivedEventArgs eventArgs)
            {
                if (eventArgs.Data == null)
                    return;
                BlockingCollection<string> queue = outputLines;
                if (queue == null)
                    return;
                try { queue.Add(eventArgs.Data); }
                catch (ObjectDisposedException) { }
                catch (InvalidOperationException) { }
            };
            process.ErrorDataReceived += delegate { };
            process.Exited += delegate
            {
                BlockingCollection<string> queue = outputLines;
                if (queue == null)
                    return;
                try { queue.CompleteAdding(); }
                catch (ObjectDisposedException) { }
                catch (InvalidOperationException) { }
            };

            try
            {
                if (!process.Start())
                {
                    LastError = "无法启动 Codex CLI";
                    ResetProcess();
                    return false;
                }
                process.BeginOutputReadLine();
                process.BeginErrorReadLine();
            }
            catch (Exception exception)
            {
                LastError = "无法启动 Codex CLI: " + exception.Message;
                ResetProcess();
                return false;
            }

            Dictionary<string, object> clientInfo = new Dictionary<string, object>();
            clientInfo["name"] = "blues19_codex_usage_update_assistant";
            // .NET Framework 4 cannot set ProcessStartInfo.StandardInputEncoding.
            // Keep this handshake payload ASCII-only so the inherited Chinese ANSI
            // code page cannot make the first UTF-8 JSON message unreadable.
            clientInfo["version"] = "1.4.25";
            Dictionary<string, object> initializeParams = new Dictionary<string, object>();
            initializeParams["clientInfo"] = clientInfo;
            initializeParams["capabilities"] = ObjectOf("experimentalApi", true);

            IDictionary<string, object> initialize = SendRequest("initialize", initializeParams);
            if (initialize == null)
            {
                ResetProcess();
                return false;
            }
            SendNotification("initialized", new Dictionary<string, object>());
            initialized = true;
            return true;
        }

        private IDictionary<string, object> SendRequest(string method, object parameters)
        {
            if (process == null || process.HasExited)
            {
                LastError = "Codex app-server 已退出";
                return null;
            }

            int requestId = nextRequestId++;
            Dictionary<string, object> request = new Dictionary<string, object>();
            request["method"] = method;
            request["id"] = requestId;
            if (parameters != null)
                request["params"] = parameters;
            WriteMessage(request);

            DateTime deadline = DateTime.UtcNow.AddMilliseconds(RequestTimeoutMilliseconds);
            while (DateTime.UtcNow < deadline)
            {
                int wait = Math.Max(1, (int)(deadline - DateTime.UtcNow).TotalMilliseconds);
                string line;
                if (!outputLines.TryTake(out line, wait))
                    break;
                if (String.IsNullOrWhiteSpace(line))
                    continue;

                IDictionary<string, object> message;
                try
                {
                    message = json.DeserializeObject(line) as IDictionary<string, object>;
                }
                catch
                {
                    continue;
                }
                if (message == null || !MatchesId(message, requestId))
                    continue;

                object errorValue;
                if (message.TryGetValue("error", out errorValue) && errorValue != null)
                {
                    IDictionary<string, object> error = AsObject(errorValue);
                    LastError = error != null ? ReadString(error, "message") : "Codex app-server 请求失败";
                    return null;
                }

                object resultValue;
                if (!message.TryGetValue("result", out resultValue))
                {
                    LastError = "Codex app-server 返回缺少 result";
                    return null;
                }
                return AsObject(resultValue) ?? new Dictionary<string, object>();
            }

            LastError = method + " 请求超时";
            ResetProcess();
            return null;
        }

        private void SendNotification(string method, object parameters)
        {
            Dictionary<string, object> notification = new Dictionary<string, object>();
            notification["method"] = method;
            notification["params"] = parameters;
            WriteMessage(notification);
        }

        private void WriteMessage(IDictionary<string, object> message)
        {
            process.StandardInput.WriteLine(json.Serialize(message));
            process.StandardInput.Flush();
        }

        internal static bool TryParseTrustedSnapshot(IDictionary<string, object> accountResult,
            IDictionary<string, object> rateLimitsResult, UsageData usage)
        {
            if (usage == null)
                throw new ArgumentNullException("usage");

            string accountPlan = null;
            bool accountFound = accountResult != null && ParseAccount(accountResult, out accountPlan);
            string quotaPlan = null;
            bool quotaWindowFound = rateLimitsResult != null &&
                ParseRateLimits(rateLimitsResult, usage, out quotaPlan);
            if (!quotaWindowFound && accountFound &&
                UsageTrustPolicy.IsWorkspaceManagedPlan(accountPlan) &&
                ReadRateLimitsObject(rateLimitsResult) != null)
            {
                // Business/Enterprise workspaces can expose plan metadata while the
                // shared windows are temporarily unavailable. Keep the verified plan
                // and cached quota instead of falling back to the default label.
                quotaWindowFound = true;
            }
            if (!UsageTrustPolicy.HasVerifiedSnapshot(accountFound, quotaWindowFound))
                return false;

            string trustedPlan = UsageTrustPolicy.SelectTrustedPlan(quotaPlan, accountPlan);
            if (UsageTrustPolicy.IsUsablePlan(trustedPlan))
            {
                usage.Plan = NormalizePlan(trustedPlan);
                usage.HasPlan = true;
            }
            return true;
        }

        private static IDictionary<string, object> ReadRateLimitsObject(
            IDictionary<string, object> result)
        {
            IDictionary<string, object> legacyLimits = ReadObject(result, "rateLimits");
            if (legacyLimits != null)
                return legacyLimits;
            IDictionary<string, object> limitsById = ReadObject(result, "rateLimitsByLimitId");
            return ReadObject(limitsById, "codex");
        }

        internal static bool ParseAccount(IDictionary<string, object> result, out string accountPlan)
        {
            accountPlan = null;
            object accountValue;
            if (!result.TryGetValue("account", out accountValue))
                return false;
            IDictionary<string, object> account = AsObject(accountValue);
            if (account == null)
                return false;
            accountPlan = ReadString(account, "planType");
            return UsageTrustPolicy.HasAuthenticatedAccount(ReadString(account, "type"));
        }

        internal static bool ParseRateLimits(IDictionary<string, object> result, UsageData usage,
            out string quotaPlan)
        {
            quotaPlan = null;
            object limitsValue;
            if (!result.TryGetValue("rateLimits", out limitsValue))
                limitsValue = null;
            IDictionary<string, object> legacyLimits = AsObject(limitsValue);
            IDictionary<string, object> limitsById = ReadObject(result, "rateLimitsByLimitId");
            IDictionary<string, object> codexLimits = ReadObject(limitsById, "codex");
            IDictionary<string, object> limits = codexLimits ?? legacyLimits;
            if (limits == null)
                return false;

            // Some Codex versions expose a legacy single-bucket view and a
            // complete rateLimitsByLimitId.codex view at the same time. Read
            // both, with the complete Codex bucket applied last.
            string legacyPlan;
            bool found = ParseRateLimitWindows(legacyLimits, usage, out legacyPlan);
            string codexPlan;
            if (codexLimits != null && !Object.ReferenceEquals(codexLimits, legacyLimits))
                found |= ParseRateLimitWindows(codexLimits, usage, out codexPlan);
            else
                codexPlan = null;
            quotaPlan = UsageTrustPolicy.IsUsablePlan(codexPlan) ? codexPlan : legacyPlan;
            if (!found && !UsageTrustPolicy.IsWorkspaceManagedPlan(quotaPlan))
                return false;

            object reachedValue;
            if (limits.TryGetValue("rateLimitReachedType", out reachedValue))
            {
                usage.RateLimitStatus = NormalizeRateLimitStatus(reachedValue == null ? null :
                    Convert.ToString(reachedValue, CultureInfo.InvariantCulture));
                usage.HasRateLimitStatus = true;
            }

            ParseResetCredits(ReadObject(result, "rateLimitResetCredits"), usage);
            return true;
        }

        private static void ParseResetCredits(IDictionary<string, object> resetCredits, UsageData usage)
        {
            // A fresh quota response without expiry details must clear the old
            // deadline: a spent or replaced credit must never retain its reminder.
            usage.HasResetCreditsExpiry = true;
            usage.ResetCreditsExpireUtc = null;
            usage.ResetCreditsExpiringCount = 0;
            long availableCount;
            if (resetCredits == null || !TryReadLong(resetCredits, "availableCount", out availableCount) || availableCount < 0)
                return;
            usage.AvailableResetCredits = (int)Math.Min(Int32.MaxValue, availableCount);
            usage.HasAvailableResetCredits = true;
            object raw;
            if (availableCount == 0 || !resetCredits.TryGetValue("credits", out raw)) return;
            var credits = raw as object[];
            if (credits == null) return;
            var seen = new HashSet<string>(StringComparer.Ordinal);
            foreach (object value in credits)
            {
                var credit = AsObject(value);
                long expiresAt;
                if (credit == null || ReadString(credit, "status") != "available" ||
                    !TryReadLong(credit, "expiresAt", out expiresAt) || expiresAt <= 0) continue;
                DateTime expiry;
                try { expiry = new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc).AddSeconds(expiresAt); }
                catch (ArgumentOutOfRangeException) { continue; }
                string id = ReadString(credit, "id");
                if (!String.IsNullOrEmpty(id) && !seen.Add(id)) continue;
                if (!usage.ResetCreditsExpireUtc.HasValue || expiry < usage.ResetCreditsExpireUtc.Value)
                {
                    usage.ResetCreditsExpireUtc = expiry;
                    usage.ResetCreditsExpiringCount = 1;
                }
                else if (expiry == usage.ResetCreditsExpireUtc.Value)
                    usage.ResetCreditsExpiringCount++;
            }
            usage.ResetCreditsExpiringCount = Math.Min(usage.ResetCreditsExpiringCount, usage.AvailableResetCredits.Value);
        }

        private static bool ParseRateLimitWindows(IDictionary<string, object> limits,
            UsageData usage, out string quotaPlan)
        {
            quotaPlan = null;
            if (limits == null)
                return false;

            quotaPlan = ReadString(limits, "planType");
            string primaryPlan;
            string secondaryPlan;
            bool found = ParseQuotaWindow(ReadObject(limits, "primary"), usage, out primaryPlan);
            found |= ParseQuotaWindow(ReadObject(limits, "secondary"), usage, out secondaryPlan);
            if (!UsageTrustPolicy.IsUsablePlan(quotaPlan))
                quotaPlan = UsageTrustPolicy.SelectTrustedPlan(secondaryPlan, primaryPlan);
            return found;
        }

        internal static bool ParseQuotaWindow(IDictionary<string, object> window, UsageData usage,
            out string windowPlan)
        {
            windowPlan = null;
            if (window == null)
                return false;

            long durationMinutes;
            bool hasDuration = TryReadLong(window, "windowDurationMins", out durationMinutes);
            double usedPercent;
            bool hasUsedPercent = TryReadDouble(window, "usedPercent", out usedPercent);
            long resetsAt;
            bool hasResetAt = TryReadLong(window, "resetsAt", out resetsAt);
            if (!hasDuration || !UsageTrustPolicy.IsRealQuotaWindow(durationMinutes,
                hasUsedPercent, usedPercent, hasResetAt, resetsAt))
                return false;

            windowPlan = ReadString(window, "planType");
            bool shortWindow = durationMinutes < 1440;
            if (hasUsedPercent && !Double.IsNaN(usedPercent) &&
                !Double.IsInfinity(usedPercent) && usedPercent >= 0d)
            {
                int remaining = (int)Math.Floor(100d - usedPercent + 0.0001d);
                remaining = Math.Max(0, Math.Min(100, remaining));
                if (shortWindow)
                {
                    usage.ShortRemaining = remaining;
                    usage.HasShortRemaining = true;
                }
                else
                {
                    usage.WeeklyRemaining = remaining;
                    usage.HasWeeklyRemaining = true;
                }
            }

            if (hasResetAt && resetsAt > 0)
            {
                DateTime resetLocal = new DateTime(1970, 1, 1, 0, 0, 0, DateTimeKind.Utc)
                    .AddSeconds(resetsAt).ToLocalTime();
                string resetText = shortWindow
                    ? resetLocal.ToString("HH:mm", CultureInfo.CurrentCulture)
                    : resetLocal.ToString("M月d日 HH:mm", CultureInfo.CurrentCulture);
                if (shortWindow)
                {
                    usage.ShortResetText = resetText;
                    usage.HasShortResetText = true;
                }
                else
                {
                    usage.WeeklyResetText = resetText;
                    usage.HasWeeklyResetText = true;
                }
            }
            return true;
        }

        private static string NormalizeRateLimitStatus(string reachedType)
        {
            if (String.IsNullOrWhiteSpace(reachedType) ||
                String.Equals(reachedType, "none", StringComparison.OrdinalIgnoreCase) ||
                String.Equals(reachedType, "normal", StringComparison.OrdinalIgnoreCase))
                return "正常";

            if (String.Equals(reachedType, "pending", StringComparison.OrdinalIgnoreCase))
                return "待刷新";

            string normalized = reachedType.Trim().ToLowerInvariant();
            if (normalized.Contains("primary")) return "短期受限";
            if (normalized.Contains("secondary")) return "周额度受限";
            if (normalized.Contains("credit")) return "积分不足";
            return reachedType.Trim();
        }

        private static bool ParseTokenUsage(IDictionary<string, object> result, UsageData usage)
        {
            IDictionary<string, object> summary = ReadObject(result, "summary");
            long lifetimeTokens;
            if (summary == null || !TryReadLong(summary, "lifetimeTokens", out lifetimeTokens) || lifetimeTokens < 0)
                return false;
            usage.LifetimeTokens = lifetimeTokens;
            usage.ProfileTokensText = FormatLifetimeTokens(lifetimeTokens);
            return true;
        }

        internal static string FormatLifetimeTokens(long value)
        {
            if (value >= 100000000L)
                return (value / 100000000d).ToString("0.#", CultureInfo.InvariantCulture) + "亿";
            if (value >= 10000L)
                return (value / 10000d).ToString("0.#", CultureInfo.InvariantCulture) + "万";
            return value.ToString("N0", CultureInfo.InvariantCulture);
        }

        private static string NormalizePlan(string plan)
        {
            if (String.Equals(plan, "pro", StringComparison.OrdinalIgnoreCase)) return "Pro";
            if (String.Equals(plan, "plus", StringComparison.OrdinalIgnoreCase)) return "Plus";
            if (String.Equals(plan, "free", StringComparison.OrdinalIgnoreCase)) return "Free";
            if (String.Equals(plan, "team", StringComparison.OrdinalIgnoreCase)) return "Team";
            if (String.Equals(plan, "business", StringComparison.OrdinalIgnoreCase) ||
                plan.StartsWith("self_serve_business_", StringComparison.OrdinalIgnoreCase)) return "Business";
            if (String.Equals(plan, "enterprise", StringComparison.OrdinalIgnoreCase) ||
                plan.StartsWith("enterprise_", StringComparison.OrdinalIgnoreCase)) return "Enterprise";
            return plan.Trim();
        }

        private static Dictionary<string, object> ObjectOf(string key, object value)
        {
            Dictionary<string, object> result = new Dictionary<string, object>();
            result[key] = value;
            return result;
        }

        private static IDictionary<string, object> AsObject(object value)
        {
            return value as IDictionary<string, object>;
        }

        private static IDictionary<string, object> ReadObject(IDictionary<string, object> source, string key)
        {
            if (source == null)
                return null;
            object value;
            return source.TryGetValue(key, out value) ? AsObject(value) : null;
        }

        private static string ReadString(IDictionary<string, object> source, string key)
        {
            if (source == null)
                return null;
            object value;
            return source.TryGetValue(key, out value) && value != null
                ? Convert.ToString(value, CultureInfo.InvariantCulture) : null;
        }

        private static bool HasNumber(IDictionary<string, object> source, string key)
        {
            double ignored;
            return TryReadDouble(source, key, out ignored);
        }

        private static bool TryReadDouble(IDictionary<string, object> source, string key, out double value)
        {
            value = 0;
            if (source == null)
                return false;
            object raw;
            if (!source.TryGetValue(key, out raw) || raw == null)
                return false;
            return Double.TryParse(Convert.ToString(raw, CultureInfo.InvariantCulture),
                NumberStyles.Float, CultureInfo.InvariantCulture, out value);
        }

        private static bool TryReadLong(IDictionary<string, object> source, string key, out long value)
        {
            value = 0;
            if (source == null)
                return false;
            object raw;
            if (!source.TryGetValue(key, out raw) || raw == null)
                return false;
            if (raw is long) { value = (long)raw; return true; }
            if (raw is int) { value = (int)raw; return true; }
            return Int64.TryParse(Convert.ToString(raw, CultureInfo.InvariantCulture),
                NumberStyles.Integer, CultureInfo.InvariantCulture, out value);
        }

        private static bool MatchesId(IDictionary<string, object> message, int requestId)
        {
            object id;
            if (!message.TryGetValue("id", out id) || id == null)
                return false;
            int parsed;
            return Int32.TryParse(Convert.ToString(id, CultureInfo.InvariantCulture),
                NumberStyles.Integer, CultureInfo.InvariantCulture, out parsed) && parsed == requestId;
        }

        private static string ResolveCodexExecutable()
        {
            string configured = Environment.GetEnvironmentVariable("CODEX_CLI_PATH");
            if (!String.IsNullOrWhiteSpace(configured) && File.Exists(configured))
                return configured;

            // The package's resources/codex.exe can be visible but blocked by
            // WindowsApps ACLs. Use the desktop app's extracted CLI instead.
            string desktopCliRoot = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "OpenAI", "Codex", "bin");
            try
            {
                if (Directory.Exists(desktopCliRoot))
                {
                    string newest = null;
                    DateTime newestWrite = DateTime.MinValue;
                    foreach (string folder in Directory.GetDirectories(desktopCliRoot))
                    {
                        string candidate = Path.Combine(folder, "codex.exe");
                        if (!File.Exists(candidate)) continue;
                        DateTime write = File.GetLastWriteTimeUtc(candidate);
                        if (write > newestWrite) { newestWrite = write; newest = candidate; }
                    }
                    if (newest != null) return newest;
                }
            }
            catch { }

            // A desktop install is the authoritative local source for the signed-in
            // Codex session. A stale sandbox copy can remain after Codex updates;
            // using it first left the overlay on its old cache.
            string besideOverlay = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "codex.exe");
            if (File.Exists(besideOverlay))
                return besideOverlay;

            string appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
            string[] npmCandidates = new[]
            {
                Path.Combine(appData, "npm", "node_modules", "@openai", "codex", "node_modules",
                    "@openai", "codex-win32-x64", "vendor", "x86_64-pc-windows-msvc", "bin", "codex.exe"),
                Path.Combine(appData, "npm", "node_modules", "@openai", "codex", "node_modules",
                    "@openai", "codex-win32-arm64", "vendor", "aarch64-pc-windows-msvc", "bin", "codex.exe")
            };
            foreach (string npmCandidate in npmCandidates)
            {
                if (File.Exists(npmCandidate))
                    return npmCandidate;
            }

            string sandboxCodex = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                ".codex", ".sandbox-bin", "codex.exe");
            if (File.Exists(sandboxCodex))
                return sandboxCodex;

            string path = Environment.GetEnvironmentVariable("PATH") ?? String.Empty;
            foreach (string folder in path.Split(Path.PathSeparator))
            {
                string cleanFolder = folder.Trim().Trim('"');
                if (cleanFolder.Length == 0)
                    continue;
                try
                {
                    string candidate = Path.Combine(cleanFolder, "codex.exe");
                    if (File.Exists(candidate))
                        return candidate;
                }
                catch { }
            }

            return "codex.exe";
        }

        private void ResetProcess()
        {
            initialized = false;
            Process current = process;
            process = null;
            if (current != null)
            {
                try { current.StandardInput.Close(); }
                catch { }
                try
                {
                    if (!current.HasExited)
                    {
                        current.Kill();
                        current.WaitForExit(1000);
                    }
                }
                catch { }
                current.Dispose();
            }
            if (outputLines != null)
            {
                try { outputLines.CompleteAdding(); }
                catch { }
                outputLines.Dispose();
                outputLines = null;
            }
        }

        public void Dispose()
        {
            lock (gate)
                ResetProcess();
        }

        internal void StopForMemoryRecovery()
        {
            // Called only immediately before this helper exits. Do not wait on
            // the RPC lock or finalizers; this is our own retained process handle.
            Process current = process;
            try { if (current != null && !current.HasExited) current.Kill(); }
            catch { }
        }
    }
}
