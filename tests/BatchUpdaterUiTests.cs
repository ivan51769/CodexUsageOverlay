using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Reflection;
using System.Threading;
using System.Windows.Forms;
class BatchUpdaterUiTests
{
 const BindingFlags F=BindingFlags.Instance|BindingFlags.NonPublic|BindingFlags.Public;
 [STAThread] static int Main(string[] args) {
  try {
   var a=Assembly.LoadFrom(args[0]);
   string fixture=Path.Combine(Path.GetTempPath(),"batch-updater-ui-"+Guid.NewGuid().ToString("N")); Directory.CreateDirectory(fixture);
   a.GetType("Blues19.CodexInstaller.Paths",true).GetField("_baseDir",BindingFlags.NonPublic|BindingFlags.Static).SetValue(null,fixture);
   if(args.Length>1 && args[1].StartsWith("proxy-")) a.GetType("Blues19.CodexInstaller.ProductProxyPolicy",true).GetProperty("Enabled",BindingFlags.NonPublic|BindingFlags.Static).SetValue(null,true,null);
   var log=Activator.CreateInstance(a.GetType("Blues19.CodexInstaller.Logger",true),new object[]{false});
   foreach(string name in new[]{"CodexUsageOverlay.CodexMsixUpdatePanelForm","Blues19.CodexInstaller.MainForm"}) {
    var t=a.GetType(name,true); bool compact=name.StartsWith("CodexUsage");
    using(Form form=(Form)(compact ? Activator.CreateInstance(t,true) : Activator.CreateInstance(t,new object[]{log,"none"}))) {
     form.StartPosition=FormStartPosition.Manual; form.Location=new Point(-3000,-3000); form.Show(); form.PerformLayout(); Application.DoEvents();
     var list=(Control)t.GetField(compact?"productList":"_productList",F).GetValue(form);
     if(!list.Visible || list.Controls.Count!=16) throw new Exception(name+" missing product rows");
     if(compact) { var proxy=(CheckBox)t.GetField("proxyCheckbox",F).GetValue(form); if(!proxy.Visible || !proxy.Text.Contains("其他直连")) throw new Exception("Proxy split checkbox missing"); }
     var c=(CheckBox[])list.GetType().GetField("checks",F).GetValue(list);
     if(c.Length!=4 || c[0].Text!="Codex" || c[3].Text!="Bitwarden") throw new Exception("Wrong product selection");
     foreach(var cb in c) if(cb.Image==null || !cb.Visible) throw new Exception("Missing icon: "+cb.Text);
     c[0].Checked=true;c[1].Checked=true;c[2].Checked=false;c[3].Checked=true;
     int[] selected=(int[])list.GetType().GetMethod("Selected",F).Invoke(list,null);
     if(selected.Length!=3 || selected[1]!=1 || selected[2]!=3) throw new Exception("Incorrect selection");
     using(var restored=(Control)Activator.CreateInstance(list.GetType(),true)) {
      var saved=(int[])list.GetType().GetMethod("Selected",F).Invoke(restored,null);
      if(saved.Length!=3 || saved[0]!=0 || saved[1]!=1 || saved[2]!=3) throw new Exception("Selection was not restored from disk");
     }
     c[0].Checked=true;c[1].Checked=false;c[2].Checked=false;c[3].Checked=false;
     if(args.Length>1 && compact) {
       int target=args[1]=="claude" || args[1]=="proxy-claude" ? 1 : 0;
       c[0].Checked=target==0; c[1].Checked=target==1;
       ((Button)t.GetField("checkButton",F).GetValue(form)).PerformClick(); var watch=Stopwatch.StartNew();
       while((bool)t.GetField("busy",F).GetValue(form) && watch.ElapsedMilliseconds<110000) {Application.DoEvents();Thread.Sleep(40);}
       Application.DoEvents(); if((bool)t.GetField("busy",F).GetValue(form)) throw new Exception("Check timed out");
       var local=(Label[])list.GetType().GetField("local",F).GetValue(list); var latest=(Label[])list.GetType().GetField("latest",F).GetValue(list); var status=(Label[])list.GetType().GetField("status",F).GetValue(list);
       for(int i=0;i<4;i++){Console.WriteLine(c[i].Text+" | "+local[i].Text+" | "+latest[i].Text+" | "+status[i].Text); if(i==target && (status[i].Text=="就绪" || status[i].Text.Contains("检查中"))) throw new Exception("Missing selected check result"); if(i!=target && status[i].Text!="就绪") throw new Exception("Unchecked product was checked");}
       if(target==1 && !status[1].Text.Contains("暂存")) throw new Exception("Expected current system staged Claude update");
     }
     Console.WriteLine("PASS unified view "+name);
    }
   }
   return 0;
  } catch(Exception e){Console.Error.WriteLine(e);return 1;}
 }
}
