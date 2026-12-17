// Compiled ONLY by qa/check.ps1. The reference root is supplied by the
// ephemeral fixture and exists solely in a process-local Windows memory store.
#define WIN32_LEAN_AND_MEAN
#include "../OfflinePolicy.h"
#include <fcntl.h>
#include <io.h>
int main() {
    _setmode(_fileno(stdin),_O_BINARY);
    FILE* f=nullptr;
    if(fopen_s(&f,"qa-root.der","rb") || !f) return 1;
    BYTE der[32768];
    size_t n=fread(der,1,sizeof(der),f);
    bool complete=feof(f)!=0;
    fclose(f);
    HCERTSTORE roots=CertOpenStore(CERT_STORE_PROV_MEMORY,0,0,CERT_STORE_CREATE_NEW_FLAG,nullptr);
    if(!roots)return 1;
    bool ok=complete && n && CertAddEncodedCertificateToStore(roots,X509_ASN_ENCODING,der,
        static_cast<DWORD>(n),CERT_STORE_ADD_NEW,nullptr);
    if(!ok)fprintf(stderr,"Cannot import public QA root: %08lX\n",GetLastError());
    CERT_CHAIN_ENGINE_CONFIG cfg={};cfg.cbSize=sizeof(cfg);
    cfg.hExclusiveRoot=roots;
    cfg.dwFlags=CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL|CERT_CHAIN_DISABLE_AIA;
    HCERTCHAINENGINE engine=nullptr;
    if(ok && !CertCreateCertificateChainEngine(&cfg,&engine)){
        fprintf(stderr,"Cannot construct isolated chain engine: %08lX\n",GetLastError());ok=false;
    }
    if(ok && !evaluate_engine(engine)){fprintf(stderr,"Cannot evaluate QA chain: %08lX\n",GetLastError());ok=false;}
    if(engine)CertFreeCertificateChainEngine(engine);
    CertCloseStore(roots,0);
    return ok?0:1;
}
