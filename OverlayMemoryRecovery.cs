using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Runtime.CompilerServices;

namespace CodexUsageOverlay
{
    // COM cleanup can block the CLR finalizer. GC alone cannot release the
    // resulting finalizable-object backlog; detect progress separately.
    internal sealed class OverlayMemoryRecovery : IDisposable
    {
        private const long MiB = 1024 * 1024;
        private readonly Timer timer;
        private int running;
        private volatile bool disposed;
        private bool pressureObserved, awaitingResult;
        private long lastRecoveryBytes;
        private DateTime nextRecoveryUtc;
        private readonly FinalizerProgress finalizer = new FinalizerProgress();
        private DateTime? probeStartedUtc;
        private int probeCompletion, ineffectiveCollections;
        internal event Action RestartRequired;

        private sealed class FinalizerProgress { internal int Completed; }
        private sealed class FinalizerProbe
        {
            private readonly FinalizerProgress progress;
            internal FinalizerProbe(FinalizerProgress progress) { this.progress = progress; }
            ~FinalizerProbe() { Interlocked.Increment(ref progress.Completed); }
        }

        [MethodImpl(MethodImplOptions.NoInlining)]
        private void QueueFinalizerProbe()
        {
            probeCompletion = Interlocked.CompareExchange(ref finalizer.Completed, 0, 0);
            GC.KeepAlive(new FinalizerProbe(finalizer));
        }

        internal OverlayMemoryRecovery()
        {
            timer = new Timer(Check, null, 30000, 30000);
        }

        internal static bool ShouldRecover(long privateBytes, long managedBytes, long previousBytes,
            bool sustained, bool inputIdle, DateTime now, DateTime nextAllowed)
        {
            return sustained && inputIdle && now >= nextAllowed && privateBytes >= 256 * MiB &&
                (privateBytes - managedBytes >= 192 * MiB || managedBytes >= 256 * MiB) &&
                (privateBytes >= 1024 * MiB || previousBytes == 0 || privateBytes - previousBytes >= 64 * MiB);
        }

        internal static bool ShouldRestart(long privateBytes, bool finalizerPending,
            TimeSpan pendingFor, int failedCollections, bool inputIdle)
        {
            return inputIdle && ((privateBytes >= 512 * MiB && finalizerPending &&
                pendingFor >= TimeSpan.FromSeconds(90)) ||
                (privateBytes >= 1024 * MiB && failedCollections >= 2));
        }

        private void Check(object ignored)
        {
            if (disposed || Interlocked.Exchange(ref running, 1) != 0) return;
            try
            {
                long privateBytes;
                using (Process process = Process.GetCurrentProcess()) privateBytes = process.PrivateMemorySize64;
                long managedBytes = GC.GetTotalMemory(false);
                DateTime now = DateTime.UtcNow;
                if (probeStartedUtc.HasValue &&
                    Interlocked.CompareExchange(ref finalizer.Completed, 0, 0) != probeCompletion)
                    probeStartedUtc = null;
                if (awaitingResult)
                {
                    WriteDiagnostic("observed", lastRecoveryBytes, privateBytes, managedBytes);
                    ineffectiveCollections = privateBytes >= 1024 * MiB &&
                        privateBytes >= lastRecoveryBytes * .75 ? ineffectiveCollections + 1 : 0;
                    lastRecoveryBytes = privateBytes;
                    awaitingResult = false;
                }
                // Finalization/native heaps may settle after the first result sample.
                if (lastRecoveryBytes > 0 && privateBytes < lastRecoveryBytes)
                    lastRecoveryBytes = privateBytes;
                bool sustained = pressureObserved;
                pressureObserved = privateBytes >= 256 * MiB &&
                    (privateBytes - managedBytes >= 192 * MiB || managedBytes >= 256 * MiB);
                bool idle = InputIdle();
                if (ShouldRestart(privateBytes, probeStartedUtc.HasValue,
                    probeStartedUtc.HasValue ? now - probeStartedUtc.Value : TimeSpan.Zero,
                    ineffectiveCollections, idle))
                {
                    WriteDiagnostic("restart-needed", lastRecoveryBytes, privateBytes, managedBytes);
                    Action restart = RestartRequired;
                    if (restart != null) restart();
                    return;
                }
                if (!ShouldRecover(privateBytes, managedBytes, lastRecoveryBytes, sustained,
                    idle, now, nextRecoveryUtc) || disposed) return;
                nextRecoveryUtc = now.AddMinutes(5);
                lastRecoveryBytes = privateBytes;
                awaitingResult = true;
                WriteDiagnostic("requested", privateBytes, privateBytes, managedBytes);
                if (!probeStartedUtc.HasValue)
                {
                    QueueFinalizerProbe();
                    probeStartedUtc = now;
                }
                RecoverUnreferencedProviders();
            }
            catch { } // Resource diagnostics must not interrupt the overlay.
            finally { Interlocked.Exchange(ref running, 0); }
        }

