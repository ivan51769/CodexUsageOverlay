using System;
using System.Reflection;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Threading;
class BatchUpdaterTests {
 static int Main(string[] args) {
  try {
   var t=Assembly.LoadFrom(args[0]).GetType("Blues19.CodexInstaller.BatchUpdater",true);
   var selection=t.GetMethod("CheckTargets",BindingFlags.Static|BindingFlags.NonPublic);
   if(selection==null) throw new Exception("Missing selected-only check plan");
   var chosen=(int[])selection.Invoke(null,new object[]{new[]{1,3}});
   if(chosen.Length!=2 || chosen[0]!=1 || chosen[1]!=3) throw new Exception("Check did not preserve selected products");
   var status=t.GetMethod("CheckStatus",BindingFlags.Static|BindingFlags.NonPublic);
   if(status==null || !((string)status.Invoke(null,new object[]{true,new Version(5,1231,2,0),new Version(5,1231,0,0)})).Contains("暂存"))
    throw new Exception("A staged update must be distinguished from the active version");
   var m=t.GetMethod("RunParallel",BindingFlags.Static|BindingFlags.NonPublic);
   int active=0, max=0, completed=0;
   Action<int> job=delegate(int i) { int n=Interlocked.Increment(ref active); if(n>max) max=n; Thread.Sleep(250); Interlocked.Decrement(ref active); Interlocked.Increment(ref completed); };
   m.Invoke(null,new object[]{new int[]{0,1,3},job,CancellationToken.None});
   if(completed!=3 || max<2) throw new Exception("selected jobs did not run concurrently");
   Console.WriteLine("PASS selected downloads run concurrently");
   var assembly=t.Assembly;
   string fixture=Path.Combine(Path.GetTempPath(),"batch-updater-test-"+Guid.NewGuid().ToString("N")); Directory.CreateDirectory(fixture);
   assembly.GetType("Blues19.CodexInstaller.Paths",true).GetField("_baseDir",BindingFlags.NonPublic|BindingFlags.Static).SetValue(null,fixture);
   var listener=new HttpListener();
   var portProbe=new TcpListener(IPAddress.Loopback,0); portProbe.Start(); int port=((IPEndPoint)portProbe.LocalEndpoint).Port; portProbe.Stop();
   string url="http://127.0.0.1:"+port+"/"; listener.Prefixes.Add(url); listener.Start();
   byte[] payload=new byte[65536]; new Random(123).NextBytes(payload); payload[0]=0x50; payload[1]=0x4b; payload[2]=3; payload[3]=4;
   string digest; using(var hash=SHA256.Create()) digest=Convert.ToBase64String(hash.ComputeHash(payload));
   int transfers=0, peak=0; bool serving=true;
   var server=new Thread(delegate() { while(serving) { HttpListenerContext context; try { context=listener.GetContext(); } catch { break; }
    ThreadPool.QueueUserWorkItem(delegate { try {
     bool transfer=String.IsNullOrEmpty(context.Request.Headers["Range"]);
     if(transfer) { int now=Interlocked.Increment(ref transfers); if(now>peak) peak=now; Thread.Sleep(350); }
     context.Response.StatusCode=200; context.Response.ContentLength64=payload.Length; context.Response.OutputStream.Write(payload,0,payload.Length); context.Response.Close();
     if(transfer) Interlocked.Decrement(ref transfers);
    } catch { } });
   }}); server.IsBackground=true; server.Start();
   try {
    var downloader=assembly.GetType("Blues19.CodexInstaller.Downloader",true);
    Action<int> realDownload=delegate(int i) { var d=Activator.CreateInstance(downloader,new object[]{null,null,CancellationToken.None});
     downloader.GetMethod("Download").Invoke(d,new object[]{url+i,Path.Combine(fixture,"task"+i+".msix"),(long)payload.Length,digest,"SHA256"}); };
    m.Invoke(null,new object[]{new[]{0,1},realDownload,CancellationToken.None});
    if(peak<2 || !File.Exists(Path.Combine(fixture,"task0.msix")) || !File.Exists(Path.Combine(fixture,"task1.msix"))) throw new Exception("Real HTTP downloads did not overlap");
    Console.WriteLine("PASS two real HTTP downloads overlap and pass SHA256 verification");
   } finally { serving=false; listener.Stop(); listener.Close(); server.Join(1000); }
   var logger=Activator.CreateInstance(assembly.GetType("Blues19.CodexInstaller.Logger",true),new object[]{false});
   int failures=0; Action<int,string,string,string> report=delegate(int i,string a,string b,string state) { if(state!=null && state.StartsWith("失败")) failures++; };
   var instance=Activator.CreateInstance(t,BindingFlags.Instance|BindingFlags.NonPublic,null,new object[]{logger,report},null);
   var run=t.GetMethod("Run",BindingFlags.Instance|BindingFlags.NonPublic);
   try { run.Invoke(instance,new object[]{"update",new[]{1,2},false,false,CancellationToken.None}); throw new Exception("Conflicting Claude installs were accepted"); }
   catch(TargetInvocationException e) { if(!(e.InnerException is InvalidOperationException)) throw; }
   var safe=t.GetMethod("Safe",BindingFlags.Instance|BindingFlags.NonPublic);
   safe.Invoke(instance,new object[]{0,new Action(delegate { throw new InvalidOperationException("fixture"); })});
   bool next=false; safe.Invoke(instance,new object[]{3,new Action(delegate { next=true; })});
   if(failures!=1 || !next) throw new Exception("One failed job affected another");
   Console.WriteLine("PASS conflict guard and independent task failures"); return 0;
  } catch(Exception e) {Console.Error.WriteLine(e); return 1;}
 }
}
