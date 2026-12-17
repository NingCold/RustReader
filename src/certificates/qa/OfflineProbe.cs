// Standalone verification fixture. No certificate store is opened for signing.
using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Security.Cryptography.Pkcs;
using System.Security.Cryptography.X509Certificates;
using System.Runtime.Serialization.Json;
using System.Text;
using System.Threading;

internal static class OfflineProbe {
    static void Need(bool ok,string e){if(!ok)throw new Exception(e);}
    static byte[] Item(byte tag, params byte[][] parts){
        var data=parts.SelectMany(p=>p).ToArray();Need(data.Length<128,"QA DER element too long");
        return (new[]{tag,(byte)data.Length}).Concat(data).ToArray();
    }
    static byte[] Cms(byte[] content,X509Certificate2 cert,string digest,bool detached) {
        var c=new SignedCms(new ContentInfo(content),detached);
        var s=new CmsSigner(cert);s.IncludeOption=X509IncludeOption.EndCertOnly;s.DigestAlgorithm=new Oid(digest);c.ComputeSignature(s,true);return c.Encode();
    }
    static void Refused(Action verify,string expected){
        try{verify();}catch(Exception e){Need(e.Message.Contains(expected),"wrong refusal: "+e.Message);return;}
        throw new Exception("signature unexpectedly accepted: "+expected);
    }
    static Verdict WithMemoryRoot(string dir,byte[] bytes,byte[] cms){
        var psi=new ProcessStartInfo(Path.Combine(dir,"RustReader.Cms.exe"),"verify");
        psi.WorkingDirectory=dir;psi.UseShellExecute=false;psi.CreateNoWindow=true;
        psi.RedirectStandardInput=true;psi.RedirectStandardOutput=true;psi.RedirectStandardError=true;
        using(var p=Process.Start(psi)){
            using(var w=new BinaryWriter(p.StandardInput.BaseStream)){w.Write(bytes.Length);w.Write(bytes);w.Write(cms.Length);w.Write(cms);}
            var result=(Verdict)new DataContractJsonSerializer(typeof(Verdict)).ReadObject(p.StandardOutput.BaseStream);
            p.WaitForExit();Need(p.ExitCode==0,"isolated trust verification failed: "+p.StandardError.ReadToEnd());return result;
        }
    }
    public static int Main(string[] args){
        try {
            if(args.Length!=1 || !Directory.Exists(args[0]))throw new ArgumentException("OfflineProbe PROOF_DIRECTORY");
            var bytes=Encoding.UTF8.GetBytes("RustReader PDF ByteRange: ephemeral evidence");
            var changed=(byte[])bytes.Clone();changed[2]^=1;
            using(var key=new RSACng(2048)){
                Need(key.Key.IsEphemeral,"non-ephemeral key");
                var req=new CertificateRequest("CN=RustReader QA Detached",key,HashAlgorithmName.SHA256,RSASignaturePadding.Pkcs1);
                req.CertificateExtensions.Add(new X509KeyUsageExtension(X509KeyUsageFlags.DigitalSignature,true));
                using(var c=req.CreateSelfSigned(DateTimeOffset.UtcNow.AddHours(-1),DateTimeOffset.UtcNow.AddDays(1))){
                    var production=PdfCms.Sign(bytes,c);
                    var v=PdfCms.Verify(bytes,production);
                    Need(v.integrity&&v.trusted==false&&v.trust_detail.Contains("根证书"),"self-signed trust: "+v.trust_detail);
                    v=PdfCms.Verify(changed,production);Need(!v.integrity&&v.trusted==false&&v.trust_detail.Contains("不能证明"),"changed covered data");
                    var damage=(byte[])production.Clone();damage[damage.Length-1]^=1;
                    v=PdfCms.Verify(bytes,damage);Need(!v.integrity&&v.trusted==false,"changed signature");
                    foreach(string sha in new[]{"2.16.840.1.101.3.4.2.1","2.16.840.1.101.3.4.2.2","2.16.840.1.101.3.4.2.3"})
                        Need(PdfCms.Verify(bytes,Cms(bytes,c,sha,true)).integrity,"SHA-2 verification failed: "+sha);
                    Refused(delegate{PdfCms.Verify(bytes,Cms(bytes,c,"1.3.14.3.2.26",true));},"SHA-1");
                    Refused(delegate{PdfCms.Verify(changed,Cms(bytes,c,"2.16.840.1.101.3.4.2.1",false));},"内嵌");
                    File.WriteAllBytes(Path.Combine(args[0],"covered.bin"),bytes);File.WriteAllBytes(Path.Combine(args[0],"signature.der"),production);
                }
            }
            // An AIA pointing to a reachable local endpoint provides observable
            // evidence without contacting an external host, even on regression.
            var listener=new TcpListener(IPAddress.Loopback,0);listener.Start();int requests=0;
            var server=new Thread(delegate(){try{while(true){using(var c=listener.AcceptTcpClient()){Interlocked.Increment(ref requests);
                var failed=Encoding.ASCII.GetBytes("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                c.GetStream().Write(failed,0,failed.Length);}}}catch(SocketException){}});
            server.IsBackground=true;server.Start();
            try{
                string uri="http://127.0.0.1:"+((IPEndPoint)listener.LocalEndpoint).Port+"/offline.crt";
                using(var caKey=new RSACng(2048))using(var key=new RSACng(2048)){
                    var caReq=new CertificateRequest("CN=Missing QA Issuer "+Guid.NewGuid(),caKey,HashAlgorithmName.SHA256,RSASignaturePadding.Pkcs1);
                    caReq.CertificateExtensions.Add(new X509BasicConstraintsExtension(true,false,0,true));
                    var leafReq=new CertificateRequest("CN=RustReader QA Offline",key,HashAlgorithmName.SHA256,RSASignaturePadding.Pkcs1);
                    var url=Item(0x86,Encoding.ASCII.GetBytes(uri));
                    leafReq.CertificateExtensions.Add(new X509Extension("1.3.6.1.5.5.7.1.1",Item(48,Item(48,Item(6,new byte[]{43,6,1,5,5,7,48,2}),url)),false));
                    leafReq.CertificateExtensions.Add(new X509Extension("2.5.29.31",Item(48,Item(48,Item(0xa0,Item(0xa0,url)))),false));
                    using(var ca=caReq.CreateSelfSigned(DateTimeOffset.UtcNow.AddDays(-1),DateTimeOffset.UtcNow.AddDays(5)))
                    using(var pub=leafReq.Create(ca,DateTimeOffset.UtcNow.AddHours(-1),DateTimeOffset.UtcNow.AddDays(1),Guid.NewGuid().ToByteArray()))
                    using(var leaf=pub.CopyWithPrivateKey(key)){
                        var signed=PdfCms.Sign(bytes,leaf);
                        var v=PdfCms.Verify(bytes,signed);
                        Need(v.integrity&&v.trusted==null&&v.trust_detail.Contains("完整证书链"),"partial chain: "+v.trust_detail);
                        var isolated=Path.Combine(args[0],"exclusive-root");
                        File.WriteAllBytes(Path.Combine(isolated,"qa-root.der"),ca.RawData);
                        v=WithMemoryRoot(isolated,bytes,signed);
                        Need(v.integrity&&v.trusted==true,"memory-root chain: "+v.trust_detail);
                        v=WithMemoryRoot(isolated,changed,signed);
                        Need(!v.integrity&&v.trusted==true&&v.trust_detail.Contains("不能证明"),"changed bytes vs trusted chain: "+v.trust_detail);
                    }
                }
            }finally{listener.Stop();server.Join();}
            Need(requests==0,"AIA/CRL network request intercepted");
            Console.WriteLine("PASS: genuine SHA-256/384/512; self-signed not trusted; byte and CMS tamper retain independent chain outcome; SHA-1 and attached refused; absent issuer indeterminate; identical CMS with a memory-only trust root trusted even when bytes are then damaged; 0 loopback AIA/CRL requests.");return 0;
        }catch(Exception e){Console.Error.WriteLine(e);return 1;}
    }
}
