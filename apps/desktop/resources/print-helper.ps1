param([Parameter(Mandatory=$true)][string]$JobDirectory)
$ErrorActionPreference='Stop'
try {
 Add-Type -AssemblyName System.Windows.Forms
 Add-Type -AssemblyName System.Drawing
 Add-Type -AssemblyName System.Management
 Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing,System.Management,System.Web.Extensions -TypeDefinition @'
using System;
using System.IO;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Printing;
using System.Windows.Forms;
using System.Management;
using System.Web.Script.Serialization;
using System.Collections.Generic;
public class OrigoPrint {
 public class Page {public string file;public float width;public float height;public int label;}
 public class Side {public int sheet;public int signature;public string face;public int? left;public int? right;}
 public class Options {public string layout;public string duplex;public string binding;public float gutterMm;public bool reverseBackPass;public bool foldGuide;public bool landscape;}
 public class Job {public Page[] pages;public Options options;public Side[] pass1;public Side[] pass2;}
 public static void Run(string directory) {
  Exception failure=null;
  var ui=new System.Threading.Thread(()=>{try{RunUi(directory);}catch(Exception error){failure=error;}});
  ui.SetApartmentState(System.Threading.ApartmentState.STA);ui.Start();ui.Join();
  if(failure!=null)throw failure;
 }
 public static bool IsSupportedNetworkOrHardwarePort(string port,bool isRegisteredTcpIp) {
  if(String.IsNullOrWhiteSpace(port))return false;
  string trimmed=port.Trim();
  string upper=trimmed.ToUpperInvariant();
  if(upper=="FILE:"||upper=="PORTPROMPT:"||upper=="NUL:"||upper=="SHRFAX:"||upper=="XPSPORT:"||System.Text.RegularExpressions.Regex.IsMatch(upper,@"^[A-Z]:\\"))
   return false;
  if(System.Text.RegularExpressions.Regex.IsMatch(upper,@"^(USB[0-9]+|LPT[0-9]+:?|COM[0-9]+:?|DOT4_[0-9]+|BTH[0-9A-Z_]+)$")
     ||upper.StartsWith("WSD-")
     ||upper.StartsWith("CNBJNP_"))
   return true;
  if(isRegisteredTcpIp)return true;
  Uri uri;
  if(Uri.TryCreate(trimmed,UriKind.Absolute,out uri)&&!String.IsNullOrEmpty(uri.Host)) {
   string scheme=uri.Scheme.ToLowerInvariant();
   if(scheme=="http"||scheme=="https"||scheme=="ipp"||scheme=="ipps")return true;
  }
  if(System.Text.RegularExpressions.Regex.IsMatch(trimmed,@"^\\\\[^\\/:*?""<>|\s]+\\[^\\/:*?""<>|]+$")&&!trimmed.Contains(".."))
   return true;
  return false;
 }
 private static void RunUi(string directory) {
  var serializer=new JavaScriptSerializer();serializer.MaxJsonLength=2097152;
  var job=serializer.Deserialize<Job>(File.ReadAllText(Path.Combine(directory,"job.json")));
  if(job==null||job.pages==null||job.pages.Length==0||job.pages.Length>1024)throw new Exception("Invalid print manifest");
  foreach(var p in job.pages)if(Path.GetFileName(p.file)!=p.file||!p.file.EndsWith(".png")||p.width<=0||p.height<=0)throw new Exception("Invalid print page");
  var options=job.options??new Options {layout="standard",duplex="one_sided",binding="left",gutterMm=0f,reverseBackPass=false,foldGuide=false,landscape=false};
  if(String.IsNullOrEmpty(options.layout))options.layout="standard";
  if(String.IsNullOrEmpty(options.duplex))options.duplex="one_sided";
  if(String.IsNullOrEmpty(options.binding))options.binding="left";
  if(Single.IsNaN(options.gutterMm)||Single.IsInfinity(options.gutterMm)||options.gutterMm<0f||options.gutterMm>25f)throw new Exception("Invalid gutter");
  var pass1=new List<Side>();
  var pass2=new List<Side>();
  if(job.pass1==null) {
   for(int i=0;i<job.pages.Length;i++)pass1.Add(new Side {sheet=i+1,signature=1,face="front",left=i,right=null});
  } else {
   pass1.AddRange(job.pass1);
   if(job.pass2!=null)pass2.AddRange(job.pass2);
  }
  if(pass1.Count==0||pass1.Count+pass2.Count>2048)throw new Exception("Invalid print sides");
  Action<Side> validateSide=(s)=>{
   if(s==null)throw new Exception("Invalid print side");
   if(s.left.HasValue&&(s.left.Value<0||s.left.Value>=job.pages.Length))throw new Exception("Invalid side left index");
   if(s.right.HasValue&&(s.right.Value<0||s.right.Value>=job.pages.Length))throw new Exception("Invalid side right index");
  };
  foreach(var s in pass1)validateSide(s);
  foreach(var s in pass2)validateSide(s);
  var previewSides=new List<Side>();
  previewSides.AddRange(pass1);
  previewSides.AddRange(pass2);
  bool isBooklet=String.Equals(options.layout,"booklet",StringComparison.OrdinalIgnoreCase);
  bool isClassicOneSided=!isBooklet&&String.Equals(options.duplex,"one_sided",StringComparison.OrdinalIgnoreCase);

  Application.EnableVisualStyles();
  using(var document=new PrintDocument())using(var form=new Form())using(var picture=new PictureBox())using(var timer=new Timer()) {
   document.DocumentName="Origo";document.PrintController=new StandardPrintController();
   if(options.landscape)document.DefaultPageSettings.Landscape=true;
   var iconPath=Environment.GetEnvironmentVariable("ORIGO_PRINT_EXECUTABLE");if(!String.IsNullOrEmpty(iconPath))form.Icon=Icon.ExtractAssociatedIcon(iconPath);
   form.MinimumSize=new Size(640,420);form.Text="Cetak - Origo";form.Width=880;form.Height=780;form.StartPosition=FormStartPosition.CenterScreen;
   var bar=new FlowLayoutPanel {Dock=DockStyle.Top,Height=104,AutoSize=false,WrapContents=true,Padding=new Padding(6,6,6,2)};
   var printer=new Button {Text="Printer...",AutoSize=true};var setup=new Button {Text="Kertas / orientasi...",AutoSize=true};
   var fit=new CheckBox {Text="Fit ke area cetak",Checked=true,AutoSize=true};
   var previous=new Button {Text="Sebelumnya",AutoSize=true};var next=new Button {Text="Berikutnya",AutoSize=true};
   var print=new Button {Text="Cetak",AutoSize=true};var cancel=new Button {Text="Batal",AutoSize=true};
   var info=new Label {AutoSize=true,Padding=new Padding(4,6,4,0)};
   var explanation=new Label {AutoSize=true,Padding=new Padding(4,2,4,0)};
   bar.Controls.AddRange(new Control[]{printer,setup,fit,previous,next,print,cancel,info,explanation});
   picture.Dock=DockStyle.Fill;picture.BackColor=Color.DimGray;
   form.Controls.Add(picture);form.Controls.Add(bar);
   int index=0,printIndex=0;bool submitted=false;bool fileOutput=false;bool choosing=false;
   List<Side> activeSides=pass1;
   Func<bool> cancelled=()=>File.Exists(Path.Combine(directory,"cancel"));
   Func<int?,string> slotLabel=(slot)=>slot.HasValue?("Hal. "+job.pages[slot.Value].label):"Kosong";
   Action update=()=>{
    var side=previewSides[index];
    string printerName=document.PrinterSettings.PrinterName;
    if(isClassicOneSided&&side.left.HasValue) {
     info.Text=String.Format("Halaman {0} ({1}/{2}) - {3}",job.pages[side.left.Value].label,index+1,previewSides.Count,printerName);
    } else if(isBooklet) {
     string faceText=String.Equals(side.face,"back",StringComparison.OrdinalIgnoreCase)?"Belakang":"Depan";
     string bundleText=side.signature>1?(" · Bundel "+side.signature):"";
     info.Text=String.Format("Booklet Lembar {0} {1} [{2} | {3}] (Sisi {4}/{5}{6}) - {7}",side.sheet,faceText,slotLabel(side.left),slotLabel(side.right),index+1,previewSides.Count,bundleText,printerName);
    } else {
     string faceText=String.Equals(side.face,"back",StringComparison.OrdinalIgnoreCase)?"Belakang":"Depan";
     info.Text=String.Format("Lembar {0} {1} · {2} (Sisi {3}/{4}) - {5}",side.sheet,faceText,slotLabel(side.left),index+1,previewSides.Count,printerName);
    }
    string note="Anotasi dan tanda tangan disertakan. Ukuran asli = 100%.";
    if(isBooklet) {
     note="Booklet (Landscape, 2 hal/sisi). Garis putus-putus di pratinjau menandai lipatan tengah.";
    } else if(options.duplex=="manual_guided") {
     note="Manual Terpandu: Tahap 1 cetak sisi depan, jeda balik kertas, lalu Tahap 2 sisi belakang.";
    } else if(options.duplex=="auto_long_edge"||options.duplex=="auto_short_edge") {
     note=document.PrinterSettings.CanDuplex
      ?"Bolak-balik otomatis aktif sesuai kemampuan printer terpilih."
      :"Perhatian: printer terpilih tidak melaporkan bolak-balik otomatis (tetap aman untuk Microsoft Print to PDF).";
    }
    if(options.gutterMm>0f)note+=String.Format(" Margin jilid: {0:0} mm.",options.gutterMm);
    explanation.Text=note;
    picture.Invalidate();
   };
   Func<bool> choose=()=>{if(choosing)return false;choosing=true;try {using(var dialog=new PrintDialog {Document=document,UseEXDialog=false,AllowSomePages=false,AllowPrintToFile=false,ShowHelp=false}) {
     if(dialog.ShowDialog(form)!=DialogResult.OK)return false;
     document.PrinterSettings.PrintToFile=false;
     if(options.landscape)document.DefaultPageSettings.Landscape=true;
     update();return true;
   }}finally{choosing=false;}};
   Action<Graphics,RectangleF,int> drawPageInRect=(graphics,slotRect,pageIdx)=>{
    var page=job.pages[pageIdx];using(var image=Image.FromFile(Path.Combine(directory,page.file))) {
     float width=page.width*100f/72f,height=page.height*100f/72f;
     float scale=fit.Checked?Math.Min(slotRect.Width/width,slotRect.Height/height):1f;
     width*=scale;height*=scale;
     var target=new RectangleF(slotRect.X+(slotRect.Width-width)/2f,slotRect.Y+(slotRect.Height-height)/2f,width,height);
     var saved=graphics.Save();
     graphics.SetClip(slotRect,CombineMode.Intersect);
     graphics.DrawImage(image,target);
     graphics.Restore(saved);
    }
   };
   Action<Graphics,RectangleF,string> drawBlankHint=(graphics,slotRect,text)=>{
    using(var font=new Font("Segoe UI",11f,FontStyle.Italic))
    using(var brush=new SolidBrush(Color.FromArgb(145,145,145)))
    using(var fmt=new StringFormat {Alignment=StringAlignment.Center,LineAlignment=StringAlignment.Center}) {
     graphics.DrawString(text,font,brush,slotRect,fmt);
    }
   };
   Action<Graphics,RectangleF,Side,bool> drawSide=(graphics,area,side,isPreview)=>{
    float gutter=(options.gutterMm/25.4f)*100f;
    if(isBooklet) {
     float half=area.Width/2f;
     float innerGutter=Math.Min(gutter,area.Width*0.18f);
     float slotW=Math.Max(10f,half-innerGutter);
     var leftRect=new RectangleF(area.X,area.Y,slotW,area.Height);
     var rightRect=new RectangleF(area.X+half+innerGutter,area.Y,slotW,area.Height);
     if(side.left.HasValue)drawPageInRect(graphics,leftRect,side.left.Value);
     else if(isPreview)drawBlankHint(graphics,leftRect,"Halaman kosong");
     if(side.right.HasValue)drawPageInRect(graphics,rightRect,side.right.Value);
     else if(isPreview)drawBlankHint(graphics,rightRect,"Halaman kosong");
     if(isPreview||options.foldGuide) {
      using(var pen=new Pen(isPreview?Color.FromArgb(140,90,130,200):Color.FromArgb(160,160,160),1f)) {
       pen.DashStyle=DashStyle.Dash;
       float midX=area.X+half;
       graphics.DrawLine(pen,midX,area.Y,midX,area.Y+area.Height);
      }
     }
    } else {
     float g=Math.Min(gutter,area.Width*0.35f);
     bool rightBinding=String.Equals(options.binding,"right",StringComparison.OrdinalIgnoreCase);
     bool isBack=String.Equals(side.face,"back",StringComparison.OrdinalIgnoreCase);
     bool spineOnLeft=!rightBinding;
     if(!isClassicOneSided&&isBack)spineOnLeft=!spineOnLeft;
     var targetArea=spineOnLeft
      ?new RectangleF(area.X+g,area.Y,Math.Max(10f,area.Width-g),area.Height)
      :new RectangleF(area.X,area.Y,Math.Max(10f,area.Width-g),area.Height);
     if(side.left.HasValue)drawPageInRect(graphics,targetArea,side.left.Value);
     else if(isPreview)drawBlankHint(graphics,targetArea,"Halaman belakang kosong");
     if(isPreview&&g>1f) {
      using(var brush=new SolidBrush(Color.FromArgb(40,80,120,210))) {
       var gutterRect=spineOnLeft
        ?new RectangleF(area.X,area.Y,g,area.Height)
        :new RectangleF(area.X+area.Width-g,area.Y,g,area.Height);
       graphics.FillRectangle(brush,gutterRect);
      }
     }
    }
   };
   Func<PageSettings,RectangleF> effectivePrintable=(ps)=>{
    var p=ps.PrintableArea;
    var b=ps.Bounds;
    if(ps.Landscape&&p.Width<p.Height&&b.Width>b.Height) {
     return new RectangleF(p.Y,p.X,p.Height,p.Width);
    }
    return p;
   };
   picture.Paint+=(sender,e)=>{
    try {
     if(!document.PrinterSettings.IsValid)return;
     var settings=document.DefaultPageSettings;var paper=settings.Bounds;var printable=effectivePrintable(settings);
     float scale=Math.Min((picture.Width-32f)/paper.Width,(picture.Height-32f)/paper.Height);
     e.Graphics.TranslateTransform((picture.Width-paper.Width*scale)/2,(picture.Height-paper.Height*scale)/2);
     e.Graphics.ScaleTransform(scale,scale);e.Graphics.FillRectangle(Brushes.White,new RectangleF(0,0,paper.Width,paper.Height));
     var saved=e.Graphics.Save();e.Graphics.SetClip(printable);drawSide(e.Graphics,printable,previewSides[index],true);e.Graphics.Restore(saved);
     e.Graphics.DrawRectangle(Pens.Gray,printable.X,printable.Y,printable.Width,printable.Height);
    }catch(Exception error){info.Text=error.Message;}
   };
   printer.Click+=(s,e)=>{choose();update();};
   setup.Click+=(s,e)=>{using(var dialog=new PageSetupDialog {Document=document,AllowMargins=false})dialog.ShowDialog(form);update();};
   fit.CheckedChanged+=(s,e)=>update();picture.Resize+=(s,e)=>picture.Invalidate();
   previous.Click+=(s,e)=>{index=Math.Max(0,index-1);update();};next.Click+=(s,e)=>{index=Math.Min(previewSides.Count-1,index+1);update();};
   cancel.Click+=(s,e)=>form.Close();
   document.BeginPrint+=(s,e)=>{printIndex=0;if(cancelled())e.Cancel=true;};
   document.PrintPage+=(s,e)=>{
    if(cancelled()){e.Cancel=true;return;}
    var area=effectivePrintable(e.PageSettings);
    // PrintDocument's default origin is the printable area's top-left.
    drawSide(e.Graphics,new RectangleF(0,0,area.Width,area.Height),activeSides[printIndex],false);
    printIndex++;e.HasMorePages=printIndex<activeSides.Count;
   };
   print.Click+=(s,e)=>{
    if(choosing||submitted)return;
    try {
     if(document.PrinterSettings.Copies>99)throw new Exception("Maksimal 99 salinan per job.");
     if(!document.PrinterSettings.IsValid)throw new Exception("Printer tidak tersedia.");
     string name=document.PrinterSettings.PrinterName,port="",driver="";
     using(var search=new ManagementObjectSearcher("SELECT Name,PortName,DriverName FROM Win32_Printer"))using(var entries=search.Get()) {
      foreach(ManagementObject item in entries)using(item){if(String.Equals(Convert.ToString(item["Name"]),name,StringComparison.OrdinalIgnoreCase)){port=Convert.ToString(item["PortName"]);driver=Convert.ToString(item["DriverName"]);break;}}
     }
     fileOutput=String.Equals(driver,"Microsoft Print To PDF",StringComparison.OrdinalIgnoreCase);
     bool hardware=!fileOutput&&IsSupportedNetworkOrHardwarePort(port,false);
     if(!fileOutput&&!hardware) {
      using(var search=new ManagementObjectSearcher("SELECT Name FROM Win32_TCPIPPrinterPort"))using(var entries=search.Get()) {
       foreach(ManagementObject item in entries)using(item){if(String.Equals(Convert.ToString(item["Name"]),port,StringComparison.OrdinalIgnoreCase)){hardware=IsSupportedNetworkOrHardwarePort(port,true);break;}}
      }
     }
     // Unknown/custom and file ports could open a driver save dialog that bypasses
     // Origo's source/no-overwrite checks, so they require a future reviewed adapter.
     if(!fileOutput&&!hardware)
      throw new Exception("Port printer ini belum didukung. Gunakan USB/LPT/COM/WSD/TCP-IP/IPP(HTTP)/Jaringan atau Microsoft Print to PDF.");
     if(fileOutput) {
      document.PrinterSettings.PrintToFile=true;
      document.PrinterSettings.PrintFileName=Path.Combine(directory,"output.pdf");
      document.PrinterSettings.Copies=1;
      activeSides=previewSides;
      print.Enabled=false;document.Print();
      if(cancelled())throw new Exception("Cetak dibatalkan; sebagian halaman mungkin sudah masuk antrean.");
      if(!File.Exists(Path.Combine(directory,"output.pdf")))throw new Exception("Printer PDF tidak menghasilkan file sementara.");
     } else {
      if(options.duplex=="auto_long_edge"||options.duplex=="auto_short_edge") {
       if(!document.PrinterSettings.CanDuplex)
        throw new Exception("Printer ini tidak mendukung bolak-balik otomatis. Gunakan mode Manual Terpandu pada dialog Cetak PDF.");
       document.PrinterSettings.Duplex=(options.duplex=="auto_short_edge")?Duplex.Horizontal:Duplex.Vertical;
       activeSides=pass1;
       print.Enabled=false;document.Print();
       if(cancelled())throw new Exception("Cetak dibatalkan; sebagian halaman mungkin sudah masuk antrean.");
      } else if(options.duplex=="manual_guided") {
       if(document.PrinterSettings.CanDuplex)document.PrinterSettings.Duplex=Duplex.Simplex;
       activeSides=pass1;
       print.Enabled=false;document.Print();
       if(cancelled())throw new Exception("Cetak dibatalkan; sebagian halaman sisi depan mungkin sudah masuk antrean.");
       if(pass2.Count>0) {
        string flipHint=isBooklet
         ?"Balik seluruh tumpukan kertas sekaligus pada TEPI PENDEK (atas-bawah) agar sisi belakang tidak terbalik."
         :"Balik seluruh tumpukan kertas sekaligus pada TEPI PANJANG (kiri-kanan seperti membalik buku).";
        string firstBackSheet=options.reverseBackPass
         ?String.Format("Lembar {0} (lembar terakhir)",pass1[pass1.Count-1].sheet)
         :(isBooklet
           ?String.Format("Lembar 1 ([{0} | {1}])",slotLabel(pass1[0].left),slotLabel(pass1[0].right))
           :String.Format("Lembar 1 ({0})",slotLabel(pass1[0].left)));
        string orderHint=options.reverseBackPass
         ?String.Format("Pastikan {0} berada di posisi yang DITARIK DULUAN oleh printer (urutan sisi belakang terbalik).",firstBackSheet)
         :String.Format("Pastikan {0} berada di posisi yang DITARIK DULUAN oleh printer (urutan sisi belakang normal 1→akhir).",firstBackSheet);
        string oddHint=(!isBooklet&&pass2.Count<pass1.Count)
         ?String.Format("\n4. Dokumen berhalaman ganjil: lembar terakhir ({0}) tidak perlu dicetak belakangnya (boleh disisihkan sebelum Tahap 2 atau biarkan tersisa di baki).",slotLabel(pass1[pass1.Count-1].left))
         :"";
        string prompt=String.Format(
         "Tahap 1 selesai ({0} sisi depan dikirim ke printer).\n\n1. Tunggu seluruh kertas selesai keluar.\n2. {1}\n3. {2}{3}\n\nMasukkan kembali tumpukan kertas ke baki, lalu klik OK untuk mencetak Tahap 2 ({4} sisi belakang).",
         pass1.Count,flipHint,orderHint,oddHint,pass2.Count);
        var reply=MessageBox.Show(form,prompt,"Tahap 2: Balik Kertas - Origo",MessageBoxButtons.OKCancel,MessageBoxIcon.Information);
        if(reply!=DialogResult.OK)
         throw new Exception("Tahap 1 (sisi depan) sudah dikirim; Tahap 2 (sisi belakang) dibatalkan oleh pengguna.");
        activeSides=pass2;
        document.Print();
        if(cancelled())throw new Exception("Cetak Tahap 2 dibatalkan; sebagian sisi belakang mungkin sudah masuk antrean.");
       }
      } else {
       if(document.PrinterSettings.CanDuplex)document.PrinterSettings.Duplex=Duplex.Simplex;
       activeSides=pass1;
       print.Enabled=false;document.Print();
       if(cancelled())throw new Exception("Cetak dibatalkan; sebagian halaman mungkin sudah masuk antrean.");
      }
     }
     submitted=true;form.Close();
    }catch(Exception error){print.Enabled=true;MessageBox.Show(form,error.Message,"Cetak belum selesai",MessageBoxButtons.OK,MessageBoxIcon.Error);}
   };
   timer.Interval=200;timer.Tick+=(s,e)=>{if(cancelled())form.Close();};timer.Start();
   form.Shown+=(s,e)=>{if(!document.PrinterSettings.IsValid&&!choose()){form.Close();return;}update();};
   // Keep the native message loop on its own STA, independent of the host runspace.
   Application.Run(form);
   File.WriteAllText(Path.Combine(directory,"result.json"),serializer.Serialize(new {status=submitted?(fileOutput?"pdf":"printed"):"cancelled"}));
  }
 }
}
'@
 [OrigoPrint]::Run($JobDirectory)
}catch{
 [IO.File]::WriteAllText((Join-Path $JobDirectory 'result.json'),(@{status='error';message=$_.Exception.Message}|ConvertTo-Json -Compress))
 exit 1
}
