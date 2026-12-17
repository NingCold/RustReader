// Shared Windows offline chain policy. Each caller owns its chain engine:
// production uses system trust; only the standalone QA program constructs a test root.
#pragma once
#include <windows.h>
#include <wincrypt.h>
#include <cstdio>
#include <cstdint>
#include <vector>

static bool word(uint32_t& n) { return fread(&n, sizeof n, 1, stdin)==1; }
static bool cert(HCERTSTORE store, PCCERT_CONTEXT* out) {
    uint32_t len=0;
    if (!word(len) || !len || len>1024*1024) return false;
    std::vector<BYTE> b(len);
    return fread(b.data(),1,len,stdin)==len && CertAddEncodedCertificateToStore(
        store, X509_ASN_ENCODING, b.data(),len,CERT_STORE_ADD_USE_EXISTING,out);
}
static bool evaluate_engine(HCERTCHAINENGINE engine) {
    HCERTSTORE store=CertOpenStore(CERT_STORE_PROV_MEMORY,0,0,CERT_STORE_CREATE_NEW_FLAG,nullptr);
    if(!store) return false;
    PCCERT_CONTEXT leaf=nullptr;
    PCCERT_CHAIN_CONTEXT chain=nullptr;
    uint32_t count=0;
    bool ok=word(count) && count>=1 && count<=64 && cert(store,&leaf);
    for(uint32_t i=1;ok && i<count;i++) ok=cert(store,nullptr);
    if(ok){
        CERT_CHAIN_PARA params={};params.cbSize=sizeof(params);
        char ietf[]="1.3.6.1.5.5.7.3.36",ms[]="1.3.6.1.4.1.311.10.3.12";
        char* usages[]={ietf,ms};
        params.RequestedUsage.dwType=USAGE_MATCH_TYPE_OR;
        params.RequestedUsage.Usage.cUsageIdentifier=2;
        params.RequestedUsage.Usage.rgpszUsageIdentifier=usages;
        const DWORD flags=CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL | CERT_CHAIN_DISABLE_AIA |
            CERT_CHAIN_DISABLE_AUTH_ROOT_AUTO_UPDATE | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY;
        ok=CertGetCertificateChain(engine,leaf,nullptr,store,&params,flags,nullptr,&chain)!=FALSE;
        if(ok){
            CERT_CHAIN_POLICY_PARA p={};p.cbSize=sizeof(p);
            CERT_CHAIN_POLICY_STATUS s={};s.cbSize=sizeof(s);
            ok=CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE,chain,&p,&s)!=FALSE;
            if(ok) printf("%08lX %08lX\n",chain->TrustStatus.dwErrorStatus,s.dwError);
        }
    }
    if(chain)CertFreeCertificateChain(chain);
    if(leaf)CertFreeCertificateContext(leaf);
    CertCloseStore(store,0);
    return ok;
}
