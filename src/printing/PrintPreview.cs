// Built into RustReader by build.rs. Uses the system .NET Framework print
// stack; no PDF parsing, external reader, command interpreter or native FFI.
using System;
using System.ComponentModel;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Printing;
using System.IO;
using System.Management;
using System.Runtime.Serialization;
using System.Runtime.Serialization.Json;
using System.Text;
using System.Threading;
using System.Windows.Forms;

namespace RustReader.Printing {
    [DataContract]
    public sealed class Raster {
        [DataMember(Name="file", IsRequired=true)] public string File;
        [DataMember(Name="width", IsRequired=true)] public float Width;
        [DataMember(Name="height", IsRequired=true)] public float Height;
        [DataMember(Name="number", IsRequired=true)] public int Number;
    }

    [DataContract]
    public sealed class Job {
        [DataMember(Name="title", IsRequired=true)] public string Title;
        [DataMember(Name="fit", IsRequired=true)] public bool Fit;
        [DataMember(Name="pages", IsRequired=true)] public Raster[] Pages;

        public static Job Read(string path) {
            Job job;
            using (var stream = File.OpenRead(path))
                job = (Job)new DataContractJsonSerializer(typeof(Job)).ReadObject(stream);
            if (job.Pages == null || job.Pages.Length == 0) throw new InvalidDataException("没有可打印的页面。");
            foreach (Raster p in job.Pages) {
                if (p == null || p.Number < 1 || !(p.Width > 0 && p.Height > 0) ||
                    float.IsInfinity(p.Width) || float.IsInfinity(p.Height) || !File.Exists(p.File))
                    throw new InvalidDataException("打印页的图像或纸张尺寸无效，请重新生成预览。");
            }
            return job;
        }
    }

    public static class Engine {
        public static RectangleF Printable(PageSettings sheet) {
            // PageSettings.PrintableArea may describe the queue's DEFAULT
            // orientation even after changing this job's paper or landscape.
            // A device graphics context created with this sheet uses its DEVMODE.
            using (Graphics device = sheet.PrinterSettings.CreateMeasurementGraphics(sheet, true))
                return device.VisibleClipBounds;
        }
        // Paper coordinates in hundredths of an inch. A PDF point is 1/72 inch.
        public static RectangleF Placement(Raster page, RectangleF printable, bool fit) {
            float w = page.Width * 100f / 72f, h = page.Height * 100f / 72f;
            if (fit) {
                float factor = Math.Min(printable.Width / w, printable.Height / h);
                w *= factor; h *= factor;
            }
            return new RectangleF(printable.X + (printable.Width-w)/2,
                                  printable.Y + (printable.Height-h)/2, w, h);
        }

        // Ask Windows for the real queue's driver, not a translated/renamed
        // display name. System virtual file printers get an explicit save dialog.
        public static string VirtualExtension(string queue) {
            using (var search = new ManagementObjectSearcher("SELECT Name,DriverName FROM Win32_Printer"))
            using (var printers = search.Get()) {
                foreach (ManagementObject printer in printers) using (printer) {
                    if (!String.Equals((string)printer["Name"], queue, StringComparison.OrdinalIgnoreCase)) continue;
                    string driver = (string)printer["DriverName"];
                    if (String.Equals(driver, "Microsoft Print To PDF", StringComparison.OrdinalIgnoreCase)) return ".pdf";
                    if (String.Equals(driver, "Microsoft XPS Document Writer", StringComparison.OrdinalIgnoreCase) ||
                        String.Equals(driver, "Microsoft XPS Document Writer v4", StringComparison.OrdinalIgnoreCase)) return ".oxps";
                    return null;
                }
            }
            throw new InvalidOperationException("Windows 中找不到所选打印队列，请重新选择打印机。");
        }

