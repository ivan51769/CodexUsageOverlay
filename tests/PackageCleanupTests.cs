using System;
using System.IO;
using Blues19.CodexInstaller;
internal static class PackageCleanupTests
{
    internal static void Verify()
    {
        string dir=Path.Combine(Path.GetTempPath(),"overlay-cleanup-test-"+Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        try {
            string owned=Path.Combine(dir,"owned.msix"), other=Path.Combine(dir,"other.msix");
            File.WriteAllText(owned,"downloaded"); File.WriteAllText(other,"user-original");
            var cleanup=new PackageCleanup(); cleanup.Track(owned);
            cleanup.DeleteIfEligible(false, false, owned); Assert(File.Exists(owned),"disabled cleanup deleted file");
            cleanup.DeleteIfEligible(true, true, owned); Assert(File.Exists(owned),"deferred install deleted file");
            cleanup.DeleteIfEligible(true, false, other); Assert(File.Exists(other),"untracked user file deleted");
            File.AppendAllText(owned,"changed");
            cleanup.DeleteIfEligible(true, false, owned); Assert(File.Exists(owned),"changed file deleted");
            cleanup.Track(owned); cleanup.DeleteIfEligible(true, false, owned);
            Assert(!File.Exists(owned) && File.Exists(other),"successful cleanup did not remove only the tracked file");
        } finally { Directory.Delete(dir,true); }
    }
    static void Assert(bool b,string message) { if(!b) throw new Exception(message); }
}
