using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Windows.Forms;

internal static class CertPicker {
    // Use a native Windows selection window without opening the default chain
    // viewer: that viewer can do its own online AIA/revocation lookups.
    internal static byte[] SelectAndSign(byte[] covered) {
        using(var store=new X509Store(StoreName.My,StoreLocation.CurrentUser)){
            store.Open(OpenFlags.OpenExistingOnly|OpenFlags.ReadOnly);
            var eligible=store.Certificates.Cast<X509Certificate2>().Where(delegate(X509Certificate2 c) {
                if(!c.HasPrivateKey||DateTime.Now<c.NotBefore||DateTime.Now>c.NotAfter||!PdfCms.SigningUsage(c))return false;
                if (c.Extensions.OfType<X509BasicConstraintsExtension>().Any(e=>e.CertificateAuthority))return false;
                using(var key=c.GetRSAPublicKey())return key!=null&&key.KeySize>=2048;
            }).ToList();
            if(eligible.Count==0)throw new InvalidOperationException("当前 Windows 用户的“个人”证书库中没有可用于文档签名的证书。需要在有效期内、带私钥的 RSA 2048 位或更强证书。");
            return SelectAndSign(covered,eligible);
        }
    }
    internal static byte[] SelectAndSign(byte[] covered,List<X509Certificate2> eligible) {
            Application.EnableVisualStyles();
            using(var icon=Icon.ExtractAssociatedIcon(Application.ExecutablePath))
            using(var form=new Form{Icon=icon}){
                form.Text="选择证书并签名 · RustReader";form.StartPosition=FormStartPosition.CenterScreen;
                form.Font=SystemFonts.MessageBoxFont;form.AutoScaleMode=AutoScaleMode.Font;form.MinimizeBox=false;
                form.ClientSize=new Size(660,315);form.MinimumSize=new Size(530,300);
                var root=new TableLayoutPanel{Dock=DockStyle.Fill,Padding=new Padding(16),ColumnCount=1,RowCount=4};
                root.RowStyles.Add(new RowStyle(SizeType.AutoSize));root.RowStyles.Add(new RowStyle(SizeType.Percent,100));
                root.RowStyles.Add(new RowStyle(SizeType.AutoSize));root.RowStyles.Add(new RowStyle(SizeType.AutoSize));form.Controls.Add(root);
                root.Controls.Add(new Label{AutoSize=true,Text="当前用户的签名证书",Margin=new Padding(0,0,0,10)},0,0);
                var list=new ListView{Dock=DockStyle.Fill,View=View.Details,FullRowSelect=true,MultiSelect=false,HideSelection=false};
                list.Columns.Add("所有者",210);list.Columns.Add("颁发者",235);list.Columns.Add("有效期至",120);
                for(int i=0;i<eligible.Count;i++){
                    var c=eligible[i];var row=new ListViewItem(c.GetNameInfo(X509NameType.SimpleName,false));
                    row.SubItems.Add(c.GetNameInfo(X509NameType.SimpleName,true));row.SubItems.Add(c.NotAfter.ToShortDateString());list.Items.Add(row);
                }
                root.Controls.Add(list,0,1);
                var details=new Label{AutoSize=true,Text="请选择用于本次 PDF 的证书。",Margin=new Padding(0,8,0,8)};root.Controls.Add(details,0,2);
                var actions=new FlowLayoutPanel{AutoSize=true,Dock=DockStyle.Fill,FlowDirection=FlowDirection.RightToLeft};
                var cancel=new Button{AutoSize=true,Text="取消",DialogResult=DialogResult.Cancel};
                var sign=new Button{AutoSize=true,Text="使用此证书签名",DialogResult=DialogResult.OK,Enabled=false};
                actions.Controls.Add(cancel);actions.Controls.Add(sign);root.Controls.Add(actions,0,3);form.CancelButton=cancel;
                list.SelectedIndexChanged+=delegate{
                    sign.Enabled=list.SelectedIndices.Count==1;
                    if(sign.Enabled){var c=eligible[list.SelectedIndices[0]];details.Text="序列号："+c.SerialNumber;}
                };
                if(form.ShowDialog()!=DialogResult.OK || list.SelectedIndices.Count!=1)return null;
                // Only this explicit confirmation may invoke the private-key provider.
                return PdfCms.Sign(covered,eligible[list.SelectedIndices[0]]);
            }
    }
}