        public static void Submit(Job job, PageSettings sheet, bool fit, string outputPath) {
            if (!sheet.PrinterSettings.IsValid) throw new InvalidOperationException("所选打印机当前不可用。");
            if (outputPath != null && File.Exists(outputPath))
                throw new IOException("目标文件已存在，请选用新文件名。");
            string stage = outputPath == null ? null : Path.Combine(Path.GetDirectoryName(outputPath),
                "RustReader-" + Guid.NewGuid().ToString("N") + Path.GetExtension(outputPath));
            try {
                using (var doc = new PrintDocument()) {
                    doc.PrinterSettings = sheet.PrinterSettings;
                    doc.DefaultPageSettings = sheet;
                    sheet.Margins = new Margins(0, 0, 0, 0);
                    doc.OriginAtMargins = true;
                    doc.DocumentName = job.Title;
                    doc.PrintController = new StandardPrintController();
                    doc.PrinterSettings.PrintToFile = stage != null;
                    if (stage != null) doc.PrinterSettings.PrintFileName = stage;
                    int index = 0;
                    doc.PrintPage += delegate(object sender, PrintPageEventArgs e) {
                        Raster page = job.Pages[index];
                        e.Graphics.PageUnit = GraphicsUnit.Display;
                        RectangleF area = e.Graphics.VisibleClipBounds;
                        RectangleF draw = Placement(page, area, fit);
                        e.Graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
                        using (Image image = Image.FromFile(page.File))
                            e.Graphics.DrawImage(image, draw, new RectangleF(0, 0, image.Width, image.Height), GraphicsUnit.Pixel);
                        index++; e.HasMorePages = index < job.Pages.Length;
                    };
                    doc.Print();
                    if (index != job.Pages.Length) throw new IOException("打印队列未接收全部页面。");
                }
                if (stage != null) {
                    // EndDoc may return before the virtual driver's file handle closes.
                    DateTime until = DateTime.UtcNow.AddSeconds(45);
                    while (!Complete(stage)) {
                        if (DateTime.UtcNow >= until) throw new IOException("虚拟打印机未生成完整文件；请检查打印队列后重试。");
                        Thread.Sleep(100);
                    }
                    File.Move(stage, outputPath); // same directory, never replace
                }
            } finally { if (stage != null && File.Exists(stage)) File.Delete(stage); }
        }

