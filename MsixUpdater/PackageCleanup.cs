using System;
using System.Collections.Generic;
using System.IO;

namespace Blues19.CodexInstaller
{
    internal sealed class PackageCleanup
    {
        private sealed class FileStamp { internal long Length; internal DateTime Written; }
        private readonly Dictionary<string, FileStamp> owned = new Dictionary<string, FileStamp>(StringComparer.OrdinalIgnoreCase);
        private static string PolicyPath { get { return Path.Combine(Paths.BaseDir, "package-cleanup.ini"); } }

        internal static bool Enabled
        {
            get { try { return File.Exists(PolicyPath) && File.ReadAllText(PolicyPath).Trim() == "true"; } catch { return false; } }
            set { File.WriteAllText(PolicyPath, value ? "true" : "false"); }
        }

        internal void Track(string path)
        {
            string full = Path.GetFullPath(path);
            var f = new FileInfo(full);
            if (!f.Exists || (f.Attributes & FileAttributes.ReparsePoint) != 0) return;
            owned[full] = new FileStamp { Length = f.Length, Written = f.LastWriteTimeUtc };
        }

        // Called only after the install method returns successfully.
        internal bool DeleteIfEligible(bool enabled, bool deferred, string path)
        {
            if (!enabled || deferred || String.IsNullOrWhiteSpace(path)) return false;
            try
            {
                string full = Path.GetFullPath(path); FileStamp stamp;
                if (!owned.TryGetValue(full, out stamp)) return false;
                var file = new FileInfo(full);
                if (!file.Exists || (file.Attributes & FileAttributes.ReparsePoint) != 0 ||
                    file.Length != stamp.Length || file.LastWriteTimeUtc != stamp.Written) return false;
                File.Delete(full);
                owned.Remove(full);
                return true;
            }
            catch (IOException) { return false; }
            catch (UnauthorizedAccessException) { return false; }
        }
    }
}
