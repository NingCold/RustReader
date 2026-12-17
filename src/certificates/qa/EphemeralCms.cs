// Compiled only by the diagnostic script or the Rust test target. No store,
// PFX, key export, or persisted key container. .cer/.der contain public data.
using System;
using System.Collections.Generic;
using System.IO;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
internal static class EphemeralCms {
    [STAThread] internal static int Main(string[] args){
        try{
            bool pick=args.Length==3&&args[0]=="--pick";
            bool piped=args.Length==1&&args[0]=="--pipe";
            if(!pick&&!piped&&args.Length!=2)throw new ArgumentException("EphemeralCms [--pick] COVERED.bin NEW-SIGNATURE.der");
            byte[] covered;
            if(piped){using(var mem=new MemoryStream()){Console.OpenStandardInput().CopyTo(mem);covered=mem.ToArray();}}
            else{covered=File.ReadAllBytes(args[pick?1:0]);}
            using(var key=new RSACng(2048)){
                if(!key.Key.IsEphemeral)throw new InvalidOperationException("Refusing non-ephemeral QA key");
                var req=new CertificateRequest("CN=RustReader Ephemeral QA",key,HashAlgorithmName.SHA256,RSASignaturePadding.Pkcs1);
                req.CertificateExtensions.Add(new X509KeyUsageExtension(X509KeyUsageFlags.DigitalSignature,true));
                using(var cert=req.CreateSelfSigned(DateTimeOffset.UtcNow.AddMinutes(-10),DateTimeOffset.UtcNow.AddDays(1))){
                    var signed=pick?CertPicker.SelectAndSign(covered,new List<X509Certificate2>{cert}):PdfCms.Sign(covered,cert);
                    if(signed==null)return 2;
                    using(var f=piped?Console.OpenStandardOutput():new FileStream(args[pick?2:1],FileMode.CreateNew,FileAccess.Write))f.Write(signed,0,signed.Length);
                }
            }return 0;
        }catch(Exception e){Console.Error.WriteLine(e.ToString());return 1;}
    }
}
