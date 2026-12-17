// .NET Framework's X509ChainPolicy cannot disable AIA downloads. Build the
// chain directly with the installed Windows SDK and explicit offline flags.
// Stdin contains PUBLIC DER certificates only. Nothing is written to stores.
#define WIN32_LEAN_AND_MEAN
#include "OfflinePolicy.h"
#include <fcntl.h>
#include <io.h>

int main() {
    _setmode(_fileno(stdin),_O_BINARY);
    // Do not search users' private-key-bearing MY stores when validating.
    // Retain Windows ROOT/Trust policy and read-only public issuer stores.
    HCERTSTORE issuers=CertOpenStore(CERT_STORE_PROV_COLLECTION,0,0,0,nullptr);
    DWORD locations[]={CERT_SYSTEM_STORE_CURRENT_USER,CERT_SYSTEM_STORE_LOCAL_MACHINE};
    bool ready=issuers!=nullptr;
    for(DWORD location:locations){
        HCERTSTORE ca=CertOpenStore(CERT_STORE_PROV_SYSTEM_W,0,0,
            location|CERT_STORE_OPEN_EXISTING_FLAG|CERT_STORE_READONLY_FLAG,L"CA");
        if(ca){ready=ready && CertAddStoreToCollection(issuers,ca,0,0);CertCloseStore(ca,0);}
    }
    HCERTCHAINENGINE engine=nullptr;
    CERT_CHAIN_ENGINE_CONFIG config={};config.cbSize=sizeof(config);
    config.hRestrictedOther=issuers;
    config.dwFlags=CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL|CERT_CHAIN_DISABLE_AIA;
    bool ok=ready && CertCreateCertificateChainEngine(&config,&engine) && evaluate_engine(engine);
    if(engine) CertFreeCertificateChainEngine(engine);
    if(issuers) CertCloseStore(issuers,0);
    return ok?0:1;
}