        private static bool Complete(string path) {
            if (!File.Exists(path)) return false;
            try {
                using (var f = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.None)) {
                    if (f.Length < 22) return false;
                    int count = (int)Math.Min(4096, f.Length);
                    byte[] tail = new byte[count]; f.Position = f.Length-count;
                    if (f.Read(tail, 0, count) != count) return false;
                    if (String.Equals(Path.GetExtension(path), ".pdf", StringComparison.OrdinalIgnoreCase))
                        return Encoding.ASCII.GetString(tail).TrimEnd().EndsWith("%%EOF", StringComparison.Ordinal);
                    // The system XPS driver emits a ZIP/OPC package.
                    for (int i = count-22; i >= 0; i--)
                        if (tail[i]==0x50 && tail[i+1]==0x4b && tail[i+2]==5 && tail[i+3]==6) return true;
                    return false;
                }
            } catch (IOException) { return false; }
        }
    }

    internal sealed class PaperView : Control {
        private readonly Job job;
        private Image bitmap;
        internal int Index { get; private set; }
        internal PageSettings Sheet;
        internal RectangleF Printable;
        internal bool Fit;
        internal PaperView(Job job) {
            this.job = job; DoubleBuffered = true; ResizeRedraw = true;
            BackColor = Color.FromArgb(227, 233, 240); Dock = DockStyle.Fill;
            AccessibleName = "纸张预览"; ShowPage(0);
        }
        internal void ShowPage(int index) {
            Image next = Image.FromFile(job.Pages[index].File);
            if (bitmap != null) bitmap.Dispose();
            bitmap = next; Index = index; Invalidate();
        }
        protected override void Dispose(bool disposing) {
            if (disposing && bitmap != null) bitmap.Dispose(); base.Dispose(disposing);
        }
        protected override void OnPaint(PaintEventArgs e) {
            base.OnPaint(e);
            if (Sheet == null || bitmap == null) return;
            Rectangle paper = Sheet.Bounds; RectangleF area = Printable;
            float gap = 22 * e.Graphics.DpiX / 96f;
            float k = Math.Min((ClientSize.Width-2*gap)/paper.Width, (ClientSize.Height-2*gap)/paper.Height);
            if (k <= 0) return;
            float w = k*paper.Width, h = k*paper.Height;
            float x = (ClientSize.Width-w)/2, y = (ClientSize.Height-h)/2;
            Graphics g = e.Graphics; g.TranslateTransform(x,y); g.ScaleTransform(k,k);
            g.FillRectangle(Brushes.White, 0, 0, paper.Width, paper.Height);
            using (Pen edge = new Pen(Color.FromArgb(159,174,190), 1/k))
                g.DrawRectangle(edge, 0, 0, paper.Width, paper.Height);
            g.SetClip(area); g.InterpolationMode = InterpolationMode.HighQualityBicubic;
            g.DrawImage(bitmap, Engine.Placement(job.Pages[Index], area, Fit),
                new RectangleF(0, 0, bitmap.Width, bitmap.Height), GraphicsUnit.Pixel);
        }
    }

    internal sealed class PreviewForm : Form {
        private readonly Job job;
        private readonly PaperView paper;
        private readonly ComboBox queues = new ComboBox();
        private readonly Label media = new Label(), position = new Label();
        private readonly RadioButton fit = new RadioButton(), actual = new RadioButton();
        private readonly Button previous, next, submit, settings, cancel;
        private PageSettings sheet;
        private bool busy;
        internal bool Submitted;

        internal PreviewForm(Job job) {
            this.job = job; Text = "打印预览 — " + job.Title;
            AutoScaleDimensions = new SizeF(96f,96f); AutoScaleMode = AutoScaleMode.Dpi; Font = new Font("Microsoft YaHei UI", 10f);
            BackColor = Color.White; ClientSize = new Size(980, 650); MinimumSize = new Size(760, 480);
            StartPosition = FormStartPosition.CenterScreen;
            var root = new TableLayoutPanel { Dock=DockStyle.Fill, RowCount=1, ColumnCount=2 };
            root.ColumnStyles.Add(new ColumnStyle(SizeType.Percent,100)); root.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute,306));
            root.RowStyles.Add(new RowStyle(SizeType.Percent,100)); Controls.Add(root);
            var view = new TableLayoutPanel { Dock=DockStyle.Fill, RowCount=2, ColumnCount=1, Margin=Padding.Empty };
            view.RowStyles.Add(new RowStyle(SizeType.Percent,100)); view.RowStyles.Add(new RowStyle(SizeType.Absolute,54));
            root.Controls.Add(view, 0, 0); paper = new PaperView(job); paper.Margin = Padding.Empty; view.Controls.Add(paper, 0, 0);
            var pager = new TableLayoutPanel { Dock=DockStyle.Fill, ColumnCount=3, Padding=new Padding(10,5,10,5), Margin=Padding.Empty };
            pager.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute,100)); pager.ColumnStyles.Add(new ColumnStyle(SizeType.Percent,100));
            pager.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute,100)); view.Controls.Add(pager,0,1);
            previous = ButtonOf("上一张", delegate { MovePage(-1); }); next = ButtonOf("下一张", delegate { MovePage(1); });
            position.Dock=DockStyle.Fill; position.TextAlign=ContentAlignment.MiddleCenter;
            pager.Controls.Add(previous,0,0); pager.Controls.Add(position,1,0); pager.Controls.Add(next,2,0);

            var side = new TableLayoutPanel { Dock=DockStyle.Fill,ColumnCount=1,Padding=new Padding(20,16,20,14),Margin=Padding.Empty };
            root.Controls.Add(side,1,0);
            Add(side, LabelOf("打印设置", 16), 55); Add(side, LabelOf("打印机", 10), 32);
            queues.DropDownStyle=ComboBoxStyle.DropDownList; queues.Dock=DockStyle.Fill; queues.AccessibleName="打印机";
            Add(side, queues, 45); Add(side, LabelOf("纸张",10), 32);
            media.Dock=DockStyle.Fill; media.AutoEllipsis=true; media.TextAlign=ContentAlignment.MiddleLeft;
            Add(side,media,48);
            settings=ButtonOf("纸张与打印机设置…", delegate { BeginInvoke(new Action(Configure)); }); Add(side, settings, 42);
            Add(side,LabelOf("缩放",10),50);
            fit.Text="适合可打印区域"; actual.Text="实际大小（100%）";
            fit.Dock=actual.Dock=DockStyle.Fill; Add(side,fit,34); Add(side,actual,34);
            fit.Checked=job.Fit; actual.Checked=!job.Fit; paper.Fit=job.Fit;
            fit.CheckedChanged += delegate { paper.Fit=fit.Checked; paper.Invalidate(); };
            int filler=side.RowCount++; side.RowStyles.Add(new RowStyle(SizeType.Percent,100)); side.Controls.Add(new Panel(),0,filler);
            submit=ButtonOf("打印", delegate { BeginInvoke(new Action(Print)); }); submit.BackColor=Color.FromArgb(34,81,143); submit.ForeColor=Color.White;
            submit.FlatStyle=FlatStyle.Flat; Add(side,submit,47); cancel=ButtonOf("取消",delegate { Close(); }); Add(side,cancel,42);
            CancelButton=cancel;
            var defaults=new PrinterSettings();
            foreach (string q in PrinterSettings.InstalledPrinters) queues.Items.Add(q);
            queues.SelectedIndexChanged += delegate {
                if (queues.SelectedItem != null && (sheet==null || sheet.PrinterSettings.PrinterName!=(string)queues.SelectedItem))
                    ReadQueue((string)queues.SelectedItem);
            };
            if (queues.Items.Count>0) {
                int i=queues.FindStringExact(defaults.PrinterName); queues.SelectedIndex=i<0?0:i;
            } else { media.Text="Windows 未安装打印机"; settings.Enabled=submit.Enabled=false; }
            RefreshPage();
            FormClosing+=delegate(object sender,FormClosingEventArgs e) { if (busy) e.Cancel=true; };
        }
        private static Label LabelOf(string text, float size) {
            return new Label { Text=text,Dock=DockStyle.Fill,TextAlign=ContentAlignment.MiddleLeft,Font=new Font("Microsoft YaHei UI",size,FontStyle.Bold) };
        }
        private static Button ButtonOf(string label, EventHandler click) {
            var b=new Button { Text=label,Dock=DockStyle.Fill,UseVisualStyleBackColor=true };
            b.Click+=click; return b;
        }
        private static void Add(TableLayoutPanel t,Control c,int height) {
            int r=t.RowCount++; t.RowStyles.Add(new RowStyle(SizeType.Absolute,height)); t.Controls.Add(c,0,r);
        }
        private void RefreshPage() {
            position.Text=String.Format("{0} / {1} 张　·　文件页 {2}",paper.Index+1,job.Pages.Length,job.Pages[paper.Index].Number);
            previous.Enabled=paper.Index>0; next.Enabled=paper.Index+1<job.Pages.Length; paper.Invalidate();
        }
        private void MovePage(int amount) {
            try { paper.ShowPage(paper.Index+amount); RefreshPage(); }
            catch(Exception e) { MessageBox.Show(this,e.Message,"无法显示打印页",MessageBoxButtons.OK,MessageBoxIcon.Error); }
        }
        private void ReadQueue(string name) {
            try {
                var ps=new PrinterSettings { PrinterName=name };
                if(!ps.IsValid) throw new InvalidOperationException("打印机不可用");
                SetSheet(ps.DefaultPageSettings);
            } catch(Exception e) {
                sheet=paper.Sheet=null; media.Text=e.Message; submit.Enabled=settings.Enabled=false; paper.Invalidate();
            }
        }
        private void SetSheet(PageSettings value) {
            value.Margins=new Margins(0,0,0,0);
            var bounds=value.Bounds; var area=Engine.Printable(value);
            if(area.Width<=0 || area.Height<=0) throw new InvalidOperationException("打印机未提供可打印区域。");
            sheet=paper.Sheet=value; paper.Printable=area; submit.Enabled=settings.Enabled=true;
            media.Text=String.Format("{0}　{1}\n{2:0} × {3:0} mm",value.PaperSize.PaperName,
                value.Landscape?"横向":"纵向",bounds.Width*0.254,bounds.Height*0.254);
            queues.SelectedItem=value.PrinterSettings.PrinterName; paper.Invalidate();
        }
        private void Configure() {
            try {
                using(var doc=new PrintDocument())
                using(var dialog=new PageSetupDialog()) {
                    doc.PrinterSettings=(PrinterSettings)sheet.PrinterSettings.Clone();
                    doc.DefaultPageSettings=(PageSettings)sheet.Clone();
                    doc.DefaultPageSettings.PrinterSettings=doc.PrinterSettings;
                    dialog.Document=doc; dialog.AllowPrinter=true; dialog.AllowMargins=false; dialog.EnableMetric=true;
                    if(dialog.ShowDialog(this)==DialogResult.OK) SetSheet(doc.DefaultPageSettings);
                }
            } catch(Exception ex) { MessageBox.Show(this,ex.Message,"无法设置纸张",MessageBoxButtons.OK,MessageBoxIcon.Error); }
        }
        private void Print() {
            if (busy || sheet==null) return;
            try {
                string ext=Engine.VirtualExtension(sheet.PrinterSettings.PrinterName), output=null;
                if(ext!=null) using(var save=new SaveFileDialog()) {
                    save.Title="保存虚拟打印件"; save.Filter=ext==".pdf"?"PDF (*.pdf)|*.pdf":"OpenXPS (*.oxps)|*.oxps";
                    save.AddExtension=true; save.DefaultExt=ext.Substring(1); save.OverwritePrompt=false;
                    if(save.ShowDialog(this)!=DialogResult.OK) return;
                    output=save.FileName;
                    if(!String.Equals(Path.GetExtension(output),ext,StringComparison.OrdinalIgnoreCase))
                        throw new IOException("虚拟打印件的文件名须以 " + ext + " 结尾。");
                    if(File.Exists(output)) throw new IOException("目标文件已存在，请选用新文件名。");
                }
                var worker=new BackgroundWorker();
                bool scale=fit.Checked; PageSettings selected=sheet;
                worker.DoWork+=delegate { Engine.Submit(job,selected,scale,output); };
                worker.RunWorkerCompleted+=delegate(object ignored,RunWorkerCompletedEventArgs done) {
                    busy=false; Controls[0].Enabled=true; submit.Text="打印"; worker.Dispose();
                    if(done.Error!=null) MessageBox.Show(this,done.Error.Message,"打印失败",MessageBoxButtons.OK,MessageBoxIcon.Error);
                    else { Submitted=true; Close(); }
                };
                busy=true; submit.Text="正在提交…"; Controls[0].Enabled=false; worker.RunWorkerAsync();
            } catch(Exception ex) { MessageBox.Show(this,ex.Message,"无法打印",MessageBoxButtons.OK,MessageBoxIcon.Error); }
        }
    }

    internal static class Program {
        [STAThread] private static int Main(string[] args) {
            try {
                Application.EnableVisualStyles(); Application.SetCompatibleTextRenderingDefault(false);
                if(args.Length!=1) throw new ArgumentException("缺少打印页清单。");
                using(var icon=Icon.ExtractAssociatedIcon(Application.ExecutablePath))
                using(var form=new PreviewForm(Job.Read(args[0])) { Icon=icon }) {
                    Application.Run(form); return form.Submitted?0:2;
                }
            } catch(Exception e) {
                byte[] error=Encoding.UTF8.GetBytes(e.Message);
                using(var stderr=Console.OpenStandardError()) stderr.Write(error,0,error.Length);
                return 1;
            }
        }
    }
}
