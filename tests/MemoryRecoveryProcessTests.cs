using System;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Threading;
using CodexUsageOverlay;

internal static class MemoryRecoveryProcessTests
{
    private static readonly string Marker = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "recovery-handoff.txt");
    private static readonly ManualResetEvent FinalizerEntered = new ManualResetEvent(false);
    private static readonly ManualResetEvent ReleaseFinalizer = new ManualResetEvent(false);
    private sealed class Blocker
    {
        ~Blocker() { FinalizerEntered.Set(); ReleaseFinalizer.WaitOne(); }
    }
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static void BlockFinalizer() { GC.KeepAlive(new Blocker()); }

    private static int Main(string[] args)
    {
        if (args.Length > 0 && args[0] == "--memory-recovery")
        {
            if (!OverlayMemoryRestart.WaitForPreviousInstance(args)) return 2;
            File.WriteAllText(Marker, Process.GetCurrentProcess().Id.ToString());
            return 0;
        }
        if (args.Length > 0 && args[0] == "parent")
        {
            OverlayMemoryRestart.TryRelaunch(delegate { File.WriteAllText(Marker + ".stopped", "owned backends only"); });
            return 3;
        }
        try
        {
            // Test the actual finalizer progress probe under a deliberately stalled
            // finalizer. Always release it before this disposable test process exits.
            BlockFinalizer(); GC.Collect();
            if (!FinalizerEntered.WaitOne(3000)) throw new Exception("Finalizer fixture did not start");
            using (var recovery = new OverlayMemoryRecovery())
            {
                var members = BindingFlags.Instance | BindingFlags.NonPublic;
                typeof(OverlayMemoryRecovery).GetMethod("QueueFinalizerProbe", members).Invoke(recovery, null);
                GC.Collect(); Thread.Sleep(100);
                object progress = typeof(OverlayMemoryRecovery).GetField("finalizer", members).GetValue(recovery);
                FieldInfo completed = progress.GetType().GetField("Completed", members);
                if ((int)completed.GetValue(progress) != 0) throw new Exception("Blocked probe reported progress");
                if (!OverlayMemoryRecovery.ShouldRestart(700L * 1024 * 1024, true, TimeSpan.FromSeconds(90), 0, true))
                    throw new Exception("Blocked finalizer did not qualify for recovery");
                ReleaseFinalizer.Set();
                var wait = Stopwatch.StartNew();
                while ((int)completed.GetValue(progress) == 0 && wait.ElapsedMilliseconds < 3000) Thread.Sleep(20);
                if ((int)completed.GetValue(progress) == 0) throw new Exception("Healthy finalizer did not recover");
            }
            if (OverlayMemoryRestart.WaitForPreviousInstance(new[] { "--memory-recovery", "invalid" }))
                throw new Exception("Invalid recovery arguments accepted");
            File.Delete(Marker); File.Delete(Marker + ".stopped");
            int oldId;
            using (Process parent = Process.Start(new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "parent")
                { UseShellExecute = false, CreateNoWindow = true, WindowStyle = ProcessWindowStyle.Hidden }))
            {
                oldId = parent.Id;
                if (!parent.WaitForExit(10000)) throw new Exception("Recovery parent did not exit");
            }
            var poll = Stopwatch.StartNew();
            while (!File.Exists(Marker) && poll.ElapsedMilliseconds < 10000) Thread.Sleep(25);
            int newId;
            if (!File.Exists(Marker) || !Int32.TryParse(File.ReadAllText(Marker), out newId) || newId == oldId ||
                !File.Exists(Marker + ".stopped")) throw new Exception("Replacement handoff failed");
            Console.WriteLine("PASS blocked-finalizer detection, healthy progress, invalid arguments, real process handoff");
            return 0;
        }
        catch (Exception error) { Console.Error.WriteLine(error.Message); return 1; }
        finally { ReleaseFinalizer.Set(); }
    }
}
