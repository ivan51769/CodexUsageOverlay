using System;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using System.Reflection;
class ProductProxyRoutingTests {
 static int Main(string[] args) {
  try {
   var a=Assembly.LoadFrom(args[0]); var flags=BindingFlags.Static|BindingFlags.NonPublic|BindingFlags.Public;
   string fixture=Path.Combine(Path.GetTempPath(),"updater-proxy-"+Guid.NewGuid().ToString("N")); Directory.CreateDirectory(fixture);
   string overlaySettings=Path.Combine(fixture,"settings.ini"); File.WriteAllText(overlaySettings,"Theme=light\nContextStripEnabled=false\n");
   a.GetType("Blues19.CodexInstaller.Paths",true).GetField("_baseDir",flags).SetValue(null,fixture);
   var policy=a.GetType("Blues19.CodexInstaller.ProductProxyPolicy",true); var enabled=policy.GetProperty("Enabled",flags); enabled.SetValue(null,true,null);
   var settings=a.GetType("Blues19.CodexInstaller.Settings",true); var current=settings.GetProperty("Current").GetValue(null,null);
   settings.GetField("Mode").SetValue(current,Enum.Parse(a.GetType("Blues19.CodexInstaller.ProxyMode"),"Manual")); settings.GetField("ManualProxy").SetValue(current,"http://127.0.0.1:7897");
   settings.GetMethod("Save").Invoke(current,null);
   if(File.ReadAllText(overlaySettings)!="Theme=light\nContextStripEnabled=false\n" || !File.Exists(Path.Combine(fixture,"updater-network.ini"))) throw new Exception("network settings overwrote overlay settings");
   var method=a.GetType("Blues19.CodexInstaller.Http",true).GetMethod("CreateGet",new[]{typeof(string)});
   foreach(string host in new[]{"claude.ai","downloads.claude.ai"}) { var req=(HttpWebRequest)method.Invoke(null,new object[]{"https://"+host+"/"}); var uri=new Uri("https://"+host+"/"); if(req.Proxy==null || req.Proxy.IsBypassed(uri) || req.Proxy.GetProxy(uri).Port!=7897) throw new Exception(host+" did not use configured proxy"); }
   foreach(string host in new[]{"fe3.delivery.mp.microsoft.com","catalog.gamepass.com","claude.ai.example.org"}) {var req=(HttpWebRequest)method.Invoke(null,new object[]{"https://"+host+"/"}); if(req.Proxy!=null && !req.Proxy.IsBypassed(new Uri("https://"+host+"/"))) throw new Exception(host+" must be direct");}
   var server=new TcpListener(IPAddress.Loopback,0); server.Start(); int port=((IPEndPoint)server.LocalEndpoint).Port; int hits=0;
   var thread=new Thread(delegate() { try { while(hits<2) using(var client=server.AcceptTcpClient()) using(var stream=client.GetStream()) {
    var reader=new StreamReader(stream,Encoding.ASCII,false,1024,true); string first=reader.ReadLine(); string line; do {line=reader.ReadLine();} while(!String.IsNullOrEmpty(line));
    if(first==null || (!first.Contains("claude.ai") && !first.Contains("downloads.claude.ai"))) throw new Exception("unexpected proxy request");
    hits++; string response=hits==1 ? "HTTP/1.1 302 Found\r\nLocation: http://downloads.claude.ai/payload\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" : "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK";
    byte[] bytes=Encoding.ASCII.GetBytes(response); stream.Write(bytes,0,bytes.Length);
   } } catch { } }); thread.IsBackground=true; thread.Start();
   try {
    settings.GetField("ManualProxy").SetValue(current,"http://127.0.0.1:"+port);
    var redirected=(HttpWebRequest)method.Invoke(null,new object[]{"http://claude.ai/start"});
    using(var response=(HttpWebResponse)redirected.GetResponse()) if((int)response.StatusCode!=200) throw new Exception("proxy redirect failed");
    if(!thread.Join(2000) || hits!=2) throw new Exception("both Claude hosts did not actually route through the proxy");
   } finally {server.Stop();}
   settings.GetField("Mode").SetValue(current,Enum.Parse(a.GetType("Blues19.CodexInstaller.ProxyMode"),"None"));
   try { var noProxy=(HttpWebRequest)method.Invoke(null,new object[]{"https://claude.ai/"}); noProxy.Proxy.IsBypassed(new Uri("https://claude.ai/")); throw new Exception("missing proxy silently used direct connection");}
   catch(TargetInvocationException e) { if(!(e.InnerException is InvalidOperationException)) throw; }
   catch(InvalidOperationException) { }
   if(!(bool)enabled.GetValue(null,null)) throw new Exception("policy not persisted");
   Console.WriteLine("PASS actual proxy transport and redirect, direct Microsoft, fail-closed and settings persistence"); return 0;
  } catch(Exception e){Console.Error.WriteLine(e);return 1;}
 }
}