        internal static void RecoverUnreferencedProviders()
        {
            // Ask for a background full collection; never trim the working set,
            // wait on finalizers, or discard live caches/other process resources.
            GC.Collect(GC.MaxGeneration, GCCollectionMode.Forced, false);
        }

        private static bool InputIdle()
        {
            var info = new LastInputInfo { Size = (uint)Marshal.SizeOf(typeof(LastInputInfo)) };
            return GetLastInputInfo(ref info) && unchecked((uint)Environment.TickCount - info.Time) >= 3000;
        }

        private static void WriteDiagnostic(string phase, long before, long current, long managed)
        {
            try
            {
                string path = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "memory-recovery.log");
                if (File.Exists(path) && new FileInfo(path).Length > 64 * 1024)
                    File.WriteAllText(path, String.Empty);
                File.AppendAllText(path,
                    DateTime.UtcNow.ToString("o", CultureInfo.InvariantCulture) + " phase=" + phase +
                    "; beforeBytes=" + before + "; privateBytes=" + current + "; managedBytes=" + managed +
                    "; gen2Collections=" + GC.CollectionCount(GC.MaxGeneration) + Environment.NewLine);
            }
            catch { }
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct LastInputInfo { internal uint Size, Time; }
        [DllImport("user32.dll")]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool GetLastInputInfo(ref LastInputInfo info);

        public void Dispose() { disposed = true; timer.Dispose(); }
    }

    internal static class OverlayMemoryRestart
    {
        private const string Argument = "--memory-recovery";
        // The replacement acknowledges readiness, then waits for the old process
        // to release the single-instance mutex. Never terminate an arbitrary PID.
        internal static bool WaitForPreviousInstance(string[] args)
        {
            if (args.Length == 0 || args[0] != Argument) return true;
            int pid; long ticks; Guid token;
            if (args.Length != 4 || !Int32.TryParse(args[1], out pid) ||
                !Int64.TryParse(args[2], out ticks) || !Guid.TryParse(args[3], out token)) return false;
            try
            {
                using (Process previous = Process.GetProcessById(pid))
                using (Process self = Process.GetCurrentProcess())
                using (EventWaitHandle ready = EventWaitHandle.OpenExisting(EventName(token)))
                {
                    if (pid == self.Id || previous.StartTime.ToUniversalTime().Ticks != ticks ||
                        !String.Equals(previous.MainModule.FileName, self.MainModule.FileName,
                            StringComparison.OrdinalIgnoreCase)) return false;
                    ready.Set();
                    return previous.WaitForExit(30000);
                }
            }
            catch { return false; }
        }

        internal static bool TryRelaunch(Action stopOwnedBackends)
        {
            Guid token = Guid.NewGuid();
            try
            {
                using (Process self = Process.GetCurrentProcess())
                using (var ready = new EventWaitHandle(false, EventResetMode.ManualReset, EventName(token)))
                using (Process replacement = Process.Start(new ProcessStartInfo(self.MainModule.FileName,
                    Argument + " " + self.Id + " " + self.StartTime.ToUniversalTime().Ticks + " " + token)
                    { UseShellExecute = false, CreateNoWindow = true, WindowStyle = ProcessWindowStyle.Hidden,
                        WorkingDirectory = AppDomain.CurrentDomain.BaseDirectory }))
                {
                    if (replacement == null) return false;
                    if (!ready.WaitOne(5000) || replacement.HasExited)
                    {
                        if (!replacement.HasExited) replacement.Kill();
                        return false;
                    }
                    stopOwnedBackends();
                    // Normal shutdown can wait for the same blocked COM finalizer.
                    // Only this process is terminated, after the successor is ready.
                    self.Kill();
                    return true;
                }
            }
            catch { return false; }
        }

        private static string EventName(Guid token)
        {
            return "Local\\CodexUsageOverlay-memory-" + token.ToString("N");
        }
    }
}
