using System;
using System.IO;
using System.Runtime.Serialization.Json;
using System.Security.Cryptography;
using System.Text;

internal static class CmsProgram {
    static byte[] Blob(BinaryReader r,int max) {
        int n=r.ReadInt32();if(n<=0||n>max)throw new InvalidDataException("签名数据长度无效。");
        byte[] b=r.ReadBytes(n);if(b.Length!=n)throw new EndOfStreamException("签名数据已截断。");return b;
    }
    [STAThread] static int Main(string[] args){
        Console.OutputEncoding=new UTF8Encoding(false);
        try {
            if(args.Length!=1)throw new InvalidDataException("证书请求无效。");
            using(var r=new BinaryReader(Console.OpenStandardInput())){
                byte[] covered=Blob(r,Int32.MaxValue-128);
                if(args[0]=="verify"){
                    byte[] cms=Blob(r,4*1024*1024);
                    if(r.BaseStream.ReadByte()!=-1)throw new InvalidDataException("证书请求含多余数据。");
                    var verdict=PdfCms.Verify(covered,cms);
                    new DataContractJsonSerializer(typeof(Verdict)).WriteObject(Console.OpenStandardOutput(),verdict);
                }else if(args[0]=="sign"){
                    if(r.BaseStream.ReadByte()!=-1)throw new InvalidDataException("证书请求含多余数据。");
                    byte[] b=CertPicker.SelectAndSign(covered);if(b==null)return 2;
                    using(var o=Console.OpenStandardOutput())o.Write(b,0,b.Length);
                }else throw new InvalidDataException("证书操作不支持。");
                return 0;
            }
        }catch(Exception e){
            // Windows CSP/CNG and smart-card providers expose different forms
            // of user cancellation, distinct from a cryptographic failure.
            var code=unchecked((uint)e.HResult);
            if(args.Length==1&&args[0]=="sign"&&(code==0x80090036||code==0x800704C7||code==0x8010006E))return 2;
            Console.Error.WriteLine(e.Message);return 1;
        }
    }
}
