using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.Serialization;
using System.Security.Cryptography;
using System.Security.Cryptography.Pkcs;
using System.Security.Cryptography.X509Certificates;

[DataContract]
internal sealed class Verdict {
    [DataMember] public bool integrity;
    [DataMember] public string signer;
    [DataMember] public bool? trusted;
    [DataMember] public string trust_detail;
}
internal static class PdfCms {
    const string sha256="2.16.840.1.101.3.4.2.1",sha384="2.16.840.1.101.3.4.2.2",sha512="2.16.840.1.101.3.4.2.3";
    internal static bool SigningUsage(X509Certificate2 cert) {
        foreach(var usage in cert.Extensions.OfType<X509KeyUsageExtension>())
            if ((usage.KeyUsages & (X509KeyUsageFlags.DigitalSignature|X509KeyUsageFlags.NonRepudiation))==0) return false;
        foreach(var eku in cert.Extensions.OfType<X509EnhancedKeyUsageExtension>())
            if(!eku.EnhancedKeyUsages.Cast<Oid>().Any(o=>o.Value=="1.3.6.1.5.5.7.3.36"||o.Value=="1.3.6.1.4.1.311.10.3.12"||o.Value=="2.5.29.37.0"))return false;
        return true;
    }
    internal static byte[] Sign(byte[] data,X509Certificate2 cert) {
        var cms=new SignedCms(new ContentInfo(data),true);
        var signer=new CmsSigner(SubjectIdentifierType.IssuerAndSerialNumber,cert);
        signer.DigestAlgorithm=new Oid(sha256);
        // ExcludeRoot/WholeChain may fetch issuers while packaging. Embed just
        // the chosen leaf; verification uses supplied certs and local trust.
        signer.IncludeOption=X509IncludeOption.EndCertOnly;
        signer.SignedAttributes.Add(new Pkcs9SigningTime(DateTime.UtcNow));
        cms.ComputeSignature(signer,false);
        return cms.Encode();
    }
    // Minimal DER envelope gate. Check the actual eContent is absent BEFORE
    // SignedCms.Decode; "detached=true" alone isn't proof of the wire format.
    // Cryptographic structures, algorithms and signatures are decoded by Windows.
    static int Tlv(byte[] b, ref int pos,int limit,int tag,out int start) {
        if(pos+2>limit||b[pos++]!=tag)throw new InvalidDataException("CMS 结构不支持。");
        int n=b[pos++];if(n>=128){int count=n&127;n=0;
            if(count<1||count>4||pos+count>limit||b[pos]==0)throw new InvalidDataException("只支持明确长度的 DER CMS。");
            for(int i=0;i<count;i++) n=checked(n*256+b[pos++]);
            if(n<128)throw new InvalidDataException("CMS 长度无效。");
        }
        if(n>limit-pos)throw new InvalidDataException("CMS 已截断。");
        start=pos;pos+=n;return pos;
    }
    static void OidIs(byte[] b,ref int pos,int end,byte which) {
        int a;int e=Tlv(b,ref pos,end,6,out a);
        byte[] prefix={42,134,72,134,247,13,1,7};
        if(e-a!=9 || b[e-1]!=which)throw new InvalidDataException("不是受支持的分离式 SignedData。");
        for(int i=0;i<prefix.Length;i++)if(b[a+i]!=prefix[i])throw new InvalidDataException("CMS 内容类型不支持。");
    }
    static void Detached(byte[] b) {
        int p=0,a;int end=Tlv(b,ref p,b.Length,48,out a);if(end!=b.Length)throw new InvalidDataException("CMS 含尾随数据。");
        p=a;OidIs(b,ref p,end,2);int wrap=Tlv(b,ref p,end,160,out a);if(wrap!=end)throw new InvalidDataException("CMS 外层无效。");
        p=a;int signed=Tlv(b,ref p,wrap,48,out a);if(signed!=wrap)throw new InvalidDataException("SignedData 外层无效。");
        p=a;Tlv(b,ref p,signed,2,out a);Tlv(b,ref p,signed,49,out a);
        int inner=Tlv(b,ref p,signed,48,out a);p=a;OidIs(b,ref p,inner,1);
        if(p!=inner)throw new InvalidDataException("CMS 内嵌了内容，不是针对 PDF 字节范围的分离式签名。");
    }
    internal static string Label(X509Certificate2 c) {
        string subject=c.Subject;
        return new string(subject.Where(ch=>!char.IsControl(ch)&&CharUnicodeInfo.GetUnicodeCategory(ch)!=UnicodeCategory.Format).Take(400).ToArray());
    }
    static void Algorithms(SignerInfo s) {
        string d=s.DigestAlgorithm.Value;
        int n=d==sha256?0:d==sha384?1:d==sha512?2:-1;
        if(n<0)throw new NotSupportedException((d=="1.3.14.3.2.26"?"SHA-1 已停用":d=="1.2.840.113549.2.5"?"MD5 已停用":"不支持的摘要算法 "+d)+"，未验证此签名。");
        string a=s.SignatureAlgorithm.Value;
        if(a=="1.2.840.113549.1.1.1"||a=="1.2.840.113549.1.1."+(11+n)||a=="1.2.840.10045.4.3."+(2+n))return;
        throw new NotSupportedException("签名算法不支持或与摘要不符："+a+"。");
    }
    internal static Verdict Verify(byte[] covered,byte[] encoded) {
        Detached(encoded);
        var cms=new SignedCms(new ContentInfo(covered),true);cms.Decode(encoded);
        if(cms.SignerInfos.Count!=1)throw new NotSupportedException("暂支持每份 CMS 包含一个签名者。");
        if(cms.Certificates.Count==0)throw new NotSupportedException("CMS 未内嵌签名者证书。");
        var s=cms.SignerInfos[0];Algorithms(s);
        var cert=s.Certificate;
        if(cert==null||!cms.Certificates.Cast<X509Certificate2>().Any(x=>x.RawData.SequenceEqual(cert.RawData)))
            throw new NotSupportedException("未内嵌可识别的签名者证书。");
        var v=new Verdict{signer=Label(cert)};
        try {s.CheckSignature(cms.Certificates,true);v.integrity=true;}
        catch(CryptographicException e){
            uint code=unchecked((uint)e.HResult);
            // CRYPT_E_HASH_VALUE, NTE_BAD_SIGNATURE, TRUST_E_BAD_DIGEST,
            // or CNG's native STATUS_INVALID_SIGNATURE.
            if(code!=0x80091007 && code!=0x80090006 && code!=0x80096010 && code!=0xC000A000)throw;
        }
        if(!SigningUsage(cert)){v.trusted=false;v.trust_detail="证书用途不允许文档签名。";}
        else {
            try {OfflineTrust(cert,cms.Certificates,v);}
            catch(Exception e) {v.trusted=null;v.trust_detail="无法判断离线证书链："+e.Message;}
        }
        if(!v.integrity)v.trust_detail="签名与所覆盖字节不符；所携证书的链结果不能证明此文件由其签署。"+v.trust_detail;
        return v;
    }
    static void OfflineTrust(X509Certificate2 leaf,X509Certificate2Collection others,Verdict v) {
        var certs=new List<byte[]> {leaf.RawData};
        foreach(X509Certificate2 c in others)if(!c.RawData.SequenceEqual(certs[0]))certs.Add(c.RawData);
        if(certs.Count>64)throw new InvalidDataException("证书数量过多。");
        var psi=new ProcessStartInfo(Path.Combine(AppDomain.CurrentDomain.BaseDirectory,"RustReader.Trust.exe"));
        psi.UseShellExecute=false;psi.CreateNoWindow=true;psi.RedirectStandardInput=true;psi.RedirectStandardOutput=true;
        using(var p=Process.Start(psi)){
            using(var input=new BinaryWriter(p.StandardInput.BaseStream)){
                input.Write(certs.Count);foreach(byte[] c in certs){input.Write(c.Length);input.Write(c);}
            }
            string output=p.StandardOutput.ReadToEnd().Trim();p.WaitForExit();
            string[] parts=output.Split(' ');if(p.ExitCode!=0||parts.Length!=2)throw new CryptographicException("Windows 验链失败。");
            uint flags=Convert.ToUInt32(parts[0],16),policy=Convert.ToUInt32(parts[1],16);
            if(flags==0 && policy==0){v.trusted=true;v.trust_detail="Windows 当前信任此文档签名证书链；未检查吊销或时间戳。";return;}
            if((flags&0x10000)!=0 && (flags&~0x10020u)==0){v.trusted=null;v.trust_detail="本机与 CMS 未提供完整证书链；未联网补取。";return;}
            v.trusted=false;
            string message=(flags&1)!=0?"证书链不在有效期内":(flags&0x4000000)!=0?"证书已被明确拒绝":
                (flags&0x10)!=0?"证书链用途不允许文档签名":(flags&0x20)!=0?"根证书不受此 Windows 用户信任":"证书链未通过 Windows 离线验证";
            v.trust_detail=message+"（0x"+flags.ToString("X")+"/0x"+policy.ToString("X")+"），未检查吊销或时间戳。";
        }
    }
}
