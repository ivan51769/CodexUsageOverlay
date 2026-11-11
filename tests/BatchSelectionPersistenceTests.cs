using System;
using System.IO;
using System.Reflection;
using System.Windows.Forms;
class BatchSelectionPersistenceTests {
 [STAThread] static int Main(string[] args) {
  try {
   var a=Assembly.LoadFrom(args[0]); Directory.CreateDirectory(args[1]);
   a.GetType("Blues19.CodexInstaller.Paths",true).GetField("_baseDir",BindingFlags.Static|BindingFlags.NonPublic).SetValue(null,args[1]);
   var t=a.GetType("Blues19.CodexInstaller.BatchProductList",true);
   using(var list=(Control)Activator.CreateInstance(t,true)) {
    var boxes=(CheckBox[])t.GetField("checks",BindingFlags.Instance|BindingFlags.NonPublic).GetValue(list);
    if(args[2]=="write") { boxes[0].Checked=false; boxes[1].Checked=true; boxes[2].Checked=false; boxes[3].Checked=true; }
    else { var s=(int[])t.GetMethod("Selected",BindingFlags.Instance|BindingFlags.NonPublic).Invoke(list,null);
     if(s.Length!=2 || s[0]!=1 || s[1]!=3) throw new Exception("selection did not survive process restart");
     Console.WriteLine("PASS selection survives application restart"); }
   } return 0;
  } catch(Exception ex) { Console.Error.WriteLine(ex); return 1; }
 }
}
